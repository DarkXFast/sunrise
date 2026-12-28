//! A component registered with `cached_encoding`, through the saves and `/data` reads of a world.
use crate::game::native_entity_refs::tests::with_uncached_game;
use crate::game::native_guest_turn_tests::{add_fixture_guest_listening, open_fixture_hub};
use crate::game::server_side::{ServerAt, ServerAtRef, ServerTurn};
use mod_api::{EncodingKey, ItemStack, Tag};
use sunrise_gameplay_common::game::{commands_common::Target, resident_memory::resolve_entity_key};
use sunrise_items::item_data::encoder_cache::with_cached_encodings_for_tests;

const GUEST: u32 = 14;
const ENGINE: &str = "test:engine";

/// An engine whose Java `equals` compares its serial alone.
struct Engine;
impl mod_api::Component for Engine {
    type Value = i32;
    fn id(&self) -> &str {
        ENGINE
    }
    fn decode(&self, value: &Tag) -> Option<i32> {
        match value.get("energy") {
            Some(Tag::Int(energy)) => Some(*energy),
            _ => None,
        }
    }
    fn encode(&self, energy: i32) -> Tag {
        Tag::compound([("serial", Tag::Int(1)), ("energy", Tag::Int(energy))])
    }
}

fn energy(stack: &Tag) -> i32 {
    match stack
        .get("components")
        .and_then(|all| all.get(ENGINE)?.get("energy"))
    {
        Some(Tag::Int(energy)) => *energy,
        other => panic!("no energy: {other:?}"),
    }
}

/// The energy that `/data get` reads of the item entity, that its chunk's save writes, and that
/// `/data get` reads of the guest's inventory.
fn read(game: &mut crate::game::ServerGame<'_>, lp: &mut ServerTurn, item: u32) -> (i32, i32, i32) {
    let entity = game.command_target_nbt(lp, Target::Item(item)).unwrap();
    let saved = game.entity_chunks(lp, &std::iter::once((0, 0)).collect(), false);
    let saved = saved[0]
        .1
        .iter()
        .find(|tag| tag.get("Item").is_some())
        .unwrap();
    let guest = game.command_target_nbt(lp, Target::Guest(GUEST)).unwrap();
    let Some(Tag::List(inventory)) = guest.get("Inventory") else {
        panic!("no inventory: {guest:?}");
    };
    (
        energy(entity.get("Item").unwrap()),
        energy(saved.get("Item").unwrap()),
        energy(&inventory[0]),
    )
}

fn with_an_engine(
    cached: &[(&str, EncodingKey)],
    test: impl FnOnce(
        &mut crate::game::ServerGame<'_>,
        &mut ServerTurn,
        u32,
        &dyn Fn(&mut ServerAt<'_, '_>, i32),
    ),
) {
    mod_api::testing::with_shared_components(&[ENGINE], || {
        with_cached_encodings_for_tests(cached, || {
            let _publication = sunrise_sim::datapack_net::isolate_server_publication();
            // Uncached: fixtures that share resources share their encoder cache.
            with_uncached_game(|game| {
                game.with_turn(open_fixture_hub);
                let _packets = add_fixture_guest_listening(game, GUEST);
                game.with_turn(|game, lp| {
                    open_world(game, lp);
                    let chunk = sunrise_level::chunk::Chunk::empty(0, 0);
                    let chunk = std::sync::Arc::new(chunk);
                    lp.common.lv.world.chunks.insert((0, 0), chunk);
                    let nbt = r#"{Item:{id:"minecraft:stone",count:1,components:{"test:engine":{serial:1,energy:10}}}}"#;
                    let Some(Target::Item(item)) = game
                        .summon_with_nbt(lp, "minecraft:item", [8.5, 65.0, 8.5], nbt)
                        .unwrap()
                    else {
                        panic!("the summon answers the item");
                    };
                    let key = resolve_entity_key(&lp.common.lv.store, item).unwrap();
                    let stack = &lp.common.lv.bodies.items.get(key).unwrap().stack;
                    let engine = stack.data().unwrap().shared().get(ENGINE).unwrap().clone();

                    let player = mod_api::Players::server_players(&ServerAtRef { g: game, lp })
                        .into_iter()
                        .find(|player| player.uuid() == u128::from(GUEST))
                        .unwrap();
                    let stone = mod_api::__private::item_key("minecraft:stone").unwrap();
                    let mut other = ItemStack::new(stone, 1).unwrap();
                    other.set(&Engine, 99).unwrap();
                    player
                        .set_inventory_slot(&mut ServerAt { g: game, lp }, 9, Some(other))
                        .unwrap();
                    test(game, lp, item, &|host, energy| {
                        engine.mutate(host, &Engine, |now| *now = energy).unwrap();
                    });
                });
            });
        });
    });
}

