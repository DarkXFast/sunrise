//! Physical reply targets usable by either receiving executor without borrowing Game.
//!
//! The endpoint knows the raw-payload rules (authority, size limits, droppable
//! queues, framing preflight) but nothing about who owns the other end: a solo
//! client session and a hosted guest both implement [`Output`].
use super::{Side, Transport, connection::Epoch, encode, encoded_len, pairing::PairingPayload};
use mod_api::{
    PayloadBytes, PayloadFrameStage, PayloadId, PayloadSendError, PresentationSend,
    SendPresentationError, Text,
    text::{TextClick, TextContent, TextHover, TextNbtSource, TextObject},
};
use std::sync::{Arc, Weak};
use sunrise_core::nbt::Tag;
use sunrise_protocol::{connection::Framing, frame, payload_negotiation::Phase};

/// The write side of one physical connection: where a prepared reply goes.
pub trait Output: Send + Sync {
    fn transport(&self) -> &Arc<Transport>;
    fn side(&self) -> Side;
    /// Capture the connection's current writer once: preflight and the
    /// reservation then act on that same writer. Only a connection with no
    /// writer installed refuses here; a stopped writer answers its captured
    /// limits and its reservation decides whether it still takes the body.
    fn admit(&self, phase: Phase, id: &PayloadId) -> Result<Box<dyn Admission>, PayloadSendError>;
    /// Close this physical connection for `reason`.
    fn disconnect(&self, reason: &crate::text::Text);
    /// Per-endpoint diagnostics for the payload probe, never retaining the owner.
    #[cfg(any(test, feature = "test-payload-probe"))]
    fn diagnostics(&self) -> Box<dyn Fn() -> String + Send + Sync>;
}

/// One captured write side: its frame limits and the reservation that publishes
/// the body. Capturing it once preserves the reliable preflight order.
pub trait Admission: Send {
    fn framing(&self) -> Framing;
    fn capacity(&self) -> usize;
    /// A writer that stopped accepting packets still answers its captured limits.
    /// Reliable sends leave that verdict to the reservation; droppable sends
    /// refuse it before preflight.
    fn accepts_packets(&self) -> bool;
    /// Reserve an encoded packet body; the result publishes it after the handler commits.
    fn prepare(
        self: Box<Self>,
        body: Vec<u8>,
        id: &PayloadId,
    ) -> Result<Box<dyn PreparedSend>, PayloadSendError>;
    /// Reserve a whole bundle of encoded packet bodies (opening delimiter, `bodies`, closing
    /// delimiter) as one atomic publication. Only server play outputs support bundles.
    fn prepare_bundle(
        self: Box<Self>,
        _delimiter: Vec<u8>,
        bodies: Vec<(&PayloadId, Vec<u8>)>,
    ) -> Result<Box<dyn PreparedSend>, PayloadSendError> {
        let id = bodies
            .into_iter()
            .next()
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| PayloadId("minecraft:bundle_delimiter".into()));
        Err(PayloadSendError::WrongProtocol(id))
    }
    /// Reserve a whole list of encoded packet bodies as one atomic
    /// publication, wrapped in `delimiter` on both sides when one is given.
    /// Only server play outputs support packet lists.
    fn prepare_packets(
        self: Box<Self>,
        _delimiter: Option<Vec<u8>>,
        bodies: Vec<(usize, PayloadId, Vec<u8>)>,
    ) -> Result<Box<dyn PreparedSend>, (usize, PayloadSendError)> {
        let (index, id) = bodies
            .into_iter()
            .next()
            .map(|(index, id, _)| (index, id))
            .unwrap_or_else(|| (0, PayloadId("minecraft:bundle_delimiter".into())));
        Err((index, PayloadSendError::WrongProtocol(id)))
    }
}

/// A reserved outgoing frame: publishing it is the only thing a reply can do.
pub trait PreparedSend: Send {
    fn publish(self: Box<Self>) -> Result<(), PayloadSendError>;
}

/// A hosted guest's output: it can also frame a body into an entity pairing
/// bundle. Only a play connection that belongs to a guest implements it.
pub trait HostedOutput: Output {
    fn admit_hosted(
        &self,
        phase: Phase,
        id: &PayloadId,
    ) -> Result<Box<dyn HostedAdmission>, PayloadSendError>;
}

/// A hosted admission, whose reservation can become a pairing body.
pub trait HostedAdmission: Admission {
    fn prepare_hosted(
        self: Box<Self>,
        body: Vec<u8>,
        id: &PayloadId,
    ) -> Result<Box<dyn HostedPreparedSend>, PayloadSendError>;
}

/// A hosted reservation that can hand its bytes and prepaid credit to a pairing bundle.
pub trait HostedPreparedSend: PreparedSend {
    fn into_pairing(self: Box<Self>, epoch: Arc<Epoch>) -> Arc<PairingPayload>;
}

