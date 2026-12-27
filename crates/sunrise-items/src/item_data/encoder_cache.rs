//! `EncoderCache`: the encoded form of recently saved component values.
use super::*;
use mod_vocab::{__private::first_shared_value, ComponentId, EncodingKey};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, OnceLock, PoisonError};
use sunrise_core::fast_hash::FxHashMap;

/// `DataComponents.ENCODER_CACHE`'s size.
const CAPACITY: usize = 512;

/// The built-in components registered with `DataComponentType.Builder.cacheEncoding`, sorted.
const CACHED_BUILT_INS: [&str; 54] = [
    "minecraft:attack_range",
    "minecraft:attribute_modifiers",
    "minecraft:banner_patterns",
    "minecraft:bees",
    "minecraft:block_state",
    "minecraft:block_transformer",
    "minecraft:blocks_attacks",
    "minecraft:break_sound",
    "minecraft:bundle_contents",
    "minecraft:can_break",
    "minecraft:can_place_on",
    "minecraft:charged_projectiles",
    "minecraft:consumable",
    "minecraft:container",
    "minecraft:custom_name",
    "minecraft:damage_resistant",
    "minecraft:death_protection",
    "minecraft:debug_stick_state",
    "minecraft:enchantable",
    "minecraft:enchantments",
    "minecraft:equippable",
    "minecraft:firework_explosion",
    "minecraft:fireworks",
    "minecraft:food",
    "minecraft:instrument",
    "minecraft:item_model",
    "minecraft:item_name",
    "minecraft:kinetic_weapon",
    "minecraft:lodestone_tracker",
    "minecraft:lore",
    "minecraft:map_decorations",
    "minecraft:piercing_weapon",
    "minecraft:pot_decorations",
    "minecraft:potion_contents",
    "minecraft:potion_duration_scale",
    "minecraft:profile",
    "minecraft:provides_banner_patterns",
    "minecraft:provides_trim_material",
    "minecraft:recipes",
    "minecraft:repairable",
    "minecraft:sign_text_back",
    "minecraft:sign_text_front",
    "minecraft:stored_enchantments",
    "minecraft:sulfur_cube_content",
    "minecraft:suspicious_stew_effects",
    "minecraft:tool",
    "minecraft:tooltip_display",
    "minecraft:tooltip_style",
    "minecraft:trim",
    "minecraft:use_cooldown",
    "minecraft:use_remainder",
    "minecraft:weapon",
    "minecraft:writable_book_content",
    "minecraft:written_book_content",
];

/// The cached components that hold stacks.
const HOLD_STACKS: [&str; 4] = [
    "minecraft:bundle_contents",
    "minecraft:charged_projectiles",
    "minecraft:container",
    "minecraft:pot_decorations",
];

static CACHED_ENCODINGS: OnceLock<Vec<(ComponentId, EncodingKey)>> = OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
std::thread_local! {
    static TEST_CACHED: std::cell::RefCell<Option<Vec<(ComponentId, EncodingKey)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Freeze the components registered with `ComponentType::cached_encoding`.
pub fn install_cached_encodings(types: Vec<(ComponentId, EncodingKey)>) {
    if !types.is_empty() {
        let _ = CACHED_ENCODINGS.set(types);
    }
}

fn with_registered<R>(read: impl FnOnce(&[(ComponentId, EncodingKey)]) -> R) -> R {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(types) = TEST_CACHED.with_borrow(Clone::clone) {
        return read(&types);
    }
    read(CACHED_ENCODINGS.get().map_or(&[], Vec::as_slice))
}

/// Run `f` with `types` as this thread's components registered with `cached_encoding`.
#[cfg(any(test, feature = "test-support"))]
pub fn with_cached_encodings_for_tests<R>(
    types: &[(&str, EncodingKey)],
    f: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<Vec<(ComponentId, EncodingKey)>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_CACHED.set(self.0.take());
        }
    }
    let types = types
        .iter()
        .map(|(id, key)| (ComponentId::new(id).expect("a component id"), key.clone()))
        .collect();
    let _restore = Restore(TEST_CACHED.replace(Some(types)));
    f()
}

/// Which method of a component's Java value a key stands for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads {
    Equals,
    HashCode,
}

