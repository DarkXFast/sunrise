use super::*;
use crate::item_nbt::{item_from_nbt, item_to_nbt};
use crate::items::Items;
use mod_vocab::Component;
use mod_vocab::testing::{FakeHost, with_shared_components};

const ENGINE: &str = "test:engine";

/// An engine whose Java `equals` compares its serial alone.
struct Engine;
impl Component for Engine {
    type Value = (i32, i32);
    fn id(&self) -> &str {
        ENGINE
    }
    fn decode(&self, value: &Tag) -> Option<(i32, i32)> {
        match (value.get("serial"), value.get("energy")) {
            (Some(Tag::Int(serial)), Some(Tag::Int(energy))) => Some((*serial, *energy)),
            _ => None,
        }
    }
    fn encode(&self, (serial, energy): (i32, i32)) -> Tag {
        Tag::compound([("serial", Tag::Int(serial)), ("energy", Tag::Int(energy))])
    }
}

fn by_serial() -> EncodingKey {
    EncodingKey::Fields(vec!["serial".into()])
}

fn with_engines(key: EncodingKey, test: impl FnOnce(&Items)) {
    with_shared_components(&[ENGINE], || {
        with_cached_encodings_for_tests(&[(ENGINE, key)], || test(&Items::default()));
    });
}

fn engine(serial: i32, energy: i32) -> ItemStack {
    let mut stack = ItemStack::new("minecraft:stone", 1);
    stack
        .data_mut()
        .set_other(ENGINE, Some(Engine.encode((serial, energy))));
    stack
}

fn set_energy(stack: &ItemStack, energy: i32) {
    let shared = stack.data().unwrap().shared().get(ENGINE).unwrap();
    shared
        .mutate(&mut FakeHost::new(), &Engine, |value| value.1 = energy)
        .unwrap();
}

/// The energy that a save of `stack` writes, as the stack loaded from it reads it.
fn saved(stack: &ItemStack, items: &Items) -> i32 {
    let loaded = item_from_nbt(&item_to_nbt(stack, items)).unwrap();
    let value = loaded.data().unwrap().value(ENGINE).unwrap().into_owned();
    Engine.decode(&value).unwrap().1
}

fn named(name: usize) -> ItemStack {
    let mut stack = ItemStack::new("minecraft:stone", 1);
    stack.data_mut().custom_name = Some(Tag::String(format!("{name}").as_str().into()));
    stack
}

#[test]
fn the_first_save_writes_the_value_and_later_ones_that_same_form() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        set_energy(&stack, 20);
        assert_eq!(saved(&stack, items), 20, "never saved before");
        set_energy(&stack, 30);
        assert_eq!(saved(&stack, items), 20, "saved, then changed in place");
        assert_eq!(saved(&stack.clone(), items), 20);
    });
}

#[test]
fn another_stack_with_the_same_key_writes_the_cached_form() {
    with_engines(by_serial(), |items| {
        assert_eq!(saved(&engine(1, 10), items), 10);
        assert_eq!(saved(&engine(1, 99), items), 10);
        assert_eq!(saved(&engine(2, 99), items), 99);
    });
}

#[test]
fn a_changed_key_misses_and_the_old_key_hits_again() {
    with_engines(EncodingKey::Value, |items| {
        let stack = engine(1, 10);
        assert_eq!(saved(&stack, items), 10);
        set_energy(&stack, 20);
        assert_eq!(saved(&stack, items), 20);
        assert_eq!(items.encoder_cache().len(), 2);
        assert_eq!(saved(&engine(1, 10), items), 10);
        assert_eq!(items.encoder_cache().len(), 3, "its entry's value changed");
        set_energy(&stack, 10);
        assert_eq!(saved(&stack, items), 10);
        assert_eq!(items.encoder_cache().len(), 3);
    });
}

#[test]
fn the_built_in_cached_components_push_the_oldest_entry_out() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        assert_eq!(saved(&stack, items), 10);
        set_energy(&stack, 20);
        for name in 1..CAPACITY {
            item_to_nbt(&named(name), items);
        }
        assert_eq!(items.encoder_cache().len(), CAPACITY);
        assert_eq!(saved(&stack, items), 10, "the last of 512, now the newest");
        for name in CAPACITY..2 * CAPACITY - 1 {
            item_to_nbt(&named(name), items);
        }
        assert_eq!(saved(&stack, items), 10);
        for name in 0..CAPACITY {
            item_to_nbt(&named(2 * CAPACITY + name), items);
        }
        assert_eq!(items.encoder_cache().len(), CAPACITY);
        assert_eq!(saved(&stack, items), 20, "512 others since its last use");
    });
}

