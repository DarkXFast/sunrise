//! Just Enough Items (mezz, MIT) on the arismoko/horizon fork's mod API: Hooks only (no mixins, no `[[inject]]`, no
//! game internals), so it builds against the fork's prebuilt SDK.
//!
//! What the fork gives and this uses:
//! - the item list and its search box are the game's own panel beside container screens (`panel_items`), and every
//!   click, search and key over an item comes back as `panel_event`, screen slots included (R, U, A);
//! - "+" is the fork's recipe-viewer transfer (`transfer_recipe`), with its server-side dry run
//!   (`transfer_recipe_check`) marking what is missing;
//! - recipes come from `recipes_of_type`, items' names and tooltips from `item_resource_tooltip`, tags from `tags()`;
//! - R, U and A are key mappings on Options > Controls (`register_key_mapping`), read with `mod_key`;
//! - other mods add categories with files under `assets/<ns>/jei/` (a client reload listener reads them), so they
//!   need no code of ours.
//!
//! What it draws itself, because the fork's own recipe page (`native_panel_recipes`) is not in the mod API: the recipe
//! window, over the open screen (`screen_render_post` and the `screen_*_pre` input hooks), and the bookmark bar.

mod legacy;
mod compatibility;

pub use legacy::{bookmarks, gui, layout, network, registry, search};
pub mod api;

pub use api::{
    AliasRegistration, CatalystRegistration, CategoryIcon, CategoryRegistration, ClickableArea,
    CustomIngredient, ErasedRecipe, ExtraIngredientRegistration, Focus, FocusGroup,
    GuiContainerHandler, GuiHandlerRegistration, IngredientRegistration, IngredientTypeHandler,
    IngredientTypeId, JeiPlugin, RecipeCategory, RecipeIngredientRole, RecipeLayoutBuilder,
    RecipeRegistration, RecipeSlot, RecipeTransferError, RecipeTransferHandler, RecipeTypeId,
    Rect2i, RegisteredRecipe, SubtypeInterpreter, SubtypeManager, SubtypeRegistration,
    TransferRegistration, TypedIngredient, UidContext, recipe_types,
};
pub use bookmarks::{BookmarkEntry, BookmarkList};
pub use layout::{OverlayLayout, RecipeGuiLayout};
pub use registry::{IndexedRecipe, JeiRegistry};
pub use search::{SearchEntry, SearchPrefix, SearchQuery, SearchTerm};

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

/// Mod ID matching `extras/mods/jei/sunrise-mod.toml`.
pub const MOD_ID: &str = "jei";
/// Mod version matching `builtin/jei/sunrise-mod.toml`.
pub const MOD_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Mod side matching `builtin/jei/sunrise-mod.toml`.
pub const MOD_SIDE: mod_api::Side = mod_api::Side::Both;

/// Client-side mod event posted by JEI (`host.post(&mut event)`) to discover [`JeiPlugin`]s.
///
/// This is the single plugin discovery mechanism for JEI on Sunrise:
/// - Add-on mods declare `jei` (required or `optional = true`) in `sunrise-mod.toml`
///   `[dependencies]` and subscribe with `#[subscribe]` on their `impl Hooks`:
///   ```ignore
///   #[subscribe]
///   fn on_jei_plugins(
///       &self,
///       _host: &mut dyn mod_api::ClientHost,
///       event: &mut jei::RegisterJeiPluginsEvent,
///   ) {
///       event.register(Arc::new(MyJeiPlugin));
///   }
///   ```
/// - Ordering (priority then mod load order), skipping disabled add-on mods, and per-listener
///   panic isolation are provided by Sunrise's mod-event bus (`sunrise-mod-api/src/parts/mod_events.rs`).
/// - When JEI itself is toggled off, JEI's hooks do not run, so this event is never posted and
///   optional add-on listeners never fire.
#[derive(mod_api::Event)]
#[event(id = "jei:register_plugins", side = client)]
#[non_exhaustive]
pub struct RegisterJeiPluginsEvent {
    plugins: Vec<Arc<dyn JeiPlugin>>,
}

impl RegisterJeiPluginsEvent {
    /// Create an empty plugin collection event.
    pub fn new() -> Self {
        Self {
            plugins: Vec::new(),
        }
    }

    /// Register a [`JeiPlugin`]. Duplicate plugin UIDs replace the earlier registration.
    pub fn register(&mut self, plugin: Arc<dyn JeiPlugin>) {
        let uid = plugin.plugin_uid();
        self.plugins.retain(|p| p.plugin_uid() != uid);
        self.plugins.push(plugin);
    }

    /// Collected plugins in dispatch order.
    pub fn plugins(&self) -> &[Arc<dyn JeiPlugin>] {
        &self.plugins
    }

    /// Consume the event and return the collected plugins.
    pub fn into_plugins(self) -> Vec<Arc<dyn JeiPlugin>> {
        self.plugins
    }
}

impl Default for RegisterJeiPluginsEvent {
    fn default() -> Self {
        Self::new()
    }
}

/// Process-wide JEI runtime shared by the built-in mod and any dependent native mod.
pub struct JeiRuntime {
    registrations: AtomicU64,
}

impl JeiRuntime {
    fn new() -> Self {
        Self {
            registrations: AtomicU64::new(0),
        }
    }

    /// Number of times `JeiMod::register` has executed on this runtime instance.
    pub fn registration_count(&self) -> u64 {
        self.registrations.load(Ordering::Acquire)
    }

    /// Memory address of this runtime singleton, useful for verifying cross-dylib identity.
    pub fn instance_addr(&self) -> usize {
        std::ptr::from_ref(self) as usize
    }
}

static RUNTIME: OnceLock<JeiRuntime> = OnceLock::new();

/// Access the process-wide [`JeiRuntime`] singleton.
pub fn runtime() -> &'static JeiRuntime {
    RUNTIME.get_or_init(JeiRuntime::new)
}


pub mod extra_areas;
pub mod ghost;

/// `/jei areas` is on: screens outline their extra areas.
static SHOW_AREAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Bumped by the game's change signals the index depends on besides recipes (a creative catalog built, tags reloaded):
/// `ensure_index` looks again only when this, a version or `recipes_received` moved.
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// JEI's own time per frame, for `/jei perf`: its frame hook and its screen draw hooks, summed.
mod perf {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static NANOS: AtomicU64 = AtomicU64::new(0);
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    static WORST: AtomicU64 = AtomicU64::new(0);
    /// Adds the time from its start to its drop; `frame` counts a frame (the per-frame hook).
    pub(crate) struct Timer(std::time::Instant, bool);
    impl Timer {
        pub(crate) fn start(frame: bool) -> Self {
            Timer(std::time::Instant::now(), frame)
        }
    }
    impl Drop for Timer {
        fn drop(&mut self) {
            let n = self.0.elapsed().as_nanos() as u64;
            NANOS.fetch_add(n, Relaxed);
            WORST.fetch_max(n, Relaxed);
            if self.1 {
                FRAMES.fetch_add(1, Relaxed);
            }
        }
    }
    /// Parts of the above, for `/jei perf`: the list's item draws, the screen's extra-area query.
    pub(crate) static ITEMS: AtomicU64 = AtomicU64::new(0);
    pub(crate) static AREAS: AtomicU64 = AtomicU64::new(0);
    pub(crate) fn add(part: &AtomicU64, since: std::time::Instant) {
        part.fetch_add(since.elapsed().as_nanos() as u64, Relaxed);
    }
    /// (frames, total ns, worst single hook ns, items ns, areas ns) since the last call, then reset.
    pub(crate) fn take() -> (u64, u64, u64, u64, u64) {
        (FRAMES.swap(0, Relaxed), NANOS.swap(0, Relaxed), WORST.swap(0, Relaxed), ITEMS.swap(0, Relaxed), AREAS.swap(0, Relaxed))
    }
}
mod sources;
mod port_bookmarks;
mod brewing;
mod hidden;
mod options;
mod list;
mod displays;
mod provider;
mod port_search;
mod state;
mod subtypes;
pub mod vanilla;
mod view;
mod window;