/// What `reads` takes of `value`.
fn key_of(value: &Tag, key: &EncodingKey, reads: Reads) -> Tag {
    let names = match key {
        EncodingKey::Fields(names) => Some(names),
        EncodingKey::HashedApart { equals, hash, .. } => hash
            .as_ref()
            .filter(|_| reads == Reads::HashCode)
            .or(equals.as_ref()),
        _ => None,
    };
    match (names, value) {
        (Some(names), Tag::Compound(fields)) => Tag::Compound(
            names
                .iter()
                .filter_map(|name| Some((name.as_str().into(), fields.get_str(name)?.clone())))
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn key_for(id: &str, value: &Tag, reads: Reads) -> Option<Tag> {
    with_registered(|types| {
        let (_, key) = types.iter().find(|(known, _)| known.as_str() == id)?;
        Some(key_of(value, key, reads))
    })
}

/// What `hashCode` takes of the component `id` of `stack`, whose value is `value`.
fn hash_key(stack: &ItemStack, id: &str, value: &Tag) -> Option<Tag> {
    let at_creation = with_registered(|types| {
        types.iter().any(|(known, key)| {
            known.as_str() == id
                && matches!(
                    key,
                    EncodingKey::HashedApart {
                        at_creation: true,
                        ..
                    }
                )
        })
    });
    let shared = stack.data().and_then(|data| data.shared.get(id));
    let first = shared.filter(|_| at_creation).map(first_shared_value);
    key_for(id, first.as_ref().unwrap_or(value), Reads::HashCode)
}

/// Whether any component's `hashCode` reads something else than its `equals`.
fn any_hashed_apart() -> bool {
    with_registered(|types| {
        types
            .iter()
            .any(|(_, key)| matches!(key, EncodingKey::HashedApart { .. }))
    })
}

/// The value an entry was made for: Java's key refers to the object, so it changes with it.
#[derive(Debug)]
enum Cached {
    Shared(SharedComponent),
    /// The stack whose component holds other stacks, and so their shared values.
    Holder(Box<ItemStack>),
    Key(Tag),
}

#[derive(Debug)]
struct Entry {
    used: u64,
    id: Box<str>,
    value: Cached,
    encoded: Tag,
}

impl Entry {
    fn matches(&self, id: &str, key: &Tag) -> bool {
        &*self.id == id
            && match &self.value {
                Cached::Shared(shared) => {
                    key_for(id, &shared.value(), Reads::Equals).as_ref() == Some(key)
                }
                Cached::Holder(stack) => holder_key(stack, id, Reads::Equals).as_ref() == Some(key),
                Cached::Key(cached) => cached == key,
            }
    }
}

#[derive(Debug, Default)]
struct Entries {
    /// By the key's hash when the entry was made.
    by_hash: FxHashMap<u64, Vec<Entry>>, // LOOKUP
    /// Last use to hash, oldest first.
    by_use: BTreeMap<u64, u64>,
    uses: u64,
}

impl Entries {
    fn get(&mut self, hash: u64, id: &str, key: &Tag) -> Option<Tag> {
        let entry = self
            .by_hash
            .get_mut(&hash)?
            .iter_mut()
            .rev() // Guava chains a new entry first, so it answers for an older one that came to equal it.
            .find(|entry| entry.matches(id, key))?;
        self.uses += 1;
        self.by_use.remove(&entry.used);
        self.by_use.insert(self.uses, hash);
        entry.used = self.uses;
        Some(entry.encoded.clone())
    }

    fn insert(&mut self, hash: u64, id: &str, value: Cached, encoded: Tag) {
        self.uses += 1;
        self.by_use.insert(self.uses, hash);
        self.by_hash.entry(hash).or_default().push(Entry {
            used: self.uses,
            id: id.into(),
            value,
            encoded,
        });
        if self.by_use.len() > CAPACITY
            && let Some((used, hash)) = self.by_use.pop_first()
            && let Some(entries) = self.by_hash.get_mut(&hash)
        {
            entries.retain(|entry| entry.used != used);
            if entries.is_empty() {
                self.by_hash.remove(&hash);
            }
        }
    }
}

/// `net.minecraft.util.EncoderCache`, for the stacks one world saves. It takes part only while a
/// component is registered with `ComponentType::cached_encoding`; the built-in components that
/// Java caches then share its 512 entries.
#[derive(Debug, Default)]
pub struct EncoderCache(Mutex<Entries>);

impl EncoderCache {
    /// Whether any component is registered with `cached_encoding`.
    pub(super) fn takes_part() -> bool {
        with_registered(|types| !types.is_empty())
    }

    /// Forget every encoding: another world's registries are other `RegistryOps`, so none of its
    /// saves finds them in Java.
    pub fn clear(&self) {
        *self.entries() = Entries::default();
    }

    /// How many encodings are kept.
    #[cfg(any(test, feature = "test-support"))]
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.entries().by_use.len()
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Entries> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Turn a [`keyed_patch`] of `stack` into its saved form.
    pub(super) fn encode_patch(&self, stack: &ItemStack, patch: &mut Tag) {
        if let Tag::Compound(entries) = patch {
            entries.for_each_mut(|id, value| self.encode(stack, &id.to_string_lossy(), value));
        }
    }

    fn encode(&self, stack: &ItemStack, id: &str, value: &mut Tag) {
        let own = key_for(id, value, Reads::Equals);
        let built_in = own.is_none();
        if built_in && CACHED_BUILT_INS.binary_search(&id).is_err() {
            return;
        }
        let key = own.unwrap_or_else(|| value.clone());
        let holds = built_in && HOLD_STACKS.contains(&id);
        let hashed = match any_hashed_apart() {
            true if holds => holder_key(stack, id, Reads::HashCode),
            true => hash_key(stack, id, value),
            false => None,
        };
        let mut hasher = DefaultHasher::new();
        (id, hashed.as_ref().unwrap_or(&key)).hash(&mut hasher);
        let hash = hasher.finish();
        let known = self.entries().get(hash, id, &key);
        if let Some(encoded) = known {
            *value = encoded;
            return;
        }
        if built_in && let Some(encoded) = self.encode_nested(stack, id) {
            *value = encoded;
        }
        let shared = stack.data().and_then(|data| data.shared.get(id));
        let cached = match shared {
            Some(shared) => Cached::Shared(shared.clone()),
            None if holds => Cached::Holder(Box::new(stack.clone())),
            None => Cached::Key(key),
        };
        self.entries().insert(hash, id, cached, value.clone());
    }

    /// The saved form of a component that holds stacks, whose own components are cached too.
    fn encode_nested(&self, stack: &ItemStack, id: &str) -> Option<Tag> {
        if !HOLD_STACKS.contains(&id) {
            return None;
        }
        let nested = |nested: &ItemStack| {
            let mut patch = keyed_patch(nested, Reads::Equals);
            if let Some(patch) = &mut patch {
                self.encode_patch(nested, patch);
            }
            template_tag(nested, patch)
        };
        encode_persistent_components(stack, false, &|known| known == id, &nested)?
            .get(id)
            .cloned()
    }
}

/// What `reads` takes of the component `id` of `stack`, which holds other stacks.
fn holder_key(stack: &ItemStack, id: &str, reads: Reads) -> Option<Tag> {
    keyed_patch(stack, reads)?.get(id).cloned()
}

/// The persistent patch of `stack` with its own values as they are, and only what `reads` takes of
/// those that the stacks inside it opted in: Java's key of a component that holds stacks.
pub(super) fn keyed_patch(stack: &ItemStack, reads: Reads) -> Option<Tag> {
    encode_persistent_components(stack, true, &|_| true, &|nested| {
        let mut patch = keyed_patch(nested, reads);
        if let Some(Tag::Compound(entries)) = &mut patch {
            entries.for_each_mut(|id, value| {
                let id = id.to_string_lossy();
                let key = match reads {
                    Reads::Equals => key_for(&id, value, reads),
                    Reads::HashCode => hash_key(nested, &id, value),
                };
                if let Some(key) = key {
                    *value = key;
                }
            });
        }
        template_tag(nested, patch)
    })
}

#[cfg(test)]
#[path = "encoder_cache_tests.rs"]
mod tests;