#[test]
fn a_component_that_java_does_not_cache_takes_no_entry() {
    with_engines(by_serial(), |items| {
        let mut stack = ItemStack::new("minecraft:stone", 1);
        stack.data_mut().repair_cost = 3;
        stack.data_mut().set_other("test:plain", Some(Tag::Int(1)));
        item_to_nbt(&stack, items);
        assert_eq!(items.encoder_cache().len(), 0);
    });
}

#[test]
fn a_cleared_cache_writes_the_value_as_it_is() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        saved(&stack, items);
        set_energy(&stack, 20);
        let reloaded = items.clone();
        assert_eq!(saved(&stack, &reloaded), 10, "one cache per world");
        items.encoder_cache().clear();
        assert_eq!(saved(&stack, &reloaded), 20);
        assert_eq!(saved(&stack, &Items::default()), 20);
    });
}

#[test]
fn a_stack_inside_another_writes_its_cached_form() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        let mut chest = ItemStack::new("minecraft:chest", 1);
        chest.data_mut().container.push((3, stack.clone()));
        let energy = |chest: &ItemStack| {
            let loaded = item_from_nbt(&item_to_nbt(chest, items)).unwrap();
            let nested = &loaded.data().unwrap().container[0];
            assert_eq!(nested.0, 3);
            let value = nested.1.data().unwrap().value(ENGINE).unwrap().into_owned();
            Engine.decode(&value).unwrap()
        };
        assert_eq!(energy(&chest), (1, 10));
        set_energy(&stack, 20);
        assert_eq!(energy(&chest), (1, 10));
        let mut bundle = ItemStack::new("minecraft:bundle", 1);
        bundle.data_mut().bundle_contents.push(stack.clone());
        let loaded = item_from_nbt(&item_to_nbt(&bundle, items)).unwrap();
        let inside = &loaded.data().unwrap().bundle_contents[0];
        assert_eq!(inside, &engine(1, 10), "the stack's own entry");

        assert_eq!(energy(&chest), (1, 10));
        for name in 1..CAPACITY {
            item_to_nbt(&named(name), items);
        }
        set_energy(&stack, 30);
        assert_eq!(energy(&chest), (1, 10), "the chest's entry outlives it");
        assert_eq!(saved(&stack, items), 30);
        items.encoder_cache().clear();
        assert_eq!(energy(&chest), (1, 30));
    });
}

const STEW: &str = "test:stew";

/// A held stack, whose Java `equals` compares it all and whose `hashCode` leaves the count out. One of 0 is empty and saves as `{}`.
struct Stew;
impl Component for Stew {
    type Value = i32;
    fn id(&self) -> &str {
        STEW
    }
    fn decode(&self, value: &Tag) -> Option<i32> {
        match (value, value.get("count")) {
            (Tag::Compound(_), None) => Some(0),
            (_, Some(Tag::Int(count))) => Some(*count),
            _ => None,
        }
    }
    fn encode(&self, count: i32) -> Tag {
        if count == 0 {
            return Tag::Compound(Default::default());
        }
        Tag::compound([
            ("id", Tag::String("test:mushrooms".into())),
            ("components", Tag::compound([("hot", Tag::Int(1))])),
            ("count", Tag::Int(count)),
        ])
    }
}

fn stew(count: i32) -> ItemStack {
    let mut stack = ItemStack::new("minecraft:stone", 1);
    let value = Stew.encode(count);
    stack.data_mut().set_other(STEW, Some(value));
    stack
}

fn set_count(stack: &ItemStack, count: i32) {
    let shared = stack.data().unwrap().shared().get(STEW).unwrap();
    shared
        .mutate(&mut FakeHost::new(), &Stew, |value| *value = count)
        .unwrap();
}

/// The count that a save of `stack` writes, as the stack loaded from it reads it.
fn saved_count(stack: &ItemStack, items: &Items) -> i32 {
    let loaded = item_from_nbt(&item_to_nbt(stack, items)).unwrap();
    let value = loaded.data().unwrap().value(STEW).unwrap().into_owned();
    Stew.decode(&value).unwrap()
}