/// The configuration task a handler finishes, named without its host type.
pub trait ConfigurationTask: Send + Sync {
    fn running_ordinal_for_type(
        &self,
        task_type: &mod_api::Identifier,
    ) -> Result<usize, mod_api::ConfigurationTaskError>;
    fn finish_ordinal_under_epoch(&self, ordinal: usize);
    fn finish_type(
        &self,
        task_type: &mod_api::Identifier,
    ) -> Result<(), mod_api::ConfigurationTaskError>;
}

#[derive(Clone)]
pub struct Endpoint {
    output: Arc<dyn Output>,
    session: Option<Weak<dyn ConfigurationTask>>,
}
/// Retains no endpoint, sender, producer, writer, transport or payload lease.
#[cfg(any(test, feature = "test-payload-probe"))]
pub(super) struct Observation {
    transport: std::sync::Weak<Transport>,
    side: Side,
    diagnostics: Box<dyn Fn() -> String + Send + Sync>,
}
#[cfg(any(test, feature = "test-payload-probe"))]
impl Observation {
    pub(super) fn same_target(&self, endpoint: &Endpoint) -> bool {
        self.transport.ptr_eq(&Arc::downgrade(endpoint.transport())) && self.side == endpoint.side()
    }
    pub(super) fn diagnostics(&self) -> String {
        let connection = match self.transport.upgrade() {
            Some(transport) => transport
                .connection
                .as_ref()
                .map(|c| c.diagnostics())
                .unwrap_or_else(|| "no connection".into()),
            None => "transport owner dropped".into(),
        };
        format!("{:?}: {connection}; {}", self.side, (self.diagnostics)())
    }
}
pub enum Prepared {
    /// A reply a physical output reserved.
    Frame(Box<dyn PreparedSend>),
    /// A `Droppable` send: it reserves nothing, and publication queues it for the writer.
    Droppable(
        Arc<super::droppable::Queue>,
        Arc<mod_api::__private::game::DropCounters>,
        Vec<u8>,
    ),
}
impl Prepared {
    pub fn publish(self) -> Result<(), PayloadSendError> {
        match self {
            Self::Frame(send) => send.publish(),
            Self::Droppable(queue, counters, body) => {
                queue.push(std::time::Instant::now(), &counters, body);
                Ok(())
            }
        }
    }
}

/// A [`mod_api::PayloadBundle`] whose entry count (at most [`mod_api::PAYLOAD_BUNDLE_LIMIT`])
/// and typed payload tokens have been validated once at the host send boundary.
///
/// [`Self::validate`] is its only constructor, so [`Endpoint::prepare_bundle`] and the host
/// send paths never repeat input validation per recipient.
pub struct ValidatedBundle<'a> {
    entries: Vec<(&'a PayloadId, &'a [u8])>,
}

impl<'a> ValidatedBundle<'a> {
    /// Validate `bundle`'s entry count, `Droppable` refusal and typed tokens via the shared validator.
    pub fn validate(bundle: &'a mod_api::PayloadBundle) -> Result<Self, PayloadSendError> {
        let entries = mod_api::__private::game::validate_payload_bundle(bundle)?;
        Ok(Self { entries })
    }

    pub fn entries(&self) -> &[(&'a PayloadId, &'a [u8])] {
        &self.entries
    }
}

