//! What a server publishes for its world generation at each Parts install (world open and
//! `/reload`): its resolved Part table, which the worldgen Part methods read on the workers and on
//! the server thread alike, its merged block tags, and the block-state index their states convert
//! through, with the registry that index was built from.
use super::api_values::block_state::Index;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};
use sunrise_core::identifier::validate as validate_identifier;
use sunrise_level::api_context::WorldgenReader;
use sunrise_world::registry::BlockRegistry;

/// Merged block tag map published for worldgen reads (`tag_id -> block_ids`).
pub type BlockTagMap = Arc<HashMap<String, HashSet<String>>>;

/// The published index, the registry it converts against, and the server's merged block tags.
#[derive(Clone)]
pub struct Published {
    pub index: Arc<Index>,
    pub registry: &'static BlockRegistry,
    pub block_tags: Option<BlockTagMap>,
}

static INDEX: RwLock<Option<Published>> = RwLock::new(None);

/// Held by each test that publishes: the published tables are process-wide.
#[cfg(any(test, feature = "test-support"))]
pub static PUBLISHING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Publish this server's Part table, resolved against its tags, its block registry's index
/// (the worker resource's own), and its merged block tags for the features generated from now on.
pub(in crate::game) fn publish(
    parts: Option<&mod_api::Parts>,
    index: &Arc<Index>,
    registry: &'static BlockRegistry,
    block_tags: Option<BlockTagMap>,
) {
    *INDEX.write().unwrap_or_else(PoisonError::into_inner) = Some(Published {
        index: index.clone(),
        registry,
        block_tags,
    });
    mod_api::__private::publish_worldgen_parts(parts.cloned());
}

/// The index the server published last; None before a server published one.
pub fn index() -> Option<Arc<Index>> {
    published().map(|published| published.index)
}

fn published() -> Option<Published> {
    INDEX.read().unwrap_or_else(PoisonError::into_inner).clone()
}

fn block_tag_contains(tags: &HashMap<String, HashSet<String>>, block_id: &str, tag: &str) -> bool {
    let (namespace, path) = match tag.split_once(':') {
        Some((ns, path)) => (ns, path),
        None => ("", tag),
    };
    if path.is_empty() || validate_identifier(tag).is_err() {
        return false;
    }
    if !namespace.is_empty() {
        return tags
            .get(tag)
            .is_some_and(|members| members.contains(block_id));
    }
    const PREFIX: &[u8] = b"minecraft:";
    let total = PREFIX.len() + path.len();
    if total <= 128 {
        let mut buf = [0u8; 128];
        buf[..PREFIX.len()].copy_from_slice(PREFIX);
        buf[PREFIX.len()..total].copy_from_slice(path.as_bytes());
        // `validate_identifier` guarantees `path` is ASCII, so `buf[..total]` is valid UTF-8.
        let qualified = std::str::from_utf8(&buf[..total]).unwrap_or_default();
        return tags
            .get(qualified)
            .is_some_and(|members| members.contains(block_id));
    }
    let mut qualified = String::with_capacity(total);
    qualified.push_str("minecraft:");
    qualified.push_str(path);
    tags.get(qualified.as_str())
        .is_some_and(|members| members.contains(block_id))
}

