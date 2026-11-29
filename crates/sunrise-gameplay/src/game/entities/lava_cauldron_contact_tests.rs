//! A filled lava cauldron's `LavaCauldronBlock.entityInside` (`LAVA_IGNITE`,
//! then `Entity.lavaHurt`) reaching the entities that check lava on their own:
//! experience orbs, falling blocks, boats and minecarts, through their real ticks.
use super::{
    ServerGame,
    native_entity_refs::tests::{prepare_entity_ticking_neighborhood, run_fresh_cases, with_game},
};
use sunrise_core::position::ChunkPos;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;

const CASE: &str = "SUNRISE_LAVA_CAULDRON_CONTACT_CASE";
/// The cauldron's cell: inside the forceloaded chunk, away from the origin.
const CAULDRON: [i32; 3] = [12, 64, 12];

/// A server level with a filled lava cauldron at [`CAULDRON`] and its chunk
/// entity-ticking. The fixture has no player for an orb to follow.
fn with_cauldron(test: impl FnOnce(&mut ServerGame<'_>)) {
    with_game(|game| {
        game.options.dedicated = Some(Vec::new());
        prepare_entity_ticking_neighborhood(game, ChunkPos::new(0, 0));
        game.build_registries();
        assert!(game.as_console(|g| g.run_command("forceload add 0 0")));
        game.sync_tick_chunks();
        assert!(game.entity_ticking_area()(CAULDRON[0], CAULDRON[2]));
        assert!(game.player.is_none());
        let [x, y, z] = CAULDRON;
        let command = format!("setblock {x} {y} {z} minecraft:lava_cauldron");
        assert!(game.as_console(|g| g.run_command(&command)));
        game.server.next_entity = 100;
        test(game);
    });
}

/// Summon `kind` at `y` in the middle of the cauldron's cell.
fn summon(game: &mut ServerGame<'_>, kind: &str, y: f64, nbt: &str) {
    let [x, _, z] = CAULDRON.map(f64::from);
    game.summon_with_nbt(kind, [x + 0.5, y, z + 0.5], nbt)
        .unwrap()
        .unwrap_or_else(|| panic!("summon {kind}"));
}

/// Run `tick` with the server's sounds captured; the burn sounds it played.
fn burns(game: &mut ServerGame<'_>, tick: impl FnOnce(&mut ServerGame<'_>)) -> usize {
    game.start_audio_capture();
    tick(game);
    let sounds = std::mem::take(&mut game.server.pending_sounds);
    game.stop_audio_capture();
    sounds
        .iter()
        .filter(|sound| sound.event == "minecraft:entity.generic.burn")
        .count()
}

/// The level tick's ordered passes, where orbs and falling blocks tick: the
/// early one, then the late one for those not yet announced to players.
fn ordered_tick(game: &mut ServerGame<'_>) {
    use sunrise_sim::join_seq::JoinSeq;
    game.begin_ordered_ticks();
    game.run_ordered_ticks(JoinSeq::MAX, false).unwrap();
    game.run_ordered_ticks(JoinSeq::MAX, true).unwrap();
}

#[test]
#[ignore = "daily"]
fn a_lava_cauldron_burns_orbs_falling_blocks_boats_and_minecarts() {
    if run_fresh_cases(
        "game::lava_cauldron_contact_tests::a_lava_cauldron_burns_orbs_falling_blocks_boats_and_minecarts",
        CASE,
        &["orb", "falling_block", "boat", "minecart"],
    ) {
        return;
    }
    with_cauldron(|game| match std::env::var(CASE).as_deref() {
        // An orb resting on the cauldron's floor (4 pixels up) is in its lava:
        // lit for 300 ticks and hurt for 4 of its 5 health, with the burn
        // sound. A cauldron is no lava fluid, so the next tick's
        // `Entity.baseTick` burn (300 % 20 == 0, not `isInLava`) takes the
        // last point and discards it.
        Ok("orb") => {
            summon(game, "minecraft:experience_orb", 64.25, "{Value:1}");
            assert_eq!(burns(game, ordered_tick), 1);
            let orb = &game.entities.orbs[0];
            assert_eq!((orb.health, orb.fire_ticks), (1, 300));
            assert_eq!(burns(game, ordered_tick), 0);
            assert!(game.entities.orbs.is_empty(), "the burn discards the orb");
        }
        // A falling block hanging in the cauldron's cell (`NoGravity`, so it
        // does not land and break there) is lit for 300 ticks;
        // `FallingBlockEntity.hurtServer` takes no damage and plays nothing
        // but marks it hurt (its motion is sent again), and it has no
        // `baseTick` to burn the fire down.
        Ok("falling_block") => {
            let nbt = r#"{BlockState:{Name:"minecraft:sand"},Time:1,NoGravity:1b}"#;
            summon(game, "minecraft:falling_block", 64.5, nbt);
            assert!(!game.entities.falling[0].sync_velocity);
            assert_eq!(burns(game, ordered_tick), 0);
            assert_eq!(game.entities.falling.len(), 1);
            let block = &game.entities.falling[0];
            assert_eq!((block.fire_ticks, block.sync_velocity), (300, true));
        }
        // `AbstractBoat.tick`'s two `applyEffectsFromBlocks` each hurt it for
        // 40: the second breaks it, both with the burn sound.
        Ok("boat") => {
            summon(game, "minecraft:oak_boat", 64.25, "{}");
            assert_eq!(burns(game, |game| game.tick_boats()), 2);
            assert!(game.entities.boats.is_empty(), "the lava breaks the boat");
        }
        // A cart's behaviour runs `applyEffectsFromBlocks` twice a tick (after
        // `move`, then in `OldMinecartBehavior.tick`): the second hurt breaks it.
        Ok("minecart") => {
            summon(game, "minecraft:minecart", 64.25, "{}");
            assert_eq!(burns(game, |game| game.tick_carts()), 2);
            assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
        }
        case => panic!("unknown case {case:?}"),
    });
}