/// A hosted guest's endpoint: it alone can prepare a body for a pairing bundle,
/// so the wrong connection cannot compile its way into one.
pub struct HostedEndpoint(Arc<dyn HostedOutput>);
impl HostedEndpoint {
    pub fn new(output: impl HostedOutput + 'static) -> Self {
        Self(Arc::new(output))
    }
    pub fn shared(output: Arc<dyn HostedOutput>) -> Self {
        Self(output)
    }
    pub fn transport(&self) -> &Arc<Transport> {
        self.0.transport()
    }
    /// Reserve a reply and keep its prepaid credit inside the pairing body.
    pub fn prepare_pairing(
        &self,
        epoch: &Arc<Epoch>,
        id: &PayloadId,
        bytes: PayloadBytes,
    ) -> Result<Arc<PairingPayload>, PayloadSendError> {
        #[cfg(any(test, feature = "test-payload-probe"))]
        super::staging_probe::capture(&id.0, &self.endpoint());
        epoch.can_send(id)?;
        let limit = sunrise_protocol::packets::custom_payload::CLIENTBOUND_LIMIT;
        if epoch.peer.local.is_raw(&id.0) && bytes.0.len() > limit {
            return Err(PayloadSendError::PayloadTooLarge {
                id: id.clone(),
                size: bytes.0.len() as u64,
                limit: limit as u64,
            });
        }
        let len = encoded_len(epoch.phase, self.0.side(), id, bytes.0.len());
        let admission = self.0.admit_hosted(epoch.phase, id)?;
        preflight(admission.framing(), admission.capacity(), len, id)?;
        let body = encode(epoch.phase, self.0.side(), id, bytes);
        Ok(admission
            .prepare_hosted(body, id)?
            .into_pairing(epoch.clone()))
    }
    /// The shared endpoint a delivery carries.
    pub fn endpoint(&self) -> Endpoint {
        Endpoint::shared(self.0.clone())
    }
}
impl Endpoint {
    /// Wrap one write side. A connection builds its output once and hands it to
    /// [`Endpoint::shared`] for every delivery, so a delivery allocates nothing.
    pub fn new(output: impl Output + 'static) -> Self {
        Self::shared(Arc::new(output))
    }
    /// Wrap an output the physical connection already owns and shares.
    pub fn shared(output: Arc<dyn Output>) -> Self {
        Self {
            output,
            session: None,
        }
    }
    /// A hosted guest's play connection.
    pub fn server(output: impl Output + 'static) -> Self {
        Self::new(output)
    }
    /// A hosted guest's shared play connection.
    pub fn shared_server(output: Arc<dyn Output>) -> Self {
        Self::shared(output)
    }
    /// A hosted guest's configuration connection, with the task session it finishes.
    pub fn configuration(
        output: impl Output + 'static,
        session: Option<Weak<dyn ConfigurationTask>>,
    ) -> Self {
        Self::shared_configuration(Arc::new(output), session)
    }
    /// A hosted guest's configuration connection over an output it already owns.
    pub fn shared_configuration(
        output: Arc<dyn Output>,
        session: Option<Weak<dyn ConfigurationTask>>,
    ) -> Self {
        Self { output, session }
    }
    pub fn configuration_session(&self) -> Option<&Weak<dyn ConfigurationTask>> {
        self.session.as_ref()
    }
    pub fn side(&self) -> Side {
        self.output.side()
    }
    pub fn transport(&self) -> &Arc<Transport> {
        self.output.transport()
    }
    #[cfg(any(test, feature = "test-payload-probe"))]
    pub(super) fn observation(&self) -> Observation {
        Observation {
            transport: Arc::downgrade(self.transport()),
            side: self.side(),
            diagnostics: self.output.diagnostics(),
        }
    }
    /// Peer authority is checked before bytes are copied. Publication belongs to the root.
    pub fn prepare(
        &self,
        epoch: &Arc<Epoch>,
        id: &PayloadId,
        bytes: PayloadBytes,
    ) -> Result<Prepared, PayloadSendError> {
        #[cfg(any(test, feature = "test-payload-probe"))]
        super::staging_probe::capture(&id.0, self);
        epoch.can_send(id)?;
        // A raw channel keeps vanilla's clientbound custom-payload limit, by name.
        let limit = sunrise_protocol::packets::custom_payload::CLIENTBOUND_LIMIT;
        if epoch.peer.local.is_raw(&id.0) && bytes.0.len() > limit {
            return Err(PayloadSendError::PayloadTooLarge {
                id: id.clone(),
                size: bytes.0.len() as u64,
                limit: limit as u64,
            });
        }
        let len = encoded_len(epoch.phase, self.side(), id, bytes.0.len());
        if epoch.peer.local.has_droppable()
            && let Some(counters) = epoch.peer.local.droppable(&id.0)
        {
            return self.prepare_droppable(epoch, id, bytes, len, counters);
        }
        let admission = self.output.admit(epoch.phase, id)?;
        preflight(admission.framing(), admission.capacity(), len, id)?;
        let body = encode(epoch.phase, self.side(), id, bytes);
        admission.prepare(body, id).map(Prepared::Frame)
    }
    /// Prepare a whole validated clientbound play bundle (`ClientboundBundlePacket`) atomically.
    ///
    /// Empty bundles are allowed; sends outside play return [`PayloadSendError::WrongProtocol`];
    /// `Droppable` channels return [`PayloadSendError::DroppableInBundle`]. No partial bundle is
    /// ever queued. Entry count and typed tokens were already checked by [`ValidatedBundle::validate`].
    pub fn prepare_bundle(
        &self,
        epoch: &Arc<Epoch>,
        bundle: &ValidatedBundle<'_>,
    ) -> Result<Prepared, PayloadSendError> {
        let entries = bundle.entries();
        if !epoch.active() {
            return Err(PayloadSendError::StaleEpoch);
        }
        #[cfg(any(test, feature = "test-payload-probe"))]
        if let Some((id, _)) = entries.first() {
            super::staging_probe::capture(&id.0, self);
        }
        let first_id = entries
            .first()
            .map(|&(id, _)| id.clone())
            .unwrap_or_else(|| PayloadId("minecraft:bundle_delimiter".into()));
        if epoch.phase != Phase::Play {
            return Err(PayloadSendError::WrongProtocol(first_id));
        }
        if self.side() != Side::Server {
            return Err(PayloadSendError::WrongDirection(first_id));
        }
        let raw_limit = sunrise_protocol::packets::custom_payload::CLIENTBOUND_LIMIT;
        for &(id, bytes) in entries {
            epoch.can_send(id)?;
            if epoch.peer.local.has_droppable() && epoch.peer.local.droppable(&id.0).is_some() {
                return Err(PayloadSendError::DroppableInBundle(id.clone()));
            }
            if epoch.peer.local.is_raw(&id.0) && bytes.len() > raw_limit {
                return Err(PayloadSendError::PayloadTooLarge {
                    id: id.clone(),
                    size: bytes.len() as u64,
                    limit: raw_limit as u64,
                });
            }
        }
        let admission = self.output.admit(epoch.phase, &first_id)?;
        let framing = admission.framing();
        let capacity = admission.capacity();
        let delimiter = sunrise_protocol::packets::play::Clientbound::BundleDelimiter(
            sunrise_protocol::packets::Empty,
        )
        .encode();
        let mut total_len = delimiter
            .len()
            .checked_mul(2)
            .ok_or(PayloadSendError::Backpressure)?;
        for &(id, bytes) in entries {
            let len = encoded_len(Phase::Play, Side::Server, id, bytes.len());
            preflight(framing, capacity, len, id)?;
            total_len = total_len
                .checked_add(len)
                .ok_or(PayloadSendError::Backpressure)?;
        }
        if total_len > capacity {
            return Err(PayloadSendError::Backpressure);
        }
        let mut encoded = Vec::with_capacity(entries.len());
        for &(id, bytes) in entries {
            encoded.push((
                id,
                encode(Phase::Play, Side::Server, id, PayloadBytes(bytes.to_vec())),
            ));
        }
        admission
            .prepare_bundle(delimiter, encoded)
            .map(Prepared::Frame)
    }
    /// Validate a bounded list of presentation sends and prepare it as one atomic enqueue.
    /// The count cap is checked first. Budgets run before encoding, then encoded lengths are
    /// re-checked against capacity. The reservation is atomic enqueue, not delivery.
    pub fn prepare_presentation(
        &self,
        epoch: &Arc<Epoch>,
        sends: &[PresentationSend],
        bundle: bool,
    ) -> Result<Prepared, SendPresentationError> {
        if sends.len() > PACKET_BUNDLE_LIMIT {
            return Err(SendPresentationError::ListTooLong { len: sends.len() });
        }
        if self.side() != Side::Server {
            return Err(SendPresentationError::Client);
        }
        if !epoch.active() || epoch.phase != Phase::Play {
            return Err(SendPresentationError::NoConnection);
        }
        if sends.is_empty() {
            return Ok(Prepared::Frame(Box::new(EmptyPrepared)));
        }
        let admission = self
            .output
            .admit(
                epoch.phase,
                &PayloadId(presentation_label(&sends[0]).into()),
            )
            .map_err(|error| map_send_error(error, 0))?;
        check_presentation_budgets(admission.framing(), admission.capacity(), sends, bundle)?;
        let encoded = encode_presentation(sends)?;
        check_encoded_presentation(admission.framing(), admission.capacity(), &encoded, bundle)?;
        let delimiter = presentation_delimiter(bundle, encoded.len());
        admission
            .prepare_packets(
                delimiter,
                encoded
                    .into_iter()
                    .enumerate()
                    .map(|(index, (id, body))| (index, id, body))
                    .collect(),
            )
            .map(Prepared::Frame)
            .map_err(|(index, error)| map_send_error(error, index))
    }
    /// A `Droppable` send takes no reservation: it is bounded by its own queue. Frame limits
    /// still refuse here, so no waiting send can fail framing later.
    fn prepare_droppable(
        &self,
        epoch: &Arc<Epoch>,
        id: &PayloadId,
        bytes: PayloadBytes,
        len: usize,
        counters: &Arc<mod_api::__private::game::DropCounters>,
    ) -> Result<Prepared, PayloadSendError> {
        let admission = self.output.admit(epoch.phase, id)?;
        if !admission.accepts_packets() {
            return Err(PayloadSendError::Disconnected);
        }
        preflight(admission.framing(), usize::MAX, len, id)?;
        let queue = self
            .transport()
            .connection
            .as_ref()
            .and_then(|connection| connection.droppable())
            .ok_or(PayloadSendError::Disconnected)?;
        Ok(Prepared::Droppable(
            queue.clone(),
            counters.clone(),
            encode(epoch.phase, self.side(), id, bytes),
        ))
    }
    /// A failure closes this physical connection only; a client reason joins its ordered events.
    pub fn disconnect(&self, reason: Text) {
        let reason = crate::api_text::to_serialized_engine(&reason).unwrap_or_else(|error| {
            crate::text::Text::tr(
                "disconnect.genericReason",
                &[&format!("invalid payload disconnect reason: {error:?}")],
            )
        });
        self.transport().close();
        self.output.disconnect(&reason);
    }
}
const PACKET_ID_BUDGET: usize = 5;
const TEXT_PACKET_OVERHEAD: usize = PACKET_ID_BUDGET + 32;
const FIXED_PACKET_OVERHEAD: usize = PACKET_ID_BUDGET + 16;
const SOUND_PACKET_OVERHEAD: usize = PACKET_ID_BUDGET + 64;
const STOP_SOUND_PACKET_OVERHEAD: usize = PACKET_ID_BUDGET + 32;
const BUNDLE_DELIMITER_BUDGET: usize = 4;
const TEXT_NODE_OVERHEAD: usize = 64;
const STRING_OVERHEAD: usize = 8;
const TAG_NODE_OVERHEAD: usize = 16;