fn with_stews(key: EncodingKey, test: impl FnOnce(&Items)) {
    with_shared_components(&[STEW], || {
        with_cached_encodings_for_tests(&[(STEW, key)], || test(&Items::default()));
    });
}

fn hashed_without_count(equals: EncodingKey) -> EncodingKey {
    equals.hashed_by(["id", "components"])
}

/// An entry is found by the hash it was made with and compared as its value is now.
#[test]
fn a_field_that_only_equals_reads_is_compared_as_it_is_now() {
    let named = ["id", "components", "count"].map(String::from).to_vec();
    for equals in [EncodingKey::Value, EncodingKey::Fields(named)] {
        with_stews(hashed_without_count(equals), |items| {
            let [first, three, two] = [4, 3, 2].map(stew);
            assert_eq!(saved_count(&first, items), 4);
            set_count(&first, 3);
            assert_eq!(saved_count(&first, items), 4, "saved before the change");
            assert_eq!(saved_count(&three, items), 4, "equals the changed value");
            assert_eq!(saved_count(&two, items), 2, "equals no entry");
            assert_eq!(items.encoder_cache().len(), 2);
            assert_eq!([3, 2].map(|count| saved_count(&stew(count), items)), [4, 2]);
            assert_eq!(saved_count(&stew(4), items), 4);
            assert_eq!(items.encoder_cache().len(), 3, "no entry equals 4 any more");
        });
    }
}

#[test]
fn the_newest_of_two_entries_that_came_to_be_equal_answers() {
    for (changed_first, expected) in [(true, 3), (false, 4)] {
        with_stews(hashed_without_count(EncodingKey::Value), |items| {
            let [changed, three, two] = [4, 3, 2].map(stew);
            let [first, second] = if changed_first {
                [&changed, &three]
            } else {
                [&three, &changed]
            };
            for stack in [first, second, &two] {
                saved_count(stack, items);
            }
            set_count(&changed, 3);
            assert_eq!(saved_count(&changed, items), expected);
            assert_eq!(saved_count(&three, items), expected);
            assert_eq!(saved_count(&two, items), 2);
        });
    }
}

#[test]
fn a_changed_field_that_the_hash_reads_too_is_saved() {
    with_stews(EncodingKey::Value, |items| {
        let first = stew(4);
        assert_eq!(saved_count(&first, items), 4);
        set_count(&first, 3);
        assert_eq!(saved_count(&first, items), 3);
        assert_eq!(saved_count(&stew(3), items), 3);
        assert_eq!(saved_count(&stew(2), items), 2);
    });
}

/// A hash computed in the constructor finds the entry of a stew that was emptied after its save, and none for one emptied before it.
#[test]
fn a_hash_made_at_creation_outlasts_a_change_of_what_it_reads() {
    let key = || hashed_without_count(EncodingKey::Value).hashed_at_creation();
    with_stews(key(), |items| {
        let saved = stew(1);
        assert_eq!(saved_count(&saved, items), 1);
        set_count(&saved, 0);
        assert_eq!(saved_count(&saved, items), 1, "saved before it was emptied");
        assert_eq!(saved_count(&saved.clone(), items), 1);
        assert_eq!(items.encoder_cache().len(), 1);
        assert_eq!(saved_count(&stew(0), items), 0, "made empty: another hash");
        let same_hash = stew(1);
        set_count(&same_hash, 0);
        assert_eq!(saved_count(&same_hash, items), 1, "equals the emptied one");
    });
    with_stews(key(), |items| {
        let unsaved = stew(1);
        set_count(&unsaved, 0);
        assert_eq!(item_to_nbt(&unsaved, items), item_to_nbt(&stew(0), items));
        assert_eq!(saved_count(&unsaved, items), 0, "never saved as 1");
        set_count(&unsaved, 5);
        assert_eq!(saved_count(&unsaved, items), 0, "its entry keeps the hash");
    });
}

/// The hash fields default to those `equals` compares.
#[test]
fn a_whole_value_can_keep_the_hash_of_its_creation() {
    with_stews(EncodingKey::Value.hashed_at_creation(), |items| {
        let first = stew(4);
        assert_eq!(saved_count(&first, items), 4);
        set_count(&first, 3);
        assert_eq!(saved_count(&first, items), 4);
        assert_eq!(saved_count(&stew(3), items), 3, "made with another hash");
    });
}