fn open_world(game: &mut crate::game::ServerGame<'_>, lp: &mut ServerTurn) {
    let staged = stage(game, lp, false);
    game.open_world_tables(lp, staged).unwrap();
}

fn stage(
    game: &mut crate::game::ServerGame<'_>,
    lp: &mut ServerTurn,
    reload: bool,
) -> crate::game::server_side::condition_reload_state::StagedWorldTables {
    let root = game.options.resources.clone();
    let world = std::env::temp_dir().join("sunrise-encoder-cache-world");
    let packs = crate::game::server_side::functions::pack_stack(
        &world,
        &root,
        &sunrise_assets::resource_source::ResourceSource::directory(root.clone()),
        &Default::default(),
        false,
        &[],
        &[],
    );
    game.stage_world_tables(lp, &packs, reload, &root).unwrap()
}

/// The first save writes the value as it is. After it every save and `/data` read of an equal key
/// writes that form, another stack's included, through a reload until another world opens.
#[test]
#[ignore = "daily"]
fn saves_and_data_reads_reuse_the_first_encoding_until_another_world_opens() {
    let by_serial = EncodingKey::fields(["serial"]);
    with_an_engine(&[(ENGINE, by_serial)], |game, lp, item, set_energy| {
        set_energy(&mut ServerAt { g: game, lp }, 20);
        assert_eq!(read(game, lp, item), (20, 20, 20));
        set_energy(&mut ServerAt { g: game, lp }, 30);
        assert_eq!(read(game, lp, item), (20, 20, 20));
        game.server.world_tables.0 = stage(game, lp, true).tables;
        game.load_server_loot();
        assert_eq!(read(game, lp, item), (20, 20, 20), "reloaded");
        open_world(game, lp);
        assert_eq!(read(game, lp, item), (30, 30, 30));
    });
}

#[test]
#[ignore = "daily"]
fn saves_and_data_reads_of_a_component_that_did_not_opt_in_write_its_value() {
    with_an_engine(&[], |game, lp, item, set_energy| {
        assert_eq!(read(game, lp, item), (10, 10, 99));
        set_energy(&mut ServerAt { g: game, lp }, 20);
        assert_eq!(read(game, lp, item), (20, 20, 99));
        assert_eq!(game.common.res.items().encoder_cache().len(), 0);
    });
}

const STEW: &str = "test:stew";