fn presentation_label(send: &PresentationSend) -> &'static str {
    match send {
        PresentationSend::SystemChat { .. } => "minecraft:system_chat",
        PresentationSend::ActionBar(_) => "minecraft:set_action_bar_text",
        PresentationSend::Title(_) => "minecraft:set_title_text",
        PresentationSend::Subtitle(_) => "minecraft:set_subtitle_text",
        PresentationSend::ClearTitles { .. } => "minecraft:clear_titles",
        PresentationSend::TitlesAnimation { .. } => "minecraft:set_titles_animation",
        PresentationSend::TabList { .. } => "minecraft:tab_list",
        PresentationSend::Sound { .. } => "minecraft:sound",
        PresentationSend::StopSound { .. } => "minecraft:stop_sound",
        _ => unreachable!("presentation variant"),
    }
}

fn check_presentation_budgets(
    framing: Framing,
    capacity: usize,
    sends: &[PresentationSend],
    bundle: bool,
) -> Result<(), SendPresentationError> {
    let mut aggregate: usize = if bundle && sends.len() >= 2 {
        BUNDLE_DELIMITER_BUDGET
    } else {
        0
    };
    for (index, send) in sends.iter().enumerate() {
        let estimated = estimate_presentation(send, index)?;
        preflight(
            framing,
            capacity,
            estimated,
            &PayloadId(presentation_label(send).into()),
        )
        .map_err(|error| map_send_error(error, index))?;
        aggregate = aggregate
            .checked_add(estimated)
            .ok_or(SendPresentationError::Backpressure)?;
    }
    if aggregate > capacity {
        return Err(SendPresentationError::Backpressure);
    }
    Ok(())
}

