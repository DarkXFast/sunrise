//! `PlayerRef::anger_nearby_piglins`: which piglins `PiglinAi.angerNearbyPiglins` turns on the
//! player, with and without `only_if_seen`.
use mod_api::PlayerRef;
use sunrise_command::args::GameMode;
use sunrise_core::geometry::Vec3;
use sunrise_core::position::ChunkPos;
use sunrise_gameplay::game::ServerGame;
use sunrise_gameplay::game::native_entity_refs::tests::{
    bind_local_player, prepare_entity_ticking_neighborhood, with_game_at,
};
use sunrise_gameplay::game::server_side::integrated::Serving;
use sunrise_gameplay::game::server_side::{ServerAt, ServerTurn};
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::game::native_server::NativeServerGameExt1 as _;
use sunrise_items::items::ItemStack;
use sunrise_sim::mobs::{Species, Who, piglin};
use sunrise_sim::motion::PlayerMotion;

const UUID: u128 = 123;

/// A survival player in golden boots on a stone floor, in reach of every piglin summoned here.
fn with_player(test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn, PlayerRef)) {
    with_game_at(crate::prepared_test_root::prepared_root(&[]), |game| {
        game.server.serving = Some(Serving::fixture(0));
        game.with_turn(|game, lp| {
            game.build_registries();
            game.set_allow_commands(true);
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            run(game, lp, "difficulty normal");
            run(game, lp, "fill 0 99 0 15 99 15 stone");
            let body = PlayerMotion::new(game.motion, Vec3::new(8.5, 100.0, 8.5));
            game.hold_console_body(lp, Box::new(body));
            bind_local_player(game, lp, 7, UUID);
            game.set_game_mode(lp, GameMode::Survival);
            lp.common.pl.armor[3] = Some(ItemStack::new("minecraft:golden_boots", 1));
            let player = game.player(lp, UUID).unwrap();
            test(game, lp, player);
        });
    });
}

fn run(game: &mut ServerGame<'_>, lp: &mut ServerTurn, command: &str) {
    assert!(game.run_command(lp, command), "{command}");
}

fn summon(game: &mut ServerGame<'_>, lp: &mut ServerTurn, at: &str, tags: &str) {
    run(
        game,
        lp,
        &format!("summon minecraft:piglin {at} {{NoAI:1b,PersistenceRequired:1b{tags}}}"),
    );
}

/// The feet Z of each piglin turned on the player, which are then calmed.
fn angered(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    player: PlayerRef,
    only_if_seen: bool,
) -> Vec<f64> {
    assert!(player.anger_nearby_piglins(&mut ServerAt { g: game, lp }, only_if_seen));
    let mut at = Vec::new();
    for key in lp.common.lv.bodies.mobs.species_keys(Species::Piglin) {
        let z = lp.common.lv.store.base(key).unwrap().position().z;
        let m = lp.common.lv.bodies.mobs.get_mut(key).unwrap();
        if m.ai.target.take() == Some(Who::Player) {
            assert_eq!(piglin::angry_at(m), Some(600));
            assert_eq!(
                m.extra.piglin.guarded_angry_at.take(),
                Some(Some(sunrise_sim::lan::playerdata::uuid_ints(UUID)))
            );
            at.push(z);
        }
        m.extra.anger = 0;
    }
    at.sort_by(f64::total_cmp);
    at
}

/// One piglin in the open at Z 4.5 and one behind a stone wall at Z 12.5.
fn summon_open_and_walled(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    summon(game, lp, "8.5 100 4.5", "");
    summon(game, lp, "8.5 100 12.5", "");
    run(game, lp, "fill 5 100 10 11 103 10 stone");
}

#[test]
#[ignore = "daily"]
fn a_wall_calms_a_piglin_only_when_sight_is_asked() {
    with_player(|game, lp, player| {
        summon_open_and_walled(game, lp);
        assert_eq!(angered(game, lp, player, false), [4.5, 12.5]);
        assert_eq!(angered(game, lp, player, true), [4.5]);
        run(game, lp, "fill 5 100 10 11 103 10 air");
        assert_eq!(angered(game, lp, player, true), [4.5, 12.5], "wall removed");
    });
}

/// `Sensor.isEntityAttackableIgnoringLineOfSight` measures 16 blocks from feet to feet, so the
/// corners of the searched box are out of reach.
#[test]
#[ignore = "daily"]
fn only_an_adult_piglin_that_could_attack_is_angered() {
    with_player(|game, lp, player| {
        summon(game, lp, "8.5 100 -7.0", "");
        summon(game, lp, "-3.5 100 -3.5", "");
        summon(game, lp, "8.5 100 5.5", ",IsBaby:1b");
        assert_eq!(angered(game, lp, player, false), [-7.0]);
        run(game, lp, "difficulty peaceful");
        assert!(angered(game, lp, player, false).is_empty(), "Peaceful");
    });
}

#[test]
#[ignore = "daily"]
fn a_creative_or_spectator_player_angers_no_piglin() {
    with_player(|game, lp, player| {
        summon_open_and_walled(game, lp);
        for mode in [GameMode::Creative, GameMode::Spectator] {
            game.set_game_mode(lp, mode);
            for only_if_seen in [false, true] {
                assert!(angered(game, lp, player, only_if_seen).is_empty());
            }
        }
        game.set_game_mode(lp, GameMode::Survival);
        assert_eq!(angered(game, lp, player, false), [4.5, 12.5]);
        let stale = mod_api::__private::game::player_ref(
            mod_api::WorldEpoch::new(u64::MAX),
            player.record(),
            UUID,
        );
        assert!(!stale.anger_nearby_piglins(&mut ServerAt { g: game, lp }, false));
    });
}