/// A held stack, whose Java `equals` compares it all and whose `hashCode` leaves the count out. One of 0 is empty and saves as `{}`.
struct Stew;
impl mod_api::Component for Stew {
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

/// Drop a stone that holds a stew of `count` and answer the stew's shared value.
fn drop_stew(
    game: &mut crate::game::ServerGame<'_>,
    lp: &mut ServerTurn,
    count: i32,
) -> mod_api::SharedComponent {
    let nbt = format!(
        r#"{{Item:{{id:"minecraft:stone",count:1,components:{{"{STEW}":{{id:"test:mushrooms",components:{{hot:1}},count:{count}}}}}}}}}"#
    );
    let Some(Target::Item(item)) = game
        .summon_with_nbt(lp, "minecraft:item", [8.5, 65.0, 8.5], &nbt)
        .unwrap()
    else {
        panic!("the summon answers the item");
    };
    let key = resolve_entity_key(&lp.common.lv.store, item).unwrap();
    let stack = &lp.common.lv.bodies.items.get(key).unwrap().stack;
    stack.data().unwrap().shared().get(STEW).unwrap().clone()
}

/// The stew counts of the dropped stones, in the order they dropped, as loading their saved chunk reads them.
fn reloaded_counts(game: &mut crate::game::ServerGame<'_>, lp: &mut ServerTurn) -> Vec<i32> {
    let saved = game.entity_chunks(lp, &std::iter::once((0, 0)).collect(), false);
    saved[0]
        .1
        .iter()
        .filter_map(|entity| sunrise_items::item_nbt::item_from_nbt(entity.get("Item")?))
        .map(|stack| {
            let value = stack.data().unwrap().value(STEW).unwrap().into_owned();
            mod_api::Component::decode(&Stew, &value).unwrap()
        })
        .collect()
}

fn set_count(
    game: &mut crate::game::ServerGame<'_>,
    lp: &mut ServerTurn,
    stew: &mod_api::SharedComponent,
    to: i32,
) {
    stew.mutate(&mut ServerAt { g: game, lp }, &Stew, |count| *count = to)
        .unwrap();
}

/// Run `test` in a new world where stews are shared and saved through the encoder cache by `key`.
fn with_stews(
    key: EncodingKey,
    test: impl FnOnce(&mut crate::game::ServerGame<'_>, &mut ServerTurn),
) {
    mod_api::testing::with_shared_components(&[STEW], || {
        with_cached_encodings_for_tests(&[(STEW, key)], || {
            let _publication = sunrise_sim::datapack_net::isolate_server_publication();
            with_uncached_game(|game| {
                game.with_turn(|game, lp| {
                    open_world(game, lp);
                    let chunk = sunrise_level::chunk::Chunk::empty(0, 0);
                    let chunk = std::sync::Arc::new(chunk);
                    lp.common.lv.world.chunks.insert((0, 0), chunk);
                    test(game, lp);
                });
            });
        });
    });
}

/// A stew saved with 4 whose count then falls to 3 in place still saves as 4, and so does another stew of 3 that was never saved before; one of 2 saves as itself, whether it was there all along or came after.
#[test]
#[ignore = "daily"]
fn a_save_finds_an_entry_by_its_first_hash_and_compares_the_value_as_it_is_now() {
    let counts_after = |key: EncodingKey| {
        let mut out = Vec::new();
        with_stews(key, |game, lp| {
            let stew = drop_stew(game, lp, 4);
            drop_stew(game, lp, 2);
            assert_eq!(reloaded_counts(game, lp), [4, 2]);
            set_count(game, lp, &stew, 3);
            drop_stew(game, lp, 3);
            drop_stew(game, lp, 2);
            out = reloaded_counts(game, lp);
            assert_eq!(reloaded_counts(game, lp), out);
        });
        out
    };
    let without_count = EncodingKey::whole_value().hashed_by(["id", "components"]);
    assert_eq!(counts_after(without_count), [4, 2, 4, 2]);
    assert_eq!(counts_after(EncodingKey::whole_value()), [3, 2, 3, 2]);
}

/// A stew saved with 1 and then emptied in place still saves as 1 where its hash was made at its creation; one emptied before any save, or with a live hash, saves empty.
#[test]
#[ignore = "daily"]
fn a_save_finds_an_emptied_value_by_the_hash_of_its_creation() {
    let emptied = |key: EncodingKey, saved_first: bool| {
        let mut out = Vec::new();
        with_stews(key, |game, lp| {
            let stew = drop_stew(game, lp, 1);
            if saved_first {
                assert_eq!(reloaded_counts(game, lp), [1]);
            }
            set_count(game, lp, &stew, 0);
            out = reloaded_counts(game, lp);
        });
        out
    };
    let live = || EncodingKey::whole_value().hashed_by(["id", "components"]);
    assert_eq!(emptied(live().hashed_at_creation(), true), [1]);
    assert_eq!(emptied(live().hashed_at_creation(), false), [0]);
    assert_eq!(emptied(live(), true), [0]);
}