fn check_encoded_presentation(
    framing: Framing,
    capacity: usize,
    encoded: &[(PayloadId, Vec<u8>)],
    bundle: bool,
) -> Result<(), SendPresentationError> {
    let mut aggregate: usize = if bundle && encoded.len() >= 2 {
        BUNDLE_DELIMITER_BUDGET
    } else {
        0
    };
    for (index, (id, body)) in encoded.iter().enumerate() {
        preflight(framing, capacity, body.len(), id)
            .map_err(|error| map_send_error(error, index))?;
        aggregate = aggregate
            .checked_add(body.len())
            .ok_or(SendPresentationError::Backpressure)?;
    }
    if aggregate > capacity {
        return Err(SendPresentationError::Backpressure);
    }
    Ok(())
}

fn add_estimate(total: usize, value: usize) -> Result<usize, SendPresentationError> {
    total
        .checked_add(value)
        .ok_or(SendPresentationError::Backpressure)
}

fn mul_estimate(value: usize, factor: usize) -> Result<usize, SendPresentationError> {
    value
        .checked_mul(factor)
        .ok_or(SendPresentationError::Backpressure)
}

fn estimate_string(value: &str) -> Result<usize, SendPresentationError> {
    let mut total = STRING_OVERHEAD;
    for character in value.chars() {
        let bytes = if character == '\0' {
            2
        } else if (character as u32) > 0xFFFF {
            6
        } else {
            character.len_utf8()
        };
        total = add_estimate(total, bytes)?;
    }
    Ok(total)
}

fn estimate_presentation(
    send: &PresentationSend,
    index: usize,
) -> Result<usize, SendPresentationError> {
    match send {
        PresentationSend::SystemChat { text, .. } => {
            let total = add_estimate(TEXT_PACKET_OVERHEAD, 1)?;
            add_estimate(total, text_estimate(text)?)
        }
        PresentationSend::ActionBar(text)
        | PresentationSend::Title(text)
        | PresentationSend::Subtitle(text) => {
            add_estimate(TEXT_PACKET_OVERHEAD, text_estimate(text)?)
        }
        PresentationSend::ClearTitles { .. } => add_estimate(FIXED_PACKET_OVERHEAD, 1),
        PresentationSend::TitlesAnimation { .. } => add_estimate(FIXED_PACKET_OVERHEAD, 12),
        PresentationSend::TabList { header, footer } => {
            let total = add_estimate(TEXT_PACKET_OVERHEAD, text_estimate(header)?)?;
            add_estimate(total, text_estimate(footer)?)
        }
        PresentationSend::Sound {
            sound,
            position,
            volume,
            pitch,
            ..
        } => {
            if !position.iter().all(|value| value.is_finite())
                || !volume.is_finite()
                || !pitch.is_finite()
            {
                return Err(SendPresentationError::InvalidSound { index });
            }
            add_estimate(SOUND_PACKET_OVERHEAD, estimate_string(sound.as_str())?)
        }
        PresentationSend::StopSound { sound, .. } => {
            let mut total = STOP_SOUND_PACKET_OVERHEAD;
            if let Some(sound) = sound {
                total = add_estimate(total, estimate_string(sound.as_str())?)?;
            }
            Ok(total)
        }
        _ => unreachable!("presentation variant"),
    }
}

