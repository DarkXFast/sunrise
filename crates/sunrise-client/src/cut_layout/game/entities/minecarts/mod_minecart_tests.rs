//! A content mod's own hopper minecart: each engine path that knows a cart by its type. The
//! expected answers are `MinecartHopper`'s, with the getters a Java subclass overrides.
use std::{collections::HashSet, ops::ControlFlow};
use sunrise_core::{
    geometry::{Direction, Vec3},
    nbt::Tag,
};
use sunrise_gameplay::game::server_side::{ServerTurn, minecarts_server::CartHit};
use sunrise_gameplay::game::{ServerGame, persist::EntitySnapshot};
use sunrise_gameplay_common::game::{
    Hit, commands_common::Target, minecarts::display_offset,
    pick_entity_common::PickEntityCommonGameExt1 as _,
};
use sunrise_items::items::ItemStack;
use sunrise_sim::store::key::EntityKey;

/// Three carts: `sorter` overrides everything a subclass can, `relay` only its drop, and
/// `loose` leaves its item to the mod's code.
const FILES: [(&str, &str); 6] = [
    ("item/sorter_cart.json", r#"{"template":"minecraft:stick"}"#),
    ("item/relay_cart.json", r#"{"template":"minecraft:stick"}"#),
    ("item/loose_cart.json", r#"{"template":"minecraft:stick"}"#),
    (
        "entity_type/sorter.json",
        r#"{"template":"minecraft:hopper_minecart","item":"ruby:sorter_cart",
            "pick_item":"ruby:sorter_cart","placement":"bare","dispensable":true,
            "display_block":"minecraft:gold_block","display_block_fixed":true,
            "display_offset":9,"title":"container.ruby.sorter"}"#,
    ),
    (
        "entity_type/relay.json",
        r#"{"template":"minecraft:hopper_minecart","item":"ruby:relay_cart"}"#,
    ),
    (
        "entity_type/loose.json",
        r#"{"template":"minecraft:hopper_minecart","item":"ruby:loose_cart","placement":"none"}"#,
    ),
];

fn with_carts(test: &str, body: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn)) {
    in_own_process(test, || {
        crate::game::creatures::mod_arrow_tests::with_ruby_game(&FILES, |game| {
            game.with_turn(body);
        });
    });
}

fn in_own_process(test: &str, body: impl FnOnce()) {
    sunrise_gameplay_common::game::in_own_process(
        &format!("cut_layout::game::minecarts::mod_minecart_tests::{test}"),
        body,
    );
}

/// Every cart in the level, by wire id, oldest first.
fn carts(lp: &ServerTurn) -> Vec<(u32, EntityKey)> {
    let mut found: Vec<_> = lp
        .common
        .lv
        .bodies
        .carts
        .iter()
        .map(|(key, _)| (lp.common.lv.store.base(key).unwrap().id.get(), key))
        .collect();
    found.sort_unstable_by_key(|&(id, _)| id);
    found
}

/// The one cart in the level: its wire id, key and entity type.
fn only_cart(lp: &ServerTurn) -> (u32, EntityKey, &'static str) {
    let [(id, key)] = carts(lp)[..] else {
        panic!("expected one cart");
    };
    let cart = lp.common.lv.bodies.carts.get(key).unwrap();
    let kind = lp.common.lv.store.base(key).unwrap().kind;
    assert_eq!(
        Some(kind),
        mod_api::__private::resolved_entity_type_key(cart.id()),
        "the store and the body name one type"
    );
    (id, key, cart.id())
}

/// Takes every cart and item entity out of the level, with what a killed cart spills.
fn clear(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    game.run_command(lp, "kill @e[type=!player]");
    assert!(carts(lp).is_empty());
    game.run_command(lp, "kill @e[type=item]");
    assert!(ground(lp).is_empty());
}

fn custom_name(game: &mut ServerGame<'_>, lp: &mut ServerTurn, id: u32) -> Option<Tag> {
    let tag = game.entity_nbt_in_level(lp, Target::Cart(id)).unwrap();
    tag.get("CustomName").cloned()
}

fn named(item: &str) -> ItemStack {
    let mut stack = ItemStack::new(item, 2);
    stack.data_mut().custom_name = Some(Tag::String("Bob".into()));
    stack
}

/// What lies on the ground: each item entity's stack.
fn ground(lp: &ServerTurn) -> Vec<ItemStack> {
    let items = lp.common.lv.bodies.items.iter();
    items.map(|(_, item)| item.stack.clone()).collect()
}

#[test]
#[ignore = "daily"]
fn an_item_places_its_cart_as_the_type_says() {
    with_carts("an_item_places_its_cart_as_the_type_says", |game, lp| {
        assert!(game.run_command(lp, "setblock 5 200 5 rail"));
        lp.common.pl.creative = false;
        let mut use_on_rail = |item: &str| {
            let hit = Hit {
                pos: [5, 200, 5],
                inside: false,
                face: [0, 1, 0],
                point: [5.5, 200.1, 5.5],
            };
            game.server.forced_hit = Some(hit);
            *game.held_mut(&mut lp.common) = Some(named(item));
            game.use_hand(lp, Some(&hit)).unwrap();
            let left = game
                .held_mut(&mut lp.common)
                .take()
                .map_or(0, |held| held.count);
            let placed = (!carts(lp).is_empty()).then(|| {
                let (id, key, kind) = only_cart(lp);
                let at = lp.common.lv.store.base(key).unwrap().position();
                assert_eq!(at, Vec3::new(5.5, 200.0625, 5.5), "{item}");
                (kind, custom_name(game, lp, id).is_some())
            });
            clear(game, lp);
            (placed, left)
        };
        // Vanilla's own item, unchanged: `createDefaultStackConfig` names the cart.
        let vanilla = Some(("minecraft:hopper_minecart", true));
        assert_eq!(use_on_rail("minecraft:hopper_minecart"), (vanilla, 1));
        assert_eq!(
            use_on_rail("ruby:relay_cart"),
            (Some(("ruby:relay", true)), 1)
        );
        assert_eq!(
            use_on_rail("ruby:sorter_cart"),
            (Some(("ruby:sorter", false)), 1)
        );
        assert_eq!(use_on_rail("ruby:loose_cart"), (None, 2));
    });
}

#[test]
#[ignore = "daily"]
fn a_dispenser_places_only_a_dispensable_cart() {
    with_carts("a_dispenser_places_only_a_dispensable_cart", |game, lp| {
        assert!(game.run_command(lp, "setblock 6 200 5 rail"));
        let mut dispense = |item: &str| {
            let left = game
                .dispense_item(lp, (5, 200, 5), Direction::East, ItemStack::new(item, 1))
                .unwrap();
            assert!(matches!(left, ControlFlow::Continue(None)), "{item}");
            let cart = (!carts(lp).is_empty()).then(|| only_cart(lp).2);
            let thrown: Vec<_> = ground(lp).iter().map(|s| s.item.to_string()).collect();
            clear(game, lp);
            (cart, thrown)
        };
        // `DispenseItemBehavior.bootStrap` gives vanilla's own items the cart behavior...
        assert_eq!(
            dispense("minecraft:hopper_minecart"),
            (Some("minecraft:hopper_minecart"), vec![])
        );
        assert_eq!(dispense("ruby:sorter_cart"), (Some("ruby:sorter"), vec![]));
        // ...and a mod's `MinecartItem` none.
        assert_eq!(
            dispense("ruby:relay_cart"),
            (None, vec!["ruby:relay_cart".to_owned()])
        );
    });
}

#[test]
#[ignore = "daily"]
fn a_broken_or_picked_cart_answers_its_own_items() {
    with_carts(
        "a_broken_or_picked_cart_answers_its_own_items",
        |game, lp| {
            let mut answers = |kind: &str, drops: bool| {
                game.run_command(lp, &format!("gamerule entity_drops {drops}"));
                assert!(game.run_command(
                    lp,
                    &format!("summon {kind} 5.5 200 5.5 {{CustomName:\"Bob\"}}")
                ));
                let (id, key, _) = only_cart(lp);
                let picked = game.pick_result_of(lp, id as i32).unwrap().item.to_string();
                assert!(game.hurt_cart_result(lp, key, 100.0, false, false, CartHit::default()));
                assert!(carts(lp).is_empty());
                let dropped: Vec<_> = ground(lp)
                    .iter()
                    .map(|s| {
                        (
                            s.item.to_string(),
                            s.extra.as_ref().is_some_and(|d| d.custom_name.is_some()),
                        )
                    })
                    .collect();
                clear(game, lp);
                (picked, dropped)
            };
            let vanilla = "minecraft:hopper_minecart".to_owned();
            let sorter = "ruby:sorter_cart".to_owned();
            assert_eq!(
                answers("minecraft:hopper_minecart", true),
                (vanilla.clone(), vec![(vanilla.clone(), true)])
            );
            assert_eq!(
                answers("ruby:sorter", true),
                (sorter.clone(), vec![(sorter.clone(), true)])
            );
            assert_eq!(answers("ruby:sorter", false), (sorter, vec![]));
            // `getPickResult` stays `MinecartHopper`'s when only `getDropItem` is overridden.
            assert_eq!(
                answers("ruby:relay", true),
                (vanilla, vec![("ruby:relay_cart".to_owned(), true)])
            );
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_mod_cart_keeps_its_type_and_display_through_commands_and_a_save() {
    with_carts(
        "a_mod_cart_keeps_its_type_and_display_through_commands_and_a_save",
        |game, lp| {
            assert!(game.run_command(
                lp,
                "summon ruby:sorter 5.5 200 5.5 \
                 {NoGravity:1b,DisplayState:{id:\"minecraft:tnt\"},\
                 Items:[{Slot:3b,id:\"minecraft:stone\",count:7}]}"
            ));
            assert!(game.run_command(lp, "execute if entity @e[type=ruby:sorter]"));
            assert!(!game.run_command(lp, "execute if entity @e[type=minecraft:hopper_minecart]"));
            let check = |game: &mut ServerGame<'_>, lp: &mut ServerTurn| {
                let (id, key, kind) = only_cart(lp);
                assert_eq!(kind, "ruby:sorter");
                let cart = lp.common.lv.bodies.carts.get(key).unwrap();
                assert_eq!(cart.items.len(), 5);
                assert_eq!(cart.items[3], Some(ItemStack::new("minecraft:stone", 7)));
                assert_eq!(display_offset(cart), 9.0);
                let tag = game.entity_nbt_in_level(lp, Target::Cart(id)).unwrap();
                assert_eq!(tag.get("id"), Some(&Tag::String("ruby:sorter".into())));
                // Kept although the type never shows it, and the default offset is not written.
                assert!(tag.get("DisplayState").is_some());
                assert!(tag.get("DisplayOffset").is_none());
            };
            check(game, lp);
            assert!(game.run_command(
                lp,
                "data merge entity @e[type=ruby:sorter,limit=1] {CustomDisplayTile:1b}"
            ));
            game.tick_entities_walk(lp, true).unwrap();
            check(game, lp);
            let keys = HashSet::from([(0, 0)]);
            let (chunks, _) = game.snapshot_entity_chunks(lp, &keys, EntitySnapshot::Save);
            let saved: Vec<Tag> = chunks
                .iter()
                .flat_map(|(_, tags)| tags.iter())
                .filter(|tag| tag.get("id") == Some(&Tag::String("ruby:sorter".into())))
                .cloned()
                .collect();
            assert_eq!(saved.len(), 1);
            clear(game, lp);
            lp.common.lv.world.queue_entity_nbt((0, 0), saved);
            game.spawn_loaded_entities(lp);
            check(game, lp);
        },
    );
}