use mod_api::*;
use state::{Action, with};
use view::Focus as ViewFocus;

pub(crate) const ID: &str = "jei";
/// Whether `datapack_sync` asks the server for its recipe types (see that hook).
const SYNC_RECIPE_TYPES: bool = true;

/// A translation, or the fallback when no language has the key.
/// A screen's background dim (`Screen.renderTransparentBackground`: 16, 16, 16 at 160 of 255).
const DIM: u32 = 0xA010_1010;

pub(crate) fn tr(host: &dyn ClientHost, key: &str, fallback: &str) -> String {
    host.translate(key).unwrap_or_else(|| fallback.to_owned())
}

#[derive(Default)]
pub struct JeiMod;

/// The bound key of one of our mappings (`key.keyboard.r` by default for `show_recipe`).
fn bound(host: &dyn ClientHost, name: &str, default: &str) -> String {
    mod_key(host, ID, name).unwrap_or_else(|| default.to_owned())
}

/// The key `owner`'s mapping `id` is bound to now. The mapping's handle is resolved on first use and again when the
/// client's registration roster was replaced; None when no such mapping is registered.
fn mod_key(host: &dyn ClientHost, owner: &str, id: &str) -> Option<String> {
    static HANDLES: std::sync::Mutex<Vec<(String, String, ModKeyMappingRef)>> = std::sync::Mutex::new(Vec::new());
    let mut handles = HANDLES.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..2 {
        let mapping = match handles.iter().find(|(o, i, _)| o == owner && i == id) {
            Some((_, _, m)) => *m,
            None => {
                let m = host.mod_key_mapping(owner, id).ok()?;
                handles.push((owner.to_owned(), id.to_owned(), m));
                m
            }
        };
        match mapping.binding(host) {
            Ok((k, _)) => return Some(k.to_owned()),
            Err(ModKeyRefusal::Stale) => handles.retain(|(o, i, _)| !(o == owner && i == id)),
            Err(_) => return None,
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum KeyAct {
    Recipes,
    Uses,
    Bookmark,
}

pub(crate) fn key_act(host: &dyn ClientHost, key: &str) -> Option<KeyAct> {
    if key == bound(host, "show_recipe", "key.keyboard.r") {
        Some(KeyAct::Recipes)
    } else if key == bound(host, "show_uses", "key.keyboard.u") {
        Some(KeyAct::Uses)
    } else if key == bound(host, "bookmark", "key.keyboard.a") {
        Some(KeyAct::Bookmark)
    } else {
        None
    }
}

/// The focus of the creative screen's slot under the pointer: its stack's subtype when the item has one registered,
/// else its item.
fn creative_focus(host: &dyn ClientHost, j: &state::Jei, at: [f32; 2]) -> Option<ViewFocus> {
    if let Some(menu) = host.local_player().and_then(|p| p.container_menu(host))
        && let Some(boxes) = menu.slot_boxes(host)
        && let Some(index) = boxes.iter().position(|b| b.is_some_and(|r| state::inside(r, at)))
        && let Some(Some(stack)) = menu.slot(host, index)
    {
        let item = stack.item();
        if let Some(component) = j.subtypes.get(&item)
            && let Some(Tag::String(value)) = stack.components().and_then(|c| c.as_nbt().get(&component.as_str().into()).cloned())
        {
            let value = mod_api::serde_json::Value::String(value.to_string_lossy()).to_string();
            return Some(ViewFocus::Sub(item, component.clone(), value));
        }
        return Some(ViewFocus::Item(item));
    }
    // The creative screen gives the hovered item without its components. Its inventory tab shows the player's own
    // stacks: when every stack of that item there has the same subtype, that is the one under the pointer.
    let item = host.screen_hovered_stack()?.item();
    if let Some(component) = j.subtypes.get(&item) {
        let values: std::collections::BTreeSet<String> = host
            .local_player()
            .and_then(|p| {
                p.with_inventory(host, |view| {
                    view.iter()
                        .take_while(|(slot, _)| *slot < 36)
                        .filter(|(_, s)| s.item() == item)
                        .filter_map(|(_, s)| s.project())
                        .filter_map(|s| match s.components().and_then(|c| c.as_nbt().get(&component.as_str().into()).cloned()) {
                            Some(Tag::String(v)) => Some(mod_api::serde_json::Value::String(v.to_string_lossy()).to_string()),
                            _ => None,
                        })
                        .collect()
                })
            })
            .unwrap_or_default();
        if values.len() == 1 {
            return Some(ViewFocus::Sub(item, component.clone(), values.into_iter().next()?));
        }
    }
    Some(ViewFocus::Item(item))
}

fn act_on(jei: &mut state::Jei, act: KeyAct, focus: ViewFocus) {
    match (act, focus) {
        (KeyAct::Recipes, f) => {
            jei.open(f, false);
        }
        (KeyAct::Uses, f) => {
            jei.open(f, true);
        }
        (KeyAct::Bookmark, ViewFocus::Item(item) | ViewFocus::Sub(item, _, _)) => jei.toggle_bookmark(item),
        _ => {}
    }
}

/// What the panel leaves out before the creative tabs load: the Operator Utilities tab's items and the items no tab
/// shows.
const TECHNICAL: [&str; 14] = [
    "minecraft:command_block",
    "minecraft:chain_command_block",
    "minecraft:repeating_command_block",
    "minecraft:command_block_minecart",
    "minecraft:jigsaw",
    "minecraft:structure_block",
    "minecraft:structure_void",
    "minecraft:barrier",
    "minecraft:light",
    "minecraft:debug_stick",
    "minecraft:test_block",
    "minecraft:test_instance_block",
    "minecraft:knowledge_book",
    "minecraft:petrified_oak_slab",
];

/// Whether a card has something to show, as JEI lists no recipe it can't draw: some slot or fluid filled, its inputs
/// (when it has any) not all empty, nor its outputs, and a mob's card with at least one drop. A recipe whose items
/// no client knows (a special recipe with no ingredients, a result from a missing mod) is left out.
fn shows_something(card: &view::Card) -> bool {
    use view::Role;
    let has = |role: Role| card.slots.iter().any(|s| s.role == role);
    let filled = |role: Role| card.slots.iter().any(|s| s.role == role && !s.stacks.is_empty());
    if card.wells.iter().any(|w| !w.fluid.is_empty() && w.amount > 0) {
        return true;
    }
    if !card.slots.iter().any(|s| !s.stacks.is_empty()) {
        return false;
    }
    let input_ok = !has(Role::Input) || filled(Role::Input);
    let output_ok = !has(Role::Output) || filled(Role::Output);
    input_ok && output_ok && (card.entity.is_none() || filled(Role::Output))
}

/// Makes the index again when the providers' files or the server's recipes changed.
fn ensure_index(host: &mut dyn ClientHost, millis: u64) {
    let version = provider::VERSION.load(std::sync::atomic::Ordering::SeqCst)
        + (api::with(|r| r.version) << 32)
        + (sources::client::VERSION.load(std::sync::atomic::Ordering::SeqCst) << 48);
    // As Java JEI (`JeiStarter` once the server's recipes and tags are in): the index is made once the server's
    // recipes arrived (`recipes_received`), or when a container screen first needs the list without them, and made
    // again only on a change signal: a provider/API/sources version, `recipes_received` (join, `/reload`), `CHANGES`
    // (a creative catalog built, tags reloaded). No timers, and nothing on the frame path reads the recipes: an
    // idle frame is a few atomic loads and locks. (Counting every type's recipes on each check cost 40-110 ms on
    // Dev ba1f24e with ten mods; run every frame before 0.5.7, it took the game to 16 FPS.)
    // The first index waits for the server's sources index too (it comes a moment after the recipes): built on the
    // recipes alone and again for the sources, a join cost two ~100 ms hitches. A container screen that needs the
    // list before both arrived gets it at once.
    let quick = (version, with(|j| j.received), CHANGES.load(std::sync::atomic::Ordering::Relaxed));
    let sources_in = sources::client::has_index();
    let mut reason = String::new();
    let skip = with(|j| {
        let ready = (j.received > 0 && sources_in) || j.wants_index;
        let skip = !ready || (j.built.is_some() && j.index_quick == Some(quick));
        if !skip {
            reason = match j.index_quick {
                None => "first".to_owned(),
                Some(old) if j.built.is_none() => format!("new world {old:?}"),
                Some(old) => {
                    let what = [(old.0 != quick.0, "versions"), (old.1 != quick.1, "recipes received"), (old.2 != quick.2, "catalog or tags")];
                    what.iter().filter(|(c, _)| *c).map(|(_, w)| *w).collect::<Vec<_>>().join(", ")
                }
            };
            j.index_quick = Some(quick);
            j.index_checked = millis;
        }
        skip
    });
    if skip {
        return;
    }
    let started = std::time::Instant::now();
    let received = with(|j| j.received);
    let (built, from_tabs) = with(|j| (j.built, j.from_tabs));
    let up_to_date = built == Some((version, received));
    let counted = started.elapsed();
    let _ = from_tabs;
    // A current index only looks at the catalog the game already built (the creative screen's, or the first
    // rebuild's): reading `creative_tabs` would build it again.
    let catalog = if up_to_date {
        host.built_creative_tabs().ok().flatten()
    } else {
        host.creative_tabs(CreativeTabPermissions::Normal).ok()
    };
    let tabs = catalog.as_deref().map_or(&[][..], |catalog| catalog.tabs.as_slice());
    // The tabs as last built from: a catalog whose category tabs list no items (`shown` empty, so `from_tabs` stays
    // false) rebuilt the whole index and the panel every frame before (ten mods: ~45 ms a frame).
    let tabs_key = (
        tabs.iter().filter(|t| t.category).count(),
        tabs.iter().filter(|t| t.category).map(|t| t.display_items.len()).sum::<usize>(),
    );
    if up_to_date && (!tabs.iter().any(|t| t.category) || with(|j| j.tabs_key == Some(tabs_key))) {
        slow_note("reading the creative tabs", counted, started.elapsed());
        return;
    }
    gui::rebuild_plugins(host, false);
    let keys = host.item_keys();
    let ids: std::collections::HashMap<String, ItemKey> = keys.iter().filter_map(|k| Some((k.id(host)?.to_owned(), *k))).collect();
    // The panel lists what the creative inventory does, as JEI's own list is the search tab's items: an item no tab
    // shows (the knowledge book, the petrified oak slab) is left out, and so is the Operator Utilities tab (command
    // and structure blocks, the debug stick, barrier and light) whatever the player's permissions. Before the tabs
    // load, every item but those.
    let mut item_tabs: std::collections::HashMap<ItemKey, Vec<String>> = std::collections::HashMap::new();
    for t in tabs.iter().filter(|t| t.category) {
        let name = host.text_string(&t.display_name).to_lowercase();
        for s in &t.display_items {
            let names = item_tabs.entry(s.item()).or_default();
            if !names.contains(&name) {
                names.push(name.clone());
            }
        }
    }
    let shown: std::collections::HashSet<ItemKey> = tabs
        .iter()
        .filter(|t| t.category && t.id != "minecraft:op_blocks")
        .flat_map(|t| t.display_items.iter().map(|s| s.item()))
        .collect();
    let items: Vec<ItemKey> = keys
        .into_iter()
        .filter(|k| {
            let id = k.id(host).unwrap_or_default();
            id != "minecraft:air" && if shown.is_empty() { !TECHNICAL.contains(&id) } else { shown.contains(k) }
        })
        .collect();
    let fuels: Vec<ItemKey> = items.iter().copied().filter(|k| host.item_burn_time(*k).unwrap_or(0) > 0).collect();
    // The panel's entries: potions and enchanted books as one stack per potion and per enchantment level.
    let entries = subtypes::entries(host, &items, tabs);
    // Other mods' extra stacks (`api::register_extra_stacks`: AE2's facades), after their anchor items.
    let mut extra_names: std::collections::HashMap<(ItemKey, String), String> = std::collections::HashMap::new();
    let groups: Vec<(Option<ItemKey>, Vec<(ItemKey, String)>)> = api::extras(host)
        .into_iter()
        .map(|(after, list)| {
            let stacks = list
                .into_iter()
                .filter_map(|e| {
                    let k = *ids.get(&e.item)?;
                    if !e.name.is_empty() {
                        extra_names.insert((k, e.components.clone()), e.name.to_lowercase());
                    }
                    Some((k, e.components))
                })
                .collect();
            (ids.get(&after).copied(), stacks)
        })
        .collect();
    let extra_counts = (groups.len(), groups.iter().map(|(_, s)| s.len()).sum::<usize>());
    let mut entries = api::place_extras(entries, groups);
    // Fluids after the items, as Java JEI lists them: each world fluid a bucket holds (`ItemKey::bucket_fluid`), by
    // the bucket's id less `_bucket`, checked against the fluid's own key (the API has no public read of a fluid
    // key's id). A fluid whose bucket is named otherwise is not listed.
    {
        let states = host.block_states();
        let mut seen: Vec<String> = Vec::new();
        for k in &items {
            let Some(fluid) = k.bucket_fluid(&states) else { continue };
            let Some(id) = k.id(host).and_then(|i| i.strip_suffix("_bucket")).map(str::to_owned) else { continue };
            if host.fluid_key(&id) != Some(fluid) || seen.contains(&id) {
                continue;
            }
            let entry = (*k, format!("{}{id}", state::FLUID));
            extra_names.insert(entry.clone(), host.fluid_name(&id).to_lowercase());
            entries.push(entry);
            seen.push(id);
        }
    }
    let potions: Vec<String> = host.potions().into_iter().map(|p| p.id).collect();
    let cx = vanilla::Ctx { host, ids: &ids, fuels: &fuels, potions: &potions };
    let mut categories = vanilla::categories(&cx);
    let mut cards = vanilla::cards(&cx);
    provider::add(&cx, &mut categories, &mut cards);
    provider::add_api(&cx, &mut categories, &mut cards);
    compatibility::add(&cx, &mut categories, &mut cards);
    sources::client::add(&cx, &mut categories, &mut cards);
    cards.retain(shows_something);
    // A category nothing fills is left out of the tabs (it has no cards to show).
    let subtypes: std::collections::HashMap<ItemKey, String> =
        api::with(|r| r.subtypes.clone()).into_iter().filter_map(|(i, c)| ids.get(&i).map(|k| (*k, c))).collect();
    with(|j| {
        j.subtypes = subtypes;
        j.item_tabs = item_tabs;
        j.ids = ids;
        if j.items != entries || j.extra_names != extra_names {
            j.names.clear();
        }
        j.items = entries;
        j.extra_names = extra_names;
        j.extra_counts = extra_counts;
        let old = std::mem::replace(&mut j.categories, categories);
        j.cards = cards;
        j.built = Some((version, received));
        j.tabs_key = Some(tabs_key);
        j.from_tabs = !shown.is_empty();
        // jeiA: the open window stays, found again in the new index (it used to close).
        j.reopen_after_rebuild(&old);
        j.actions.push(Action::Panel);
    });
    eprintln!("[jei] index rebuilt in {} ms ({reason})", started.elapsed().as_millis());
    let _ = counted;
}

/// A full index check that found nothing to rebuild but took long (a frame's budget is ~16 ms) is logged.
fn slow_note(what: &str, counted: std::time::Duration, total: std::time::Duration) {
    if total.as_micros() >= 2000 {
        eprintln!("[jei] index check: {} ms ({what}; recipes counted in {} ms)", total.as_millis(), counted.as_millis());
    }
}

#[mod_api::sunrise_mod]
impl Hooks for JeiMod {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        runtime().registrations.fetch_add(1, Ordering::AcqRel);
        for (id, key, label) in [
            ("show_recipe", "key.keyboard.r", "key.jei.showRecipe"),
            ("show_uses", "key.keyboard.u", "key.jei.showUses"),
            ("bookmark", "key.keyboard.a", "key.jei.bookmark"),
        ] {
            r.register_key_mapping(
                KeyRegistration::new(id, key).label(label).context(KeyConflictContext::Gui),
            );
        }
        // jei:displays both ways: a client's "?" asks for the table, the server answers in parts.
        r.payload_handlers().registrar("1").play_bidirectional(
            PayloadId(displays::CHANNEL.into()),
            std::sync::Arc::new(displays::FromClient),
            Some(std::sync::Arc::new(displays::FromServer)),
        );
        // jei:sources both ways: a client's "?" asks for the sources' index, the server answers in parts.
        r.payload_handlers().registrar("1").play_bidirectional(
            PayloadId(sources::server::CHANNEL.into()),
            std::sync::Arc::new(sources::server::FromClient),
            Some(std::sync::Arc::new(sources::client::FromServer)),
        );
    }

    fn add_client_reload_listeners(&self, _context: &dyn ClientReloadListenerContext, event: &mut AddClientReloadListenersEvent<'_>) {
        let (Ok(id), Ok(conv)) = (Identifier::parse("jei:providers"), FileToIdConverter::json("jei")) else { return };
        if let Err(e) = event.listeners.add_listener(id, conv, provider::listener()) {
            eprintln!("[jei] provider files not read: {e:?}");
        }
    }

    fn add_server_reload_listeners(&self, _context: &dyn ReloadContext, event: &mut AddServerReloadListenersEvent<'_>) {
        let (Ok(id), Ok(conv)) = (Identifier::parse("jei:recipe_types"), FileToIdConverter::json("recipe")) else { return };
        if let Err(e) = event.listeners.add_listener(id, conv, displays::listener()) {
            eprintln!("[jei] recipe types not read: {e:?}");
        }
        sources::server::listen(event);
    }

    /// jeiA: the server sends each player its recipes of every type in force. A client's own table has only
    /// vanilla's and the content mods' recipes: without this, no card showed a native mod's recipe (AE2's controller,
    /// processors and inscriber, `/jei show ae2:controller` found nothing). Other mods' answers add to this one.
    ///
    /// Was off in 0.5.3-0.5.6: on the Nightly of 2026-11-20 any type asked for here made rejoining a saved world drop
    /// with "End of stream" (sunrise-org/sunrise#4060, fixed by #3479 in Dev 7cfdf81 and later).
    fn datapack_sync(&self, _host: &mut dyn ServerHost, event: &mut DatapackSyncEvent<'_>) {
        if !SYNC_RECIPE_TYPES {
            return;
        }
        for t in displays::sync_types() {
            if !event.recipe_types.contains(&t) {
                event.recipe_types.push(t);
            }
        }
    }

    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        displays::send(host, event.player);
        sources::server::warm();
    }

    fn client_player_logging_in(&self, _host: &mut dyn ClientHost, _event: &mut ClientPlayerLoggingInEvent) {
        with(|j| {
            j.in_world = true;
            j.built = None;
            j.wants_index = false;
        });
        sources::client::forget();
    }

    fn client_player_logging_out(&self, host: &mut dyn ClientHost, _event: &mut ClientPlayerLoggingOutEvent) {
        gui::clear_runtime_state(host);
        with(|j| {
            j.in_world = false;
            j.close();
            j.checks.clear();
            j.actions.clear();
        });
        *displays::DISPLAYS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// A creative catalog was built (the creative screen, or a read that builds it): the tabs JEI lists from may have
    /// changed. Only counted here; the next frame's `ensure_index` reads the finished catalog.
    fn build_creative_mode_tab_contents(&self, _host: HostSide<'_>, _event: &mut BuildCreativeModeTabContentsEvent<'_>) {
        CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn tags_updated(&self, _context: &dyn ReloadContext, _event: &mut TagsUpdatedEvent) {
        CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn recipes_received(&self, _host: &mut dyn ClientHost, _event: &mut RecipesReceivedEvent<'_>) {
        with(|j| j.received += 1);
    }

    fn render_frame_pre(&self, host: &mut dyn ClientHost, _event: &mut RenderFramePreEvent) {
        let _perf = perf::Timer::start(true);
        compatibility::sync_search();
        if !with(|j| j.in_world) {
            return;
        }
        let millis = host.millis();
        ensure_index(host, millis);
        sources::client::request(host, millis);
        // No display table yet: ask the server, every five seconds.
        if displays::DISPLAYS.lock().unwrap_or_else(|e| e.into_inner()).is_none()
            && with(|j| {
                let due = millis >= j.asked_displays + 5000;
                if due {
                    j.asked_displays = millis;
                }
                due
            })
        {
            displays::request(host);
        }
        with(|j| {
            j.millis = millis;
            port_bookmarks::load(j, host);
            hidden::load(j, host);
            options::load(j, host);
        });
        let actions = with(|j| std::mem::take(&mut j.actions));
        for action in actions {
            match action {
                Action::Panel => show_panel(host),
                // The game's viewer transfer: the open mod menu's `menu_transfer` part first, then the crafting grid.
                Action::Transfer(recipe, max) => host.transfer_recipe_id(&recipe, max),
                // A mod's own screen: the mod's "+" sends its own payload (`api::register_screen_transfer`).
                Action::ScreenTransfer(transfer, recipe, max) => transfer(host, &recipe, max),
                Action::PluginTransfer(transfer, max) => match transfer.run(host, max) {
                    Ok(()) => with(|j| j.close()),
                    Err(RecipeTransferError::UserFacing(message) | RecipeTransferError::MissingSlots { message, .. }) => {
                        let message = host.text_string(&message);
                        with(|j| j.actions.push(Action::Say(message)));
                    }
                    Err(RecipeTransferError::Internal) => {}
                },
                Action::Check(list) => {
                    for (display, recipe) in list {
                        if let Some(check) = host.transfer_recipe_check(&recipe) {
                            with(|j| j.checks.insert(display, check));
                        }
                    }
                }
                Action::Give(item, count) => {
                    let count = host.max_stack_size(item).unwrap_or(64).min(count);
                    if let Some(stack) = ItemStack::new(item, count)
                        && let Some(player) = host.local_player()
                    {
                        match player.give_creative(host, &stack) {
                            Ok(_) => {}
                            // Out of creative, JEI's cheat mode asks the server, which checks the
                            // player may (`/give`, operator level 2).
                            Err(CreativeGiveError::NotCreative) => {
                                if let Some(id) = item.id(host) {
                                    let _ = host.send_chat(&format!("/give @s {id} {count}"));
                                }
                            }
                            Err(e) => eprintln!("[jei] give: {e:?}"),
                        }
                    }
                }
                Action::SaveBookmarks => with(|j| port_bookmarks::save(j, host)),
                Action::SaveHidden => with(|j| hidden::save(j, host)),
                Action::SaveOptions => with(|j| options::save(j, host)),
                Action::Ghost(accept, id, stack) => accept(host, id, &stack),
                // jeiA
                Action::Say(line) => {
                    let _ = host.chat_line(Text::literal(line));
                }
            }
        }
    }

    fn panel_event(&self, host: &mut dyn ClientHost, event: &mut PanelEventEvent<'_>) {
        if event.mod_id != ID {
            return;
        }
        // The list goes back while the game still dispatches the search: only then does an empty result keep the
        // panel and its search box (sent later, it took the panel away until the world was rejoined).
        if let PanelEvent::Search(text) = event.event {
            with(|j| j.search = text.clone());
            show_panel(host);
            return;
        }
        let shift = host.modifiers().shift();
        let act = match event.event {
            PanelEvent::Key { key, .. } => key_act(host, key),
            _ => None,
        };
        with(|j| match event.event {
            PanelEvent::Clicked { index, right } => {
                let Some((item, components)) = j.listed.get(*index as usize) else { return };
                let item = *item;
                if shift {
                    // `give` hands out the plain item only: a subtype (a potion, a book) would come out as the
                    // wrong stack, so it is given nothing.
                    if components.is_empty() {
                        j.actions.push(Action::Give(item, 64));
                    }
                } else {
                    // A stack with components (a potion, a book, a mod's extra stack) opens on its subtype.
                    let focus = j.focus_of(item, components);
                    j.open(focus, *right);
                }
            }
            PanelEvent::Search(text) => {
                j.search = text.clone();
            }
            PanelEvent::Key { stack, .. } => {
                if let Some(act) = act {
                    // The stack's components come with it (a screen's slot, the creative screen's): a subtype finds
                    // only its own recipes.
                    let focus = j.focus_of(stack.item, &stack.components);
                    act_on(j, act, focus);
                }
            }
            _ => {}
        });
    }

    /// A container screen's dark background, drawn by JEI edge to edge in one even layer (vanilla's
    /// `renderTransparentBackground` colour): the game's own leaves the item panel's strip lit and doesn't reach
    /// the world beside JEI's window, so it is turned off here and `screen_render_pre` draws one over the window.
    fn screen_transparent_background(&self, _host: &dyn ClientHost, event: &mut ScreenTransparentBackgroundEvent<'_>) -> Flow {
        let container = event.screen == "inventory" || event.screen == "creative";
        if !container {
            return Flow::Continue;
        }
        Flow::Cancel
    }

    /// A tooltip the screen behind hangs from a point under JEI's open window (an inventory slot's) is not drawn:
    /// it would draw under the window. JEI's own tooltips pass.
    fn render_tooltip_pre(&self, _host: &dyn ClientHost, event: &mut RenderTooltipPreEvent<'_>) -> Flow {
        if window::OWN_TOOLTIP.load(std::sync::atomic::Ordering::Relaxed) {
            return Flow::Continue;
        }
        let at = [event.place.x as f32, event.place.y as f32];
        let under = window::OPEN_RECT.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|r| state::inside(r, at));
        if under { Flow::Cancel } else { Flow::Continue }
    }

    /// The even dark background in its place, then JEI's item list, both before the screen: the screen's own
    /// tooltips (drawn with the screen) go over the list, as in Java JEI. JEI's window and its tooltips draw after
    /// the screen (`screen_render_post`).
    fn screen_render_pre(&self, host: &dyn ClientHost, event: &mut ScreenRenderPreEvent<'_>) -> Flow {
        let _perf = perf::Timer::start(false);
        if event.screen.id == "inventory" || event.screen.id == "creative" {
            let [w, h] = event.draw.size();
            event.draw.fill([0.0, 0.0, w, h], DIM);
            let screen = event.screen;
            // Asked before JEI's state is locked: the game's answer includes JEI's own `screen_exclusion_areas`.
            let t = std::time::Instant::now();
            let areas = extra_areas::areas(host, screen);
            perf::add(&perf::AREAS, t);
            with(|j| {
                if !j.in_world {
                    return;
                }
                j.targets.clear();
                j.frame_areas.clone_from(&areas);
                if j.hide_list {
                    j.list = None;
                    j.search_focus = false;
                } else {
                    list::draw(j, host, &mut *event.draw, screen, &areas, screen.mouse);
                }
            });
        } else {
            // The window draws only over these screens (and a mod's own, which draws itself before the window):
            // another screen's tooltips stay.
            if event.screen.id != "mod" {
                *window::OPEN_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
        Flow::Continue
    }

    /// Last of every mod's (`priority = -100`): a mod that draws its own screen here (AE2's item screens) draws it
    /// under JEI's window, not over it.
    #[listener(priority = -100)]
    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        let _perf = perf::Timer::start(false);
        let screen = event.screen;
        let container = screen.id == "inventory" || screen.id == "creative";
        // `jei::api::show` and `/jei show` wait for a container screen (or a mod's own screen, `api::show_stack`):
        // the chat a command came from closes first.
        let show = if container || screen.id == "mod" { api::with(|r| r.show.take()) } else { None };
        // The "+" a mod offers on its own screen now (`api::register_screen_transfer`).
        let screen_plus = match host.mod_screen().filter(|_| screen.id == "mod") {
            Some(s) => api::screen_transfers(host, s),
            None => Vec::new(),
        };
        // While a list item is dragged: the mods' ghost targets here (`ghost`), asked before JEI's state is locked.
        let ghosts = if with(|j| j.list_press.is_some()) { ghost::targets(host, screen) } else { Vec::new() };
        // The areas the item list keeps clear of: this frame's, asked once before the screen (`screen_render_pre`): asking every mod again cost as much.
        let areas = if container { with(|j| j.frame_areas.clone()) } else { Vec::new() };
        with(|j| {
            if !j.in_world {
                return;
            }
            // jeiA: a show that finds nothing yet waits for the index to be made again (the server's recipes and
            // sources arrive a few seconds into a world), and says so in chat if it still finds nothing.
            let now = j.millis;
            let gave_up = match show {
                Some((item, components, uses)) => j.ask_show(item, components, uses, now),
                None => j.try_show(now),
            };
            if let Some(line) = gave_up {
                j.actions.push(Action::Say(line));
            }
            j.screen_plus = screen_plus;
            j.creative = screen.id == "creative";
            // The open mod menu's type, for "+" on the categories a mod moves into it (`api::register_transfer`).
            if j.menu.as_deref() != screen.menu {
                j.menu = screen.menu.map(str::to_owned);
            }
            j.bar_rect = if container && !j.hide_bookmarks { port_bookmarks::rect(j, screen.rect, &areas) } else { None };
            j.screen_rect = container.then_some(screen.rect);
            // The list needs the index even when the server's recipes never arrived (`ensure_index`).
            if container {
                j.wants_index = true;
            }
            // A container screen's targets were cleared, and its list drawn, before the screen (`screen_render_pre`).
            if !container {
                j.targets.clear();
            }
            // JEI's own item list beside a container screen (`list`), around every extra area.
            // On the creative inventory too, as JEI's list is (beside its tabs, which the areas keep clear).
            // With the recipe window open, the screen under it (the creative tabs above it too) is dimmed as
            // inactive: Java JEI's recipes are a screen of their own, so nothing of the inventory shows.
            if container && j.window.is_some() {
                let [sx, sy, sw, sh] = screen.rect;
                event.draw.fill([sx - 4.0, sy - 36.0, sw + 8.0, sh + 72.0], 0xE010_1010);
            }
            if !container {
                j.list = None;
                j.search_focus = false;
            }
            window::draw(j, host, &mut *event.draw, screen.mouse);
            // A list item dragged toward ghost targets: the targets outlined (the one under the pointer lit), the item
            // under the pointer, as Java JEI draws a drag.
            if !ghosts.is_empty()
                && let Some(stack) = list::pressed_stack(j)
            {
                let over = ghost::target_at(&ghosts, screen.mouse).map(|(g, _)| g);
                for (g, _) in &ghosts {
                    let [x, y, w, h] = g.rect;
                    let c = if over == Some(*g) { 0xFFFF_FF80 } else { 0xFF80_FF80 };
                    for r in [[x, y, w, 1.0], [x, y + h - 1.0, w, 1.0], [x, y, 1.0, h], [x + w - 1.0, y, 1.0, h]] {
                        event.draw.fill(r, c);
                    }
                    if over == Some(*g) {
                        event.draw.fill(g.rect, 0x40FF_FF80);
                    }
                }
                event.draw.gui_draw_item_with(&stack, [screen.mouse[0] - 8.0, screen.mouse[1] - 8.0], None);
            }
            // The list's tooltip (the recipe window draws its own, over everything).
            if j.window.is_none()
                && j.list.as_ref().is_some_and(|l| state::inside(l.rect, screen.mouse))
                && matches!(j.target_at(screen.mouse), Some(state::Target::Stack(_) | state::Target::Sub(..) | state::Target::Fluid(..)))
            {
                window::tooltip(j, host, &mut *event.draw, screen.mouse);
            }
        });
        // `/jei areas`: outline every area the item list keeps clear of on this screen, for mod authors checking
        // what they register (`extra_areas`).
        if SHOW_AREAS.load(std::sync::atomic::Ordering::Relaxed) {
            let labelled = extra_areas::areas_labelled(host, screen);
            for ([x, y, w, h], who) in &labelled {
                let (x, y, w, h) = (*x, *y, *w, *h);
                let draw = &mut *event.draw;
                draw.fill([x, y, w, 1.0], 0xFFFF_4040);
                draw.fill([x, y + h - 1.0, w, 1.0], 0xFFFF_4040);
                draw.fill([x, y, 1.0, h], 0xFFFF_4040);
                draw.fill([x + w - 1.0, y, 1.0, h], 0xFFFF_4040);
                // Where it came from, so a stale or wrong area names its source.
                draw.text(who, [x + 2.0, y + 2.0], 0xFFFF_8080, true);
            }
            // The same once per change in the game log, for reports.
            let line = labelled.iter().map(|(a, who)| format!("{who} [{:.0},{:.0},{:.0},{:.0}]", a[0], a[1], a[2], a[3])).collect::<Vec<_>>().join("; ");
            static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if *last != line {
                eprintln!("[jei] areas on {} ({}): {line}", screen.id, screen.menu.unwrap_or("-"));
                *last = line;
            }
        }
    }

    fn screen_exclusion_areas(&self, _host: &dyn ClientHost, event: &mut ScreenExclusionAreasEvent<'_>) {
        with(|j| event.areas.extend(j.bar_rect));
        event.areas.extend(gui::plugin_extra_areas(&event.screen).into_iter().map(Rect2i::to_f32));
    }

    fn screen_mouse_button_pressed_pre(&self, host: &mut dyn ClientHost, event: &mut ScreenMouseButtonPressedPreEvent<'_>) -> Flow {
        if overlay_screen(event.screen.id) {
            return Flow::Continue;
        }
        if event.button == 0 && with(|state| state.window.is_none())
            && let Some(types) = gui::clicked_categories(&event.screen)
            && compatibility::open_categories(host, &types)
        {
            return Flow::Cancel;
        }
        let shift = host.modifiers().shift();
        let ctrl = host.modifiers().control();
        let at = event.screen.mouse;
        with(|j| {
            // JEI's own item list: its items, page buttons and search box.
            if list::press(j, at, event.button, shift, ctrl) {
                return Flow::Cancel;
            }
            if j.window.is_some() {
                let over_window = j.window_rect.is_some_and(|r| state::inside(r, at));
                if !over_window {
                    // The item panel and the bookmarks stay live under JEI's window, as JEI's list does beside its
                    // recipe screen: a click there shows that item's recipes in the open window (the panel's click
                    // comes back as `panel_event`), and only a click on nothing closes it.
                    if port_bookmarks::press(j, at, event.button, shift) {
                        return Flow::Cancel;
                    }
                    if j.screen_rect.is_some_and(|s| at[0] >= s[0] + s[2]) {
                        return Flow::Continue;
                    }
                }
                window::click(j, at, event.button, shift);
                j.swallow_release = true;
                return Flow::Cancel;
            }
            if port_bookmarks::press(j, at, event.button, shift) { Flow::Cancel } else { Flow::Continue }
        })
    }

    fn screen_mouse_button_released_pre(&self, _host: &mut dyn ClientHost, event: &mut ScreenMouseButtonReleasedPreEvent<'_>) -> Flow {
        if overlay_screen(event.screen.id) {
            return Flow::Continue;
        }
        let at = event.screen.mouse;
        // A list item dragged onto a mod's ghost target (`ghost`): asked before JEI's state is locked, as a mod's
        // function may call JEI's API.
        let ghosts = if with(|j| j.list_press.is_some()) { ghost::targets(_host, event.screen) } else { Vec::new() };
        with(|j| {
            if let Some((g, accept)) = ghost::target_at(&ghosts, at)
                && let Some(stack) = list::pressed_stack(j)
            {
                j.list_press = None;
                j.actions.push(Action::Ghost(accept, g.id, stack));
                return Flow::Cancel;
            }
            if list::release(j, at) {
                return Flow::Cancel;
            }
            if port_bookmarks::release(j, at) {
                return Flow::Cancel;
            }
            if std::mem::take(&mut j.swallow_release) {
                return Flow::Cancel;
            }
            // A release over the item panel goes to it, as its press did.
            let on_panel = j.window_rect.is_none_or(|r| !state::inside(r, at)) && j.screen_rect.is_some_and(|s| at[0] >= s[0] + s[2]);
            if j.window.is_some() && !on_panel { Flow::Cancel } else { Flow::Continue }
        })
    }

    fn screen_mouse_dragged_pre(&self, _host: &mut dyn ClientHost, event: &mut ScreenMouseDraggedPreEvent<'_>) -> Flow {
        if overlay_screen(event.screen.id) {
            return Flow::Continue;
        }
        with(|j| if j.window.is_some() || j.dragging.is_some() || j.list_press.is_some() { Flow::Cancel } else { Flow::Continue })
    }

    fn screen_mouse_scrolled_pre(&self, _host: &mut dyn ClientHost, event: &mut ScreenMouseScrolledPreEvent<'_>) -> Flow {
        if overlay_screen(event.screen.id) {
            return Flow::Continue;
        }
        with(|j| {
            if list::scroll(j, event.scroll[1], event.screen.mouse) {
                return Flow::Cancel;
            }
            if j.window.is_none() {
                return Flow::Continue;
            }
            window::scroll(j, event.scroll[1], event.screen.mouse); // jeiA: the wheel over a slot steps it
            Flow::Cancel
        })
    }

    fn screen_key_pressed_pre(&self, host: &mut dyn ClientHost, event: &mut ScreenKeyPressedPreEvent<'_>) -> Flow {
        if overlay_screen(event.screen.id) {
            return Flow::Continue;
        }
        let act = key_act(host, event.key);
        let at = event.screen.mouse;
        // Ctrl+V into the search box: the clipboard, read before JEI's state is locked.
        let paste = if event.key == "key.keyboard.v" && host.modifiers().control() { host.clipboard_text() } else { None };
        with(|j| {
            let ctrl = host.modifiers().control();
            // Ctrl+O shows or hides JEI's item list, as Java JEI's "Toggle Item List Overlay" (saved with the options).
            if ctrl && !j.search_focus && event.key == "key.keyboard.o" {
                j.hide_list = !j.hide_list;
                j.actions.push(Action::SaveOptions);
                return Flow::Cancel;
            }
            if let Some(text) = paste.filter(|_| j.search_focus) {
                // Pasting over a Ctrl+A selection replaces it.
                let mut s = if std::mem::take(&mut j.search_all) { String::new() } else { j.search.clone() };
                s.extend(text.chars().filter(|c| !c.is_control()));
                j.set_search(s.chars().take(128).collect());
                return Flow::Cancel;
            }
            if ctrl && j.search_focus {
                match event.key {
                    // Ctrl+A selects the whole text: the next key replaces it.
                    "key.keyboard.a" => {
                        j.search_all = !j.search.is_empty();
                        return Flow::Cancel;
                    }
                    // Ctrl+C copies the search text, Ctrl+X cuts it (the box has one selection: all of it).
                    "key.keyboard.c" | "key.keyboard.x" => {
                        if !j.search.is_empty() {
                            host.set_clipboard_text(&j.search);
                            if event.key == "key.keyboard.x" {
                                j.search_all = false;
                                j.set_search(String::new());
                            }
                        }
                        return Flow::Cancel;
                    }
                    _ => {}
                }
            }
            // Ctrl+C over an item (the list, a recipe slot, a bookmark): its name to the clipboard.
            if ctrl && !j.search_focus && event.key == "key.keyboard.c" {
                let stack = match j.target_at(at) {
                    Some(state::Target::Stack(k)) => Some(ItemStack::of(k)),
                    Some(state::Target::Sub(k, c)) => Some(api::stack_with(k, 1, &c).unwrap_or_else(|| ItemStack::of(k))),
                    Some(state::Target::Bookmark(i)) => j.bookmarks.get(i).map(|k| ItemStack::of(*k)),
                    _ => None,
                };
                if let Some(stack) = stack {
                    // The name as the item's tooltip shows it ("Potion of Swiftness"), else its id.
                    let lines = ItemResource::of(&stack).tooltip(host, false, false).unwrap_or_default();
                    let name = lines.into_iter().find_map(|e| match e {
                        TooltipElement::Text(t, _) => Some(host.text_string(&t)),
                        _ => None,
                    });
                    let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| stack.item().id(host).unwrap_or_default().to_string());
                    host.set_clipboard_text(&name);
                    return Flow::Cancel;
                }
            }
            // A Ctrl+A selection: Backspace clears it all; anything else drops the selection first.
            if j.search_focus && std::mem::take(&mut j.search_all) && event.key == "key.keyboard.backspace" {
                j.set_search(String::new());
                return Flow::Cancel;
            }
            // The list's search box has the keyboard while it has focus.
            if list::key(j, event.key) {
                return Flow::Cancel;
            }
            let over = window::hovered_focus(j, at).or_else(|| window::hovered_fluid(j, at).map(ViewFocus::Fluid))
                .or_else(|| match j.target_at(at) {
                    Some(state::Target::Bookmark(i)) => j.bookmark_focus(i),
                    _ => None,
                });
            if j.window.is_none() {
                // Keys over the bookmark bar and the item list.
                let listed = match j.target_at(at) {
                    Some(state::Target::Stack(item)) => Some(ViewFocus::Item(item)),
                    Some(state::Target::Sub(item, components)) => Some(j.focus_of(item, &components)),
                    _ => None,
                }
                .filter(|_| j.list.as_ref().is_some_and(|l| state::inside(l.rect, at)));
                let bar = over.filter(|_| j.bar_rect.is_some_and(|r| state::inside(r, at)));
                if let Some(f) = listed.or(bar) {
                    if let Some(act) = act {
                        act_on(j, act, f);
                        return Flow::Cancel;
                    }
                }
                // The screen's slot under the pointer (any screen with slots), its components (a subtype) included.
                if let Some(f) = creative_focus(host, j, at) {
                    if let Some(act) = act {
                        act_on(j, act, f);
                        return Flow::Cancel;
                    }
                }
                return Flow::Continue;
            }
            match event.key {
                "key.keyboard.escape" => j.close(),
                "key.keyboard.backspace" => {
                    j.window = j.history.pop();
                }
                _ => {
                    // The bookmark key over a recipe's arrow or "+": a recipe bookmark (Java JEI's recipe bookmarks).
                    let card = match j.target_at(at) {
                        Some(state::Target::Card(i)) => j.recipe_bookmark_of(i),
                        Some(state::Target::Plus(_, recipe, _)) => {
                            j.cards.iter().position(|c| c.recipe == recipe).and_then(|i| j.recipe_bookmark_of(i))
                        }
                        _ => None,
                    };
                    if let (Some(KeyAct::Bookmark), Some((item, recipe))) = (act, card) {
                        j.toggle_bookmark_of(item, &recipe);
                    } else if let (Some(act), Some(f)) = (act, over.clone()) {
                        act_on(j, act, f);
                    }
                }
            }
            Flow::Cancel
        })
    }

    fn screen_char_typed_pre(&self, _host: &mut dyn ClientHost, event: &mut ScreenCharTypedPreEvent<'_>) -> Flow {
        if overlay_screen(event.screen.id) {
            return Flow::Continue;
        }
        with(|j| if list::typed(j, event.c) || j.window.is_some() { Flow::Cancel } else { Flow::Continue })
    }

    fn register_client_commands(&self, _host: &mut dyn ClientHost, event: &mut RegisterClientCommandsEvent<'_>) {
        for usage in ["jei", "jei debug", "jei search [text:text]", "jei show <item:item>", "jei uses <item:item>", "jei why <item:item>", "jei areas", "jei edit", "jei perf", "jei bookmarks clear"] { // jeiA: why
            event.commands.push(Command::new(usage).executes_client(move |host, invocation| {
                // The usage's words, then each argument as typed (JEI's own parsing below).
                let mut line = usage.split(' ').take_while(|w| !w.starts_with('<') && !w.starts_with('[')).collect::<Vec<_>>().join(" ");
                for name in ["text", "item"] {
                    match invocation.argument(name) {
                        Some(CommandArgumentValue::String(t)) => line = format!("{line} {t}"),
                        Some(CommandArgumentValue::Item(stack)) => {
                            if let Some(id) = stack.item().id(host) {
                                line = format!("{line} {id}");
                            }
                        }
                        _ => {}
                    }
                }
                let _ = jei_command(host, &line);
                Some(1)
            }));
        }
    }


    fn screen_closing(&self, _host: &dyn ClientHost, _event: &mut ScreenClosingEvent<'_>) {
        with(|j| {
            j.close();
            j.dragging = None;
            j.list_press = None;
            j.options_open = false;
            j.bar_rect = None;
            j.checks.clear();
        });
    }
}

/// `/jei search <text>` sets the panel's filter as typing in its box does; `/jei show|uses <item>` opens the
/// window when a container screen is next open; `/jei bookmarks clear`.
fn jei_command(_host: &mut dyn ClientHost, line: &str) -> Flow {
let line = line.trim_start_matches('/');
        let Some(rest) = line.strip_prefix("jei") else { return Flow::Continue };
        let rest = rest.trim();
        if let Some(text) = rest.strip_prefix("search") {
            with(|j| {
                j.set_search(text.trim().to_owned());
                j.actions.push(Action::Panel);
            });
        } else if let Some(item) = rest.strip_prefix("show ").or_else(|| rest.strip_prefix("uses ")) {
            let id = item.trim();
            let id = if id.contains(':') { id.to_owned() } else { format!("minecraft:{id}") };
            api::show(&id, rest.starts_with("uses"));
        } else if let Some(item) = rest.strip_prefix("why ") {
            // jeiA: why R or U finds (or doesn't find) an item: its key, the cards that make and use it by category.
            let id = item.trim();
            let id = if id.contains(':') { id.to_owned() } else { format!("minecraft:{id}") };
            let line = with(|j| why(j, &id));
            for l in line {
                let _ = _host.chat_line(Text::literal(l));
            }
        } else if rest == "edit" {
            // Java JEI's edit mode: hidden items listed again, Ctrl-click hides or shows one.
            let on = with(|j| {
                j.edit_mode = !j.edit_mode;
                j.actions.push(Action::Panel);
                j.edit_mode
            });
            let key = if on { "jei.edit.on" } else { "jei.edit.off" };
            let fallback = if on { "JEI edit mode: Ctrl-click hides an item or shows it again, Ctrl-Shift-click every stack of it" } else { "JEI edit mode off" };
            let _ = _host.chat_line(Text::literal(_host.translate(key).unwrap_or_else(|| fallback.to_owned())));
        } else if rest == "perf" {
            // JEI's own time per frame since the last `/jei perf` (frame hook + screen draw hooks).
            let (frames, nanos, worst, items, areas) = perf::take();
            let per = |n: u64| if frames == 0 { 0.0 } else { n as f64 / frames as f64 / 1000.0 };
            let line = format!(
                "[jei] perf: {:.3} us per frame over {frames} frames (worst hook {:.3} ms; item draws {:.3} us, extra areas {:.3} us)",
                per(nanos), worst as f64 / 1e6, per(items), per(areas)
            );
            eprintln!("{line}");
            let _ = _host.chat_line(Text::literal(line));
        } else if rest == "areas" {
            // Outlines, on every screen, the areas JEI's item list keeps clear of (`extra_areas`); again to stop.
            let on = !SHOW_AREAS.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
            let _ = _host.chat_line(Text::literal(format!("[jei] extra areas outlined: {on}")));
        } else if rest == "debug" {
            // What "+" needs, for testing: the server's display table and the window's answers.
            let table = displays::DISPLAYS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|m| m.len());
            let table_id = displays::of("minecraft:crafting_table");
            let line = with(|j| {
                format!(
                    "[jei] items {} cards {} categories {} types {} displays {:?} ({}) crafting_table {:?} checks {:?}",
                    j.items.len(), j.cards.len(), j.categories.len(), displays::types(), table,
                    displays::LAST.lock().unwrap_or_else(|e| e.into_inner()), table_id,
                    j.checks.iter().map(|(k, v)| (*k, v.result)).collect::<Vec<_>>()
                )
            });
            // Cards per category, and how many recipes the client lists per vanilla type.
            let per = with(|j| {
                j.categories.iter().enumerate()
                    .map(|(i, c)| format!("{} {}", c.id, j.cards.iter().filter(|k| k.category == i).count()))
                    .collect::<Vec<_>>().join(", ")
            });
            let _ = _host.chat_line(Text::literal(format!("[jei] cards: {per}")));
            let kinds = ["minecraft:crafting", "minecraft:smithing", "minecraft:smelting"]
                .iter().map(|k| format!("{k} {}", _host.recipes_of_type(k).len())).collect::<Vec<_>>().join(", ");
            let _ = _host.chat_line(Text::literal(format!("[jei] recipes: {kinds}")));
            let _ = _host.chat_line(Text::literal(format!("[jei] {}", sources::client::status())));
            // Other mods' extra stacks (`api::register_extra_stacks`): how many functions, stacks and entries.
            let extras = with(|j| {
                let with_components = j.items.iter().filter(|(_, c)| !c.is_empty()).count();
                format!(
                    "[jei] extra stacks: {} functions gave {} at the last index; entries {} ({} with components, {} named)",
                    j.extra_counts.0, j.extra_counts.1, j.items.len(), with_components, j.extra_names.len()
                )
            });
            let _ = _host.chat_line(Text::literal(extras));
            let _ = _host.chat_line(Text::literal(line));
        } else if rest.is_empty() {
            let _ = _host.chat_line(Text::literal(
                "JEI commands: /jei show, /jei uses, /jei search, /jei bookmarks clear, /jei perf.",
            ));
        } else if rest == "bookmarks clear" {
            with(|j| {
                j.bookmarks.clear();
                j.bookmark_recipes.clear();
                j.actions.push(Action::SaveBookmarks);
            });
        } else {
            return Flow::Continue;
        }
        Flow::Cancel
    }

/// `/jei why <item>`: whether JEI knows the item, and the cards that make and use it by category. // jeiA
fn why(j: &state::Jei, id: &str) -> Vec<String> {
    let Some(k) = j.ids.get(id).copied() else {
        return vec![format!("[jei] {id}: not an item this client knows")];
    };
    let count = |make: bool| -> String {
        let mut per: Vec<(String, usize)> = Vec::new();
        for c in j.cards.iter().filter(|c| if make { c.makes(k) } else { c.uses(k) }) {
            let cat = j.categories.get(c.category).map(|c| c.id.clone()).unwrap_or_default();
            match per.iter_mut().find(|(n, _)| *n == cat) {
                Some((_, n)) => *n += 1,
                None => per.push((cat, 1)),
            }
        }
        if per.is_empty() { "none".to_owned() } else { per.iter().map(|(c, n)| format!("{c} {n}")).collect::<Vec<_>>().join(", ") }
    };
    let made = count(true);
    let used = count(false);
    vec![
        format!("[jei] {id}: made by {made}"),
        format!("[jei] {id}: used by {used}"),
        format!("[jei] index {:?}, {} cards, waiting show {:?}", j.built, j.cards.len(), j.pending_show.as_ref().map(|p| &p.item)),
    ]
}

/// Sends the item list, filtered by the search text, to the game's panel.
fn show_panel(host: &mut dyn ClientHost) {
    let listed = with(|j| {
        if !j.search.is_empty() {
            port_search::ensure_names(j, host);
        }
        let mut listed = port_search::filter(j, host, &j.search.clone());
        // Hidden ingredients are listed only in edit mode (on a red background there).
        if !j.edit_mode && !j.hidden.is_empty() {
            listed.retain(|(k, c)| !hidden::is_hidden(j, *k, c));
        }
        j.listed = listed.clone();
        j.listed_gen += 1;
        listed
    });
    // The panel reads components in the item syntax (`[k=v]`); JEI keeps them as JSON.
    // JEI draws the list itself (`list`), around other mods' panels: the game's panel is left empty.
    let _ = listed;
}


#[cfg(test)]
mod card_tests {
    use super::*;
    use view::{Card, Role, Well};

    /// A recipe whose items no client knows is left out; a fluid alone is something to show.
    #[test]
    fn cards_with_nothing_to_show_are_left_out() {
        assert!(!shows_something(&Card::new(0, [100.0, 40.0], "empty")));
        let mut unresolved = Card::new(0, [100.0, 40.0], "minecraft:special");
        unresolved.slot([0.0, 0.0], Role::Input, Vec::new());
        unresolved.slot([40.0, 0.0], Role::Output, Vec::new());
        assert!(!shows_something(&unresolved));
        let mut fluid = Card::new(0, [100.0, 40.0], "melting");
        fluid.slot([0.0, 0.0], Role::Input, Vec::new());
        fluid.wells.push(Well {
            rect: [40.0, 0.0, 16.0, 40.0],
            role: Role::Output,
            fluid: "minecraft:lava".into(),
            amount: 1000,
            capacity: 1000,
            bare: false,
            overlay: None,
        });
        assert!(shows_something(&fluid));
    }
}

/// The prompts and dialogs Dev f8aa80e's screen input Pre hooks newly reach (debt-59-mounted-screen-widgets): the hooks
/// leave them alone, as on 7cfdf81, where these hooks never saw them.
fn overlay_screen(id: &str) -> bool {
    matches!(
        id,
        "command_prompt" | "link_prompt" | "code_of_conduct" | "server_pack_prompt" | "dialog" | "book_view" | "book_edit" | "book_sign" | "lectern" | "sign_editor"
    )
}

pub const MANIFEST_TOML: &str = include_str!("../sunrise-mod.toml");

pub fn mod_hooks() -> Box<dyn mod_api::Hooks> {
    Box::new(JeiMod)
}