fn text_estimate(root: &Text) -> Result<usize, SendPresentationError> {
    let mut total = 0usize;
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        total = add_estimate(total, TEXT_NODE_OVERHEAD)?;
        match &node.content {
            TextContent::Literal(value) | TextContent::Keybind(value) => {
                total = add_estimate(total, estimate_string(value)?)?;
            }
            TextContent::Translatable { key, fallback, .. } => {
                total = add_estimate(total, estimate_string(key)?)?;
                if let Some(fallback) = fallback {
                    total = add_estimate(total, estimate_string(fallback)?)?;
                }
            }
            TextContent::Selector { pattern, .. } => {
                total = add_estimate(total, estimate_string(pattern)?)?;
            }
            TextContent::Score { name, objective } => {
                total = add_estimate(total, estimate_string(name)?)?;
                total = add_estimate(total, estimate_string(objective)?)?;
            }
            TextContent::Nbt { path, source, .. } => {
                total = add_estimate(total, estimate_string(path)?)?;
                let source = match source {
                    TextNbtSource::Block(value)
                    | TextNbtSource::Entity(value)
                    | TextNbtSource::Storage(value) => value,
                };
                total = add_estimate(total, estimate_string(source)?)?;
            }
            TextContent::Object(object) => match object {
                TextObject::Player { profile, .. } => {
                    if let Some(name) = &profile.name {
                        total = add_estimate(total, estimate_string(name)?)?;
                    }
                    for property in &profile.properties {
                        total = add_estimate(total, estimate_string(&property.name)?)?;
                        total = add_estimate(total, estimate_string(&property.value)?)?;
                        if let Some(signature) = &property.signature {
                            total = add_estimate(total, estimate_string(signature)?)?;
                        }
                        total = add_estimate(total, tag_estimate(&property.metadata)?)?;
                    }
                    total = add_estimate(total, tag_estimate(&profile.metadata)?)?;
                }
                TextObject::Atlas { atlas, sprite, .. } => {
                    total = add_estimate(total, estimate_string(atlas)?)?;
                    total = add_estimate(total, estimate_string(sprite)?)?;
                }
            },
        }
        if let Some(color) = &node.style.color {
            total = add_estimate(total, estimate_string(color)?)?;
        }
        if let Some(click) = &node.style.click {
            match click {
                TextClick::OpenUrl(value)
                | TextClick::SuggestCommand(value)
                | TextClick::RunCommand(value)
                | TextClick::CopyToClipboard(value) => {
                    total = add_estimate(total, estimate_string(value)?)?;
                }
                TextClick::ShowDialog(tag) => {
                    total = add_estimate(total, tag_estimate(tag)?)?;
                }
                TextClick::ChangePage(_) => {}
                TextClick::Custom { id, payload } => {
                    total = add_estimate(total, estimate_string(id)?)?;
                    if let Some(payload) = payload {
                        total = add_estimate(total, tag_estimate(payload)?)?;
                    }
                }
            }
        }
        if let Some(hover) = &node.style.hover {
            match hover {
                TextHover::Text(_) => {}
                TextHover::Item { id, components, .. } => {
                    total = add_estimate(total, estimate_string(id)?)?;
                    if let Some(components) = components {
                        total = add_estimate(total, tag_estimate(components)?)?;
                    }
                }
                TextHover::Entity { kind, .. } => {
                    total = add_estimate(total, estimate_string(kind)?)?;
                }
            }
        }
        if let Some(insertion) = &node.style.insertion {
            total = add_estimate(total, estimate_string(insertion)?)?;
        }
        if let Some(font) = &node.style.font {
            total = add_estimate(total, estimate_string(font)?)?;
        }
        total = add_estimate(total, tag_estimate(&node.style.metadata)?)?;
        total = add_estimate(total, tag_estimate(&node.metadata)?)?;
        node.visit_children(|child| pending.push(child));
    }
    Ok(total)
}