/// Runs `f` with the server's worldgen context as a mod reads it: its registries, settings,
/// `state_with_property`, `state_property`, and `block_in_tag`, which answer None before the
/// server published its index / loaded block tags. None before a server published its context.
pub(in crate::game) fn with_host<R>(
    f: impl FnOnce(&mod_api::OwningWorldgen<'_>) -> R,
) -> Option<R> {
    let context = sunrise_world::native_worldgen_hooks::context()?;
    let reader = WorldgenReader(&context);
    let published = published();
    let state_with_property = |state: mod_api::BlockState, key: &str, value: &str| {
        let published = published.as_ref()?;
        let engine = published.index.to_engine(state).ok()?;
        let set = super::native_hooks::with_property(published.registry, engine, key, value)?;
        published.index.to_api(set).ok()
    };
    let state_property = |state: mod_api::BlockState, key: &str| {
        let published = published.as_ref()?;
        let engine = published.index.to_engine(state).ok()?;
        published
            .registry
            .state(engine)?
            .properties
            .get(key)
            .map(|v| v.to_string())
    };
    let block_in_tag = |block: mod_api::BlockKey, tag: &str| {
        let published = published.as_ref()?;
        let tags = published.block_tags.as_ref()?;
        let block_id = published.index.block_name(published.registry, block)?;
        Some(block_tag_contains(tags, block_id, tag))
    };
    Some(f(&mod_api::OwningWorldgen::new(
        &reader,
        &state_with_property,
        &state_property,
        &block_in_tag,
    )))
}

/// The engine's feature callback: one feature's Part lookups read the tables published when it
/// started.
pub fn feature(place: &mut dyn FnMut()) {
    mod_api::__private::worldgen_feature(place);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::api_values::block_state;
    use mod_api::{BlockKey, WorldgenHost};
    use std::collections::BTreeMap;
    use sunrise_world::native_load_context::{DataLoadOrigin, LoadContext, LoadInputs};

    const FACTS: &str = r#"{"defaults":{"minecraft:air":0,"minecraft:dirt":1,"minecraft:stone":2,"example:mossy_soil":3},"states":[["a",true,false,"","minecraft:air"],["s",false,false,"","minecraft:dirt"],["s",false,false,"","minecraft:stone"],["s",false,false,"","example:mossy_soil"]]}"#;

    fn test_registry() -> &'static BlockRegistry {
        static REGISTRY: std::sync::OnceLock<BlockRegistry> = std::sync::OnceLock::new();
        REGISTRY.get_or_init(|| BlockRegistry::from_facts_json(FACTS.as_bytes()).unwrap())
    }

    fn publish_context() {
        let root = std::env::temp_dir().join("sunrise-worldgen-block-in-tag-tests");
        let load = LoadContext::new(
            DataLoadOrigin::ServerDataLoad,
            Arc::new(LoadInputs::new(BTreeMap::new(), root)),
            [],
        );
        sunrise_world::native_worldgen_hooks::publish_context(Arc::new(load.worldgen_context([])));
    }

    fn tag_map(entries: &[(&str, &[&str])]) -> BlockTagMap {
        Arc::new(
            entries
                .iter()
                .map(|(tag, members)| {
                    (
                        (*tag).to_owned(),
                        members.iter().map(|m| (*m).to_owned()).collect(),
                    )
                })
                .collect(),
        )
    }

    #[test]
    fn worldgen_host_block_in_tag_reads_merged_tags_on_workers_and_follows_reload() {
        let _publishing = PUBLISHING.lock().unwrap_or_else(PoisonError::into_inner);
        let registry = test_registry();
        // Capture a stale BlockKey whose slot does not exist after the table is replaced.
        struct StaleKey(Arc<std::sync::OnceLock<BlockKey>>);
        #[mod_api::__subscriptions]
        impl mod_api::Hooks for StaleKey {
            fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
                for n in 0..8 {
                    let key = r.block_key(&format!("example:stale_{n}"));
                    if n == 7 {
                        let _ = self.0.set(key);
                    }
                }
            }
        }
        let stale_slot = Arc::new(std::sync::OnceLock::new());
        crate::game::api_values::install_parts(&[mod_api::ModEntry::new(
            "stale",
            Box::new(StaleKey(stale_slot.clone())),
        )])
        .unwrap();
        let unresolved = *stale_slot.get().expect("stale key captured");
        crate::game::api_values::install_parts(&[]).unwrap();
        crate::game::api_values::resolve_block_definitions(registry).unwrap();

        let index = block_state::prepare(registry).unwrap();
        publish_context();

        let dirt = index
            .to_api(registry.default_state("minecraft:dirt").unwrap())
            .unwrap()
            .block();
        let stone = index
            .to_api(registry.default_state("minecraft:stone").unwrap())
            .unwrap()
            .block();
        let mossy = index
            .to_api(registry.default_state("example:mossy_soil").unwrap())
            .unwrap()
            .block();
        assert_eq!(mod_api::__private::block_key_id(unresolved), None);

        // Before block tags are loaded: returns None, even for malformed tag input.
        publish(None, &index, registry, None);
        with_host(|host| {
            assert_eq!(host.block_in_tag(dirt, "minecraft:dirt"), None);
            assert_eq!(host.block_in_tag(dirt, "INVALID!"), None);
            assert_eq!(host.block_in_tag(unresolved, "minecraft:dirt"), None);
        })
        .expect("context published");

        // Loaded but empty block-tag table: resolved block returns Some(false), unresolved returns None.
        publish(None, &index, registry, Some(tag_map(&[])));
        with_host(|host| {
            assert_eq!(host.block_in_tag(dirt, "dirt"), Some(false));
            assert_eq!(host.block_in_tag(unresolved, "dirt"), None);
        })
        .expect("context published");

        // Initial merged block tags (vanilla + content mod): explicit and omitted namespaces,
        // missing/empty/malformed tags, unresolved block key, and cross-thread worker reads.
        let initial = tag_map(&[
            ("minecraft:dirt", &["minecraft:dirt", "example:mossy_soil"]),
            ("example:custom_soil", &["example:mossy_soil"]),
            ("example:empty_tag", &[]),
        ]);
        publish(None, &index, registry, Some(initial));

        let worker_check = std::thread::spawn(move || {
            with_host(|host| {
                assert_eq!(host.block_in_tag(dirt, "minecraft:dirt"), Some(true));
                assert_eq!(host.block_in_tag(dirt, "dirt"), Some(true));
                assert_eq!(host.block_in_tag(dirt, ":dirt"), Some(true));
                assert_eq!(host.block_in_tag(mossy, "dirt"), Some(true));
                assert_eq!(host.block_in_tag(mossy, "example:custom_soil"), Some(true));
                assert_eq!(host.block_in_tag(stone, "minecraft:dirt"), Some(false));
                assert_eq!(host.block_in_tag(stone, "dirt"), Some(false));
                // Missing, empty, and malformed tag names return Some(false) without panicking.
                assert_eq!(host.block_in_tag(dirt, "example:missing"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "example:empty_tag"), Some(false));
                assert_eq!(host.block_in_tag(dirt, ""), Some(false));
                assert_eq!(host.block_in_tag(dirt, ":"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "minecraft:"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "#dirt"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "#minecraft:dirt"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "..:dirt"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "INVALID:dirt"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "minecraft:DIRT"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "a:b:c"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "has space"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "café"), Some(false));
                assert_eq!(host.block_in_tag(dirt, "minecraft:café"), Some(false));
                // Unresolved block key returns None, even with a malformed tag.
                assert_eq!(host.block_in_tag(unresolved, "minecraft:dirt"), None);
                assert_eq!(host.block_in_tag(unresolved, "INVALID!"), None);
            })
            .expect("worker reads published worldgen host");
        });
        worker_check.join().unwrap();

        // Successful reload publishes the new tag table atomically.
        let reloaded = tag_map(&[("minecraft:dirt", &["minecraft:stone"])]);
        publish(None, &index, registry, Some(reloaded));
        with_host(|host| {
            assert_eq!(host.block_in_tag(dirt, "dirt"), Some(false));
            assert_eq!(host.block_in_tag(stone, "dirt"), Some(true));
            assert_eq!(host.block_in_tag(mossy, "example:custom_soil"), Some(false));
        })
        .expect("context published");
    }
}