/// Without the option, a change of what the hash reads leaves the old entry behind.
#[test]
fn a_live_hash_misses_the_entry_after_a_change_of_what_it_reads() {
    with_stews(hashed_without_count(EncodingKey::Value), |items| {
        let first = stew(1);
        assert_eq!(saved_count(&first, items), 1);
        set_count(&first, 0);
        assert_eq!(saved_count(&first, items), 0);
        assert_eq!(items.encoder_cache().len(), 2);
    });
}

/// A chest saved with a stew that is emptied in place finds its own entry by the stew's first hash.
#[test]
fn a_held_value_keeps_the_hash_of_its_creation() {
    let chest_counts = |key: EncodingKey| {
        let mut out = [0; 2];
        with_stews(key, |items| {
            let stew = stew(1);
            let mut chest = ItemStack::new("minecraft:chest", 1);
            chest.data_mut().container.push((0, stew.clone()));
            for (count, out) in [1, 0].into_iter().zip(&mut out) {
                set_count(&stew, count);
                let loaded = item_from_nbt(&item_to_nbt(&chest, items)).unwrap();
                let nested = &loaded.data().unwrap().container[0].1;
                let value = nested.data().unwrap().value(STEW).unwrap().into_owned();
                *out = Stew.decode(&value).unwrap();
            }
        });
        out
    };
    let live = hashed_without_count(EncodingKey::Value);
    assert_eq!(chest_counts(live.clone().hashed_at_creation()), [1, 1]);
    assert_eq!(chest_counts(live), [1, 0]);
}

/// A chest's own entry hashes and compares the values inside it as their Java methods do.
#[test]
fn a_value_inside_a_held_stack_is_compared_as_it_is_now() {
    with_stews(hashed_without_count(EncodingKey::Value), |items| {
        let chest = |stack: &ItemStack| {
            let mut chest = ItemStack::new("minecraft:chest", 1);
            chest.data_mut().container.push((0, stack.clone()));
            chest
        };
        let count = |chest: &ItemStack| {
            let loaded = item_from_nbt(&item_to_nbt(chest, items)).unwrap();
            let nested = &loaded.data().unwrap().container[0].1;
            let value = nested.data().unwrap().value(STEW).unwrap().into_owned();
            Stew.decode(&value).unwrap()
        };
        let first = stew(4);
        assert_eq!(count(&chest(&first)), 4);
        set_count(&first, 3);
        let entries = items.encoder_cache().len();
        assert_eq!(count(&chest(&first)), 4);
        assert_eq!(count(&chest(&stew(3))), 4);
        assert_eq!(
            items.encoder_cache().len(),
            entries,
            "the chest's own entry"
        );
        assert_eq!(count(&chest(&stew(2))), 2);
    });
}

#[test]
fn a_value_that_is_not_shared_is_cached_by_its_key_too() {
    with_cached_encodings_for_tests(&[(ENGINE, by_serial())], || {
        let items = Items::default();
        assert_eq!(saved(&engine(1, 10), &items), 10);
        assert_eq!(saved(&engine(1, 20), &items), 10);
    });
}

#[test]
fn without_an_opt_in_every_save_writes_the_value_and_nothing_is_kept() {
    with_shared_components(&[ENGINE], || {
        let items = Items::default();
        let stack = engine(1, 10);
        assert_eq!(saved(&stack, &items), 10);
        set_energy(&stack, 20);
        assert_eq!(saved(&stack, &items), 20);
        item_to_nbt(&named(1), &items);
        assert_eq!(items.encoder_cache().len(), 0);
    });
}

/// Java's equal keys encode alike for its own components, so the cache changes no other save.
#[test]
fn other_components_save_as_they_do_without_the_cache() {
    let mut stack = named(1);
    let data = stack.data_mut();
    data.enchantments = vec![("minecraft:unbreaking".into(), 3)];
    data.repair_cost = 2;
    data.set_other("test:plain", Some(Tag::Int(4)));
    let mut inner = named(2);
    inner.data_mut().set_other("test:plain", Some(Tag::Int(5)));
    data.container = vec![(0, inner.clone()), (7, named(3))];
    data.charged.push(inner.clone());
    data.bundle_contents.push(inner);
    let plain = item_to_nbt(&stack, &Items::default());
    with_engines(by_serial(), |items| {
        assert_eq!(item_to_nbt(&stack, items), plain);
        assert_eq!(item_to_nbt(&stack, items), plain, "from the cache");
        assert_ne!(items.encoder_cache().len(), 0);
    });
}