fn tag_estimate(root: &Tag) -> Result<usize, SendPresentationError> {
    let mut total = 0usize;
    let mut pending = vec![root];
    while let Some(tag) = pending.pop() {
        total = add_estimate(total, TAG_NODE_OVERHEAD)?;
        match tag {
            Tag::String(text) => {
                total = add_estimate(total, text.modified_utf8_len())?;
            }
            Tag::ByteArray(bytes) => {
                total = add_estimate(total, bytes.len())?;
            }
            Tag::List(items) => {
                total = add_estimate(total, mul_estimate(items.len(), 5)?)?;
                pending.extend(items.iter());
            }
            Tag::Compound(compound) => {
                for (key, value) in compound {
                    total = add_estimate(total, key.modified_utf8_len())?;
                    pending.push(value);
                }
            }
            Tag::IntArray(values) => {
                total = add_estimate(total, mul_estimate(values.len(), 4)?)?;
            }
            Tag::LongArray(values) => {
                total = add_estimate(total, mul_estimate(values.len(), 8)?)?;
            }
            Tag::End
            | Tag::Byte(_)
            | Tag::Short(_)
            | Tag::Int(_)
            | Tag::Long(_)
            | Tag::Float(_)
            | Tag::Double(_) => {}
        }
    }
    Ok(total)
}

fn preflight(
    framing: Framing,
    capacity: usize,
    len: usize,
    id: &PayloadId,
) -> Result<(), PayloadSendError> {
    let frame_limit = match framing {
        Framing::Memory => None,
        Framing::Network(None) => Some((PayloadFrameStage::Encoded, frame::MAX_FRAME)),
        Framing::Network(Some(_)) => {
            Some((PayloadFrameStage::Uncompressed, frame::MAX_UNCOMPRESSED))
        }
    };
    if let Some((stage, limit)) = frame_limit
        && len > limit
    {
        return Err(PayloadSendError::FrameTooLarge {
            id: id.clone(),
            stage,
            size: len as u64,
            limit: limit as u64,
        });
    }
    if len > capacity {
        return Err(PayloadSendError::Backpressure);
    }
    Ok(())
}

/// Vanilla's per-bundle packet limit (`BundlerInfo.BUNDLE_SIZE_LIMIT`).
pub const PACKET_BUNDLE_LIMIT: usize = 4096;

/// The reservation for an accepted empty packet list: publishes nothing.
struct EmptyPrepared;
impl PreparedSend for EmptyPrepared {
    fn publish(self: Box<Self>) -> Result<(), PayloadSendError> {
        Ok(())
    }
}

fn map_send_error(error: PayloadSendError, index: usize) -> SendPresentationError {
    match error {
        PayloadSendError::Backpressure => SendPresentationError::Backpressure,
        PayloadSendError::FrameTooLarge { size, limit, .. } => {
            SendPresentationError::FrameTooLarge { index, size, limit }
        }
        _ => SendPresentationError::NoConnection,
    }
}

fn presentation_delimiter(bundle: bool, len: usize) -> Option<Vec<u8>> {
    (bundle && len >= 2).then(|| {
        sunrise_protocol::packets::play::Clientbound::BundleDelimiter(
            sunrise_protocol::packets::Empty,
        )
        .encode()
    })
}

fn text_tag(text: &Text, index: usize) -> Result<Tag, SendPresentationError> {
    let component = crate::api_text::to_serialized_engine(text)
        .map_err(|_| SendPresentationError::InvalidText { index })?;
    Ok(crate::lan::data::component_nbt(&component.component()))
}

fn encode_presentation(
    sends: &[PresentationSend],
) -> Result<Vec<(PayloadId, Vec<u8>)>, SendPresentationError> {
    let mut encoded = Vec::with_capacity(sends.len());
    for (index, send) in sends.iter().enumerate() {
        let body = encode_presentation_send(send, index)?;
        encoded.push((PayloadId(presentation_label(send).into()), body));
    }
    Ok(encoded)
}

