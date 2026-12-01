//! #7158: `LevelRef::brush_block`, one brush stroke on a block from mod code
//! (`BrushableBlockEntity.brush`).
use crate::game::native_entity_refs::tests::with_game;
use mod_api::{LevelRef, PlayerRef, WorldEpoch};
use std::sync::Arc;
use sunrise_core::geometry::Direction;
use sunrise_level::chunk::Chunk;
use sunrise_level::chunk::block_entity::Brushable;
use sunrise_level::containers::BlockEntity;

/// Put a suspicious sand at `pos` carrying `item`, with its chunk loaded.
fn suspicious_sand(game: &mut crate::game::ServerGame<'_>, pos: [i32; 3], item: &str, count: u32) {
    game.world
        .chunks
        .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
    let state = game
        .pack
        .assets
        .registry
        .default_state("minecraft:suspicious_sand")
        .unwrap();
    game.world.set(pos[0], pos[1], pos[2], state).unwrap();
    game.world.block_entities.insert(
        (pos[0], pos[1], pos[2]),
        BlockEntity::Brushable(Box::new(Brushable {
            item: Some(sunrise_items::items::ItemStack::new(item, count)),
            ..Default::default()
        })),
    );
}

/// The `dusted` property of the block at `pos`, or None without one.
fn dusted(game: &crate::game::ServerGame<'_>, pos: [i32; 3]) -> Option<i32> {
    let state = game.world.block(pos[0], pos[1], pos[2]);
    game.pack
        .assets
        .registry
        .state(state)
        .and_then(|s| s.properties.get("dusted"))
        .and_then(|v| v.parse().ok())
}

/// The registry name of the block at `pos`.
fn block_name(game: &crate::game::ServerGame<'_>, pos: [i32; 3]) -> String {
    let state = game.world.block(pos[0], pos[1], pos[2]);
    game.pack
        .assets
        .registry
        .state(state)
        .unwrap()
        .name
        .to_string()
}

/// Ten strokes a cooldown apart advance `dusted` through 1, 2 and 3, and only the tenth answers
/// true: it drops the brushed item, plays its completion and turns the block into sand.
#[test]
#[ignore = "daily"]
fn a_brush_stroke_advances_dusted_and_only_the_tenth_completes() {
    with_game(|game| {
        let pos = [0, 64, 0];
        suspicious_sand(game, pos, "minecraft:gold_nugget", 3);
        let level = game.level(game.dim.id()).unwrap();
        let mut time = game.world.game_time;
        for stroke in 1..=10 {
            time += 10;
            game.world.game_time = time;
            let completed = game.level_brush_block(level, pos, Direction::Up, None, None);
            assert_eq!(completed, stroke == 10, "stroke {stroke} answered");
            let expected = match stroke {
                10 => None,
                6..=9 => Some(3),
                3..=5 => Some(2),
                _ => Some(1),
            };
            assert_eq!(dusted(game, pos), expected, "stroke {stroke} dusted");
        }
        assert_eq!(block_name(game, pos), "minecraft:sand");
        assert!(
            game.entities
                .dropped
                .iter()
                .any(|item| &*item.stack.item == "minecraft:gold_nugget"),
            "the brushed item drops when the block completes"
        );
        assert!(
            !game.server.brushing.contains_key(&[0, 64, 0]),
            "a completed block keeps no stroke counter"
        );
    });
}

/// A stroke inside the ten-tick cooldown answers false and does not count.
#[test]
#[ignore = "daily"]
fn a_brush_stroke_inside_the_cooldown_does_not_count() {
    with_game(|game| {
        let pos = [0, 64, 0];
        suspicious_sand(game, pos, "minecraft:gold_nugget", 1);
        let level = game.level(game.dim.id()).unwrap();
        game.world.game_time += 10;
        assert!(!game.level_brush_block(level, pos, Direction::Up, None, None));
        assert_eq!(dusted(game, pos), Some(1));
        // Same tick, so the second stroke is refused by `coolDownEndsAtTick`.
        assert!(!game.level_brush_block(level, pos, Direction::Up, None, None));
        assert_eq!(
            dusted(game, pos),
            Some(1),
            "the cooldown stroke changed nothing"
        );
        assert_eq!(
            game.server
                .brushing
                .get(&[0, 64, 0])
                .map(|brush| brush.count),
            Some(1),
            "the cooldown stroke did not count"
        );
    });
}

/// A block without a brushable block entity is left alone: no stroke is counted and the block
/// does not change.
#[test]
#[ignore = "daily"]
fn brushing_a_non_brushable_block_refuses_without_changing_it() {
    with_game(|game| {
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        let stone = game
            .pack
            .assets
            .registry
            .default_state("minecraft:stone")
            .unwrap();
        game.world.set(5, 64, 5, stone).unwrap();
        game.world.modified.clear();
        let level = game.level(game.dim.id()).unwrap();
        let mut time = game.world.game_time;
        for _ in 0..12 {
            time += 10;
            game.world.game_time = time;
            assert!(!game.level_brush_block(level, [5, 64, 5], Direction::Up, None, None));
        }
        assert_eq!(game.world.block(5, 64, 5), stone);
        assert!(!game.server.brushing.contains_key(&[5, 64, 5]));
        assert!(game.world.modified.is_empty());
    });
}

