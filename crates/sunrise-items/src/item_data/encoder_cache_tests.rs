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