fn encode_presentation_send(
    send: &PresentationSend,
    index: usize,
) -> Result<Vec<u8>, SendPresentationError> {
    use sunrise_protocol::packets::play::{self, Clientbound};
    let body = match send {
        PresentationSend::SystemChat { text, overlay } => {
            let content = text_tag(text, index)?;
            Clientbound::SystemChat(play::SystemChat {
                content,
                overlay: *overlay,
            })
        }
        PresentationSend::ActionBar(text) => Clientbound::SetActionBarText(play::Text {
            text: text_tag(text, index)?,
        }),
        PresentationSend::Title(text) => Clientbound::SetTitleText(play::Text {
            text: text_tag(text, index)?,
        }),
        PresentationSend::Subtitle(text) => Clientbound::SetSubtitleText(play::Text {
            text: text_tag(text, index)?,
        }),
        PresentationSend::ClearTitles { reset_timings } => Clientbound::ClearTitles(play::Bool1 {
            value: *reset_timings,
        }),
        PresentationSend::TitlesAnimation {
            fade_in,
            stay,
            fade_out,
        } => Clientbound::SetTitlesAnimation(play::TitlesAnimation {
            fade_in: *fade_in,
            stay: *stay,
            fade_out: *fade_out,
        }),
        PresentationSend::TabList { header, footer } => Clientbound::TabList(play::TabList {
            header: text_tag(header, index)?,
            footer: text_tag(footer, index)?,
        }),
        PresentationSend::Sound {
            sound,
            source,
            position,
            volume,
            pitch,
            seed,
        } => {
            if !position.iter().all(|value| value.is_finite())
                || !volume.is_finite()
                || !pitch.is_finite()
            {
                return Err(SendPresentationError::InvalidSound { index });
            }
            Clientbound::Sound(play::Sound {
                sound: (-1, Some((sound.to_string(), None))),
                source: source.index() as i32,
                x: (position[0] * 8.0) as i32,
                y: (position[1] * 8.0) as i32,
                z: (position[2] * 8.0) as i32,
                volume: *volume,
                pitch: *pitch,
                seed: *seed,
            })
        }
        PresentationSend::StopSound { sound, source } => Clientbound::StopSound(play::StopSound {
            source: source.as_ref().map(|source| source.index() as i32),
            sound: sound.as_ref().map(|sound| sound.to_string()),
        }),
        _ => unreachable!("presentation variant"),
    };
    Ok(body.encode())
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use mod_api::{Identifier, SoundSource};

    fn clear_titles(reset_timings: bool) -> PresentationSend {
        PresentationSend::ClearTitles { reset_timings }
    }

    #[test]
    fn valid_typed_list_encodes_in_order_and_bundle_choice() {
        let sends = [
            clear_titles(true),
            PresentationSend::SystemChat {
                text: Text::literal("hello"),
                overlay: false,
            },
            PresentationSend::StopSound {
                sound: Some(Identifier::parse("minecraft:block.stone.place").unwrap()),
                source: Some(SoundSource::Blocks),
            },
        ];
        let encoded = encode_presentation(&sends).unwrap();
        assert_eq!(encoded.len(), 3);
        assert_eq!(encoded[0].0.0, "minecraft:clear_titles");
        assert_eq!(encoded[1].0.0, "minecraft:system_chat");
        assert_eq!(encoded[2].0.0, "minecraft:stop_sound");
        let other = encode_presentation(&[clear_titles(false)]).unwrap();
        assert_ne!(encoded[0].1, other[0].1);
        assert!(presentation_delimiter(true, 2).is_some());
        assert!(presentation_delimiter(true, 1).is_none());
        assert!(presentation_delimiter(false, 2).is_none());
        let delimiter = presentation_delimiter(true, 2).unwrap();
        assert_eq!(
            delimiter,
            sunrise_protocol::packets::play::Clientbound::BundleDelimiter(
                sunrise_protocol::packets::Empty,
            )
            .encode()
        );
    }

    #[test]
    fn oversized_estimate_refuses_before_encode_with_index() {
        let huge = PresentationSend::SystemChat {
            text: Text::literal("x".repeat(3_000_000)),
            overlay: false,
        };
        let sends = [clear_titles(true), huge];
        assert!(matches!(
            check_presentation_budgets(Framing::Network(None), usize::MAX, &sends, false),
            Err(SendPresentationError::FrameTooLarge { index: 1, .. })
        ));
    }

    #[test]
    fn aggregate_budget_refuses_backpressure() {
        let one = estimate_presentation(&clear_titles(true), 0).unwrap();
        let capacity = one + one / 2;
        let sends = [clear_titles(true), clear_titles(true)];
        assert_eq!(
            check_presentation_budgets(Framing::Memory, capacity, &sends, false),
            Err(SendPresentationError::Backpressure)
        );
    }

    #[test]
    fn invalid_sound_refuses_before_encode_at_index() {
        let sends = [
            clear_titles(true),
            PresentationSend::Sound {
                sound: Identifier::parse("minecraft:block.stone.place").unwrap(),
                source: SoundSource::Blocks,
                position: [0.0, 64.0, 0.0],
                volume: 1.0,
                pitch: f32::NAN,
                seed: 0,
            },
        ];
        assert_eq!(
            check_presentation_budgets(Framing::Memory, usize::MAX, &sends, false),
            Err(SendPresentationError::InvalidSound { index: 1 })
        );
        assert_eq!(
            encode_presentation(&sends).unwrap_err(),
            SendPresentationError::InvalidSound { index: 1 }
        );
    }

    #[test]
    fn invalid_text_refuses_at_index() {
        let mut bad = Text::literal("x");
        bad.metadata = sunrise_core::nbt::Tag::Int(7);
        let sends = [clear_titles(true), PresentationSend::ActionBar(bad)];
        assert_eq!(
            encode_presentation(&sends).unwrap_err(),
            SendPresentationError::InvalidText { index: 1 }
        );
    }

    #[test]
    fn empty_list_is_accepted_and_stages_nothing() {
        assert_eq!(
            check_presentation_budgets(Framing::Network(None), 0, &[], false),
            Ok(())
        );
        assert!(encode_presentation(&[]).unwrap().is_empty());
        assert!(presentation_delimiter(true, 0).is_none());
    }
}