/// A stale level handle, an unloaded or out-of-height position and a player the level cannot
/// resolve all refuse without counting a stroke.
#[test]
#[ignore = "daily"]
fn brushing_refuses_a_stale_level_an_unloaded_position_and_an_unknown_player() {
    with_game(|game| {
        let pos = [0, 64, 0];
        suspicious_sand(game, pos, "minecraft:gold_nugget", 1);
        let level = game.level(game.dim.id()).unwrap();
        let stale = LevelRef::new(WorldEpoch::new(level.epoch().get() + 1), level.dimension());
        assert!(!game.level_brush_block(stale, pos, Direction::Up, None, None));
        assert!(!game.level_brush_block(level, [100_000, 64, 0], Direction::Up, None, None));
        assert!(!game.level_brush_block(level, [0, 10_000, 0], Direction::Up, None, None));
        let stranger: PlayerRef = mod_api::__private::game::player_ref(
            mod_api::EntityRef::new(WorldEpoch::new(level.epoch().get() + 1), 7),
            0xdead_beef,
        );
        assert!(!game.level_brush_block(level, pos, Direction::Up, Some(stranger), None));
        assert_eq!(dusted(game, pos), Some(0));
        assert_eq!(block_name(game, pos), "minecraft:suspicious_sand");
        assert!(!game.server.brushing.contains_key(&[0, 64, 0]));
    });
}

/// A stroke inside an open transaction is refused, because the stroke counters and the block
/// entity's dust are not journalled; nothing changes and nothing rolls back.
#[test]
#[ignore = "daily"]
fn a_brush_stroke_inside_an_open_transaction_is_refused() {
    use mod_api::{HostTransaction, TransactionError};
    with_game(|game| {
        let pos = [0, 64, 0];
        suspicious_sand(game, pos, "minecraft:gold_nugget", 1);
        let level = game.level(game.dim.id()).unwrap();
        game.world.game_time += 10;
        let host: &mut dyn mod_api::ServerHost = game;
        let answered: Result<bool, TransactionError<()>> = host.transaction(|host, _| {
            Ok::<bool, ()>(level.brush_block(host, pos, Direction::Up, None, None))
        });
        assert!(!answered.unwrap(), "the transaction refused the stroke");
        assert_eq!(dusted(game, pos), Some(0));
        assert_eq!(block_name(game, pos), "minecraft:suspicious_sand");
        assert!(!game.server.brushing.contains_key(&[0, 64, 0]));
    });
}

/// Through the `ServerHost` handle, brushing accepts a living player in the same level and a
/// detached `tool` stack (`#[read_stack]`), and also completes with `player: None` when no
/// player body is loaded (dedicated server).
#[test]
#[ignore = "daily"]
fn brushing_through_handle_accepts_a_player_and_detached_tool() {
    use sunrise_core::geometry::Vec3;
    use sunrise_sim::motion::PlayerMotion;
    with_game(|game| {
        let pos = [0, 64, 0];
        suspicious_sand(game, pos, "minecraft:gold_nugget", 1);
        game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO));
        crate::game::native_entity_refs::tests::bind_local_player(game, 20, 123);
        let level = game.level(game.dim.id()).unwrap();
        let player = game.native_acting_player().unwrap();
        let brush_key = mod_api::__private::item_key("minecraft:brush").unwrap();
        // Count 2 exceeds brush's resident stack limit of 1, proving detached `#[read_stack]`.
        let detached = mod_api::ItemStack::new(brush_key, 2).unwrap();
        let mut time = game.world.game_time;
        for stroke in 1..=10 {
            time += 10;
            game.world.game_time = time;
            let host: &mut dyn mod_api::ServerHost = game;
            let done = level.brush_block(host, pos, Direction::Up, Some(player), Some(&detached));
            assert_eq!(done, stroke == 10, "player stroke {stroke}");
        }
        assert_eq!(block_name(game, pos), "minecraft:sand");

        // Playerless brush with no loaded player body also completes cleanly.
        let pos2 = [2, 64, 0];
        suspicious_sand(game, pos2, "minecraft:gold_nugget", 1);
        game.player = None;
        for stroke in 1..=10 {
            time += 10;
            game.world.game_time = time;
            let host: &mut dyn mod_api::ServerHost = game;
            let done = level.brush_block(host, pos2, Direction::Up, None, Some(&detached));
            assert_eq!(done, stroke == 10, "playerless stroke {stroke}");
        }
        assert_eq!(block_name(game, pos2), "minecraft:sand");
    });
}

use sunrise_gameplay_common::game::native_entity_refs_common::NativeEntityRefsCommonGameExt1 as _;
