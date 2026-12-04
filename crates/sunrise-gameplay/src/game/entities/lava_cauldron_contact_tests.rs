//! A filled lava cauldron's `LavaCauldronBlock.entityInside` (`LAVA_IGNITE`,
//! then `Entity.lavaHurt`) reaching the entities that check lava on their own:
//! experience orbs, falling blocks, boats and minecarts, through their real ticks.
//! Lava fluid, water, powder snow and fire blocks meet them in the same walk,
//! step by step. The expected values are the ones
//! `tools/command_exec_corpus.py`'s `lava cauldron entity contacts` group
//! reads from a vanilla 26.3 server, except the burn and extinguish sounds,
//! which it cannot hear, the experimental minecarts, which its server cannot
//! turn on, and what mods are told.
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

/// Host a LAN game with one loaded guest (connection 1) that drives `boat`.
fn drive(game: &mut ServerGame<'_>, boat: u32) {
    use crate::game::server_side::lan::LanSettings;
    use sunrise_gameplay_common::game::server_side::native_item_places::tests::guest;
    use sunrise_sim::lan::{NetConfig, hub::HubConfig};
    game.lan_host(
        LanSettings {
            port: 0,
            guest_commands: false,
            force_game_mode: false,
        },
        NetConfig {
            listen: false,
            announce: false,
            ..NetConfig::lan(0, String::new(), 1)
        },
        HubConfig {
            default_game_mode: 0,
            guest_commands: false,
            force_game_mode: false,
            hardcore: false,
            view_distance: 2,
            simulation_distance: 2,
            dimension: game.dim.id().to_owned(),
            allow_flight: false,
            seed: 0,
            max_players: 1,
            integrated: false,
            levels: Default::default(),
            level_seeds: Default::default(),
        },
    )
    .unwrap();
    let at = game.entities.boats[0].core.position;
    let mut driver = guest(1);
    driver.entity_id = 10_001;
    driver.dimension = game.dim.id().to_owned();
    driver.position = [at.x, at.y, at.z];
    driver.previous_position = driver.position;
    driver.loaded = true;
    driver.loading = false;
    driver.load_timeout = 0;
    (driver.vehicle, driver.vehicle_order) = (Some(boat), 1);
    game.server.lan.as_mut().unwrap().hub.guests.push(driver);
}

/// A `NoGravity` boat in the cauldron that a guest's packet lifts clear of it.
fn lift_driven_boat(game: &mut ServerGame<'_>) {
    summon(game, "minecraft:oak_boat", 64.5, "{NoGravity:1b}");
    let boat = game.entities.boats[0].core.id;
    drive(game, boat);
    let at = game.entities.boats[0].core.position;
    game.guest_move_vehicle(
        1,
        &sunrise_protocol::packets::play::MoveVehicleRequest {
            position: [at.x, 65.2, at.z],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
        },
    );
    let b = &game.entities.boats[0];
    assert!(b.bounds().min_position().y > 65.0, "{:?}", b.core.position);
}

/// Summon `kind` at `y` in the middle of the cauldron's cell.
fn summon(game: &mut ServerGame<'_>, kind: &str, y: f64, nbt: &str) {
    let [x, _, z] = CAULDRON.map(f64::from);
    game.summon_with_nbt(kind, [x + 0.5, y, z + 0.5], nbt)
        .unwrap()
        .unwrap_or_else(|| panic!("summon {kind}"));
}

/// Run `tick` with the server's sounds captured; how many `event` sounds it played.
fn heard(game: &mut ServerGame<'_>, event: &str, tick: impl FnOnce(&mut ServerGame<'_>)) -> usize {
    game.start_audio_capture();
    tick(game);
    let sounds = std::mem::take(&mut game.server.pending_sounds);
    game.stop_audio_capture();
    sounds.iter().filter(|sound| sound.event == event).count()
}

/// Run `tick` with the server's sounds captured; the burn sounds it played.
fn burns(game: &mut ServerGame<'_>, tick: impl FnOnce(&mut ServerGame<'_>)) -> usize {
    heard(game, "minecraft:entity.generic.burn", tick)
}

/// Run `tick` with the server's sounds captured; how many burn and
/// extinguish sounds it played.
fn burns_and_extinguishes(
    game: &mut ServerGame<'_>,
    tick: impl FnOnce(&mut ServerGame<'_>),
) -> (usize, usize) {
    game.start_audio_capture();
    tick(game);
    let sounds = std::mem::take(&mut game.server.pending_sounds);
    game.stop_audio_capture();
    let count = |event: &str| sounds.iter().filter(|sound| sound.event == event).count();
    (
        count("minecraft:entity.generic.burn"),
        count("minecraft:entity.generic.extinguish_fire"),
    )
}

/// Put `block` where the cauldron is.
fn replace_cauldron(game: &mut ServerGame<'_>, block: &str) {
    let [x, y, z] = CAULDRON;
    let command = format!("setblock {x} {y} {z} {block}");
    assert!(game.as_console(|g| g.run_command(&command)));
}

/// A minecart saved burning (`Fire:300s`) on the floor where the cauldron
/// was, in `block`; then one tick: its fire and the extinguish sounds.
fn burning_cart_in(game: &mut ServerGame<'_>, block: &str) -> (i32, usize) {
    replace_cauldron(game, block);
    summon(game, "minecraft:minecart", 64.0, "{Fire:300s}");
    assert_eq!(game.entities.carts[0].fire_ticks, 300);
    let extinguished = heard(game, "minecraft:entity.generic.extinguish_fire", |game| {
        game.tick_carts()
    });
    (game.entities.carts[0].fire_ticks, extinguished)
}

/// Turn on the `minecart_improvements` experiment (`NewMinecartBehavior`).
fn with_new_minecarts(game: &mut ServerGame<'_>) {
    let mut features = game.level.enabled_features.to_vec();
    features.push("minecraft:minecart_improvements".into());
    game.level.enabled_features = features.into();
    game.ui.rules =
        sunrise_game_data::gamerules::GameRules::with_features(&game.level.enabled_features);
}

/// A mod that cancels every vehicle's damage (`native_vehicle_damage`).
struct CancelVehicleDamage;

#[mod_api::__subscriptions]
impl mod_api::Hooks for CancelVehicleDamage {
    fn vehicle_damage(
        &self,
        _: &mut dyn mod_api::ServerHost,
        _: &mut mod_api::VehicleDamageEvent<'_>,
    ) -> mod_api::Flow {
        mod_api::Flow::Cancel
    }
}

/// The entities a mod was told `entity_tick_post` for, in order.
static TOLD_POST: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// A mod that writes down each `entity_tick_post` it is told.
struct ToldPost;

#[mod_api::__subscriptions]
impl mod_api::Hooks for ToldPost {
    fn entity_tick_post(
        &self,
        _: mod_api::HostSide<'_>,
        event: &mut mod_api::EntityTickPostEvent<'_>,
    ) {
        TOLD_POST.lock().unwrap().push(event.entity);
    }
}

/// Put `block` at `at`.
fn set_block(game: &mut ServerGame<'_>, [x, y, z]: [i32; 3], block: &str) {
    let command = format!("setblock {x} {y} {z} {block}");
    assert!(game.as_console(|g| g.run_command(&command)));
}

/// A half-block cube standing at `at`, for walks over hand-placed cells.
fn half_block(at: sunrise_core::geometry::Vec3) -> sunrise_core::geometry::Aabb {
    use sunrise_core::geometry::Vec3;
    sunrise_core::geometry::Aabb::new(
        at.subtract(Vec3::new(0.25, 0.0, 0.25)),
        at.add_vector(Vec3::new(0.25, 0.5, 0.25)),
    )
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
        &[
            "orb",
            "falling_block",
            "boat",
            "minecart",
            "invulnerable_orb",
            "invulnerable_boat",
            "invulnerable_minecart",
            "rising_boat",
            "rising_invulnerable_boat",
            "driven_boat_leaving_the_cauldron",
            "driven_boat_teleported_after_its_move",
            "boat_left_by_its_driver_after_its_move",
            "ridden_boat",
            "rising_minecart",
            "rising_new_minecart",
            "silent_orb",
            "silent_boat",
            "silent_minecart",
            "burning_minecart",
            "burning_minecart_in_water",
            "burning_minecart_in_powder_snow",
            "cancelled_boat",
            "cancelled_minecart",
            "frozen_boat_between_cauldrons",
            "frozen_boat_on_fire",
            "told_minecart",
            "boat_from_water_into_lava",
            "new_minecart_from_water_into_lava",
            "minecart_relit_by_its_own_lava_check",
            "minecart_broken_in_lava_still_burns",
            "tnt_minecart_draws_from_its_own_random",
            "walk_steps_across_axes",
            "walk_keeps_a_visited_cell",
        ],
    ) {
        return;
    }
    let case = std::env::var(CASE).unwrap_or_default();
    let run = || {
        with_cauldron(|game| match case.as_str() {
            // An orb resting on the cauldron's floor (4 pixels up) is in its lava:
            // lit for 300 ticks and hurt for 4 of its 5 health, with the burn
            // sound. A cauldron is no lava fluid, so the next tick's
            // `Entity.baseTick` burn (300 % 20 == 0, not `isInLava`) takes the
            // last point and discards it.
            "orb" => {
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
            "falling_block" => {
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
            "boat" => {
                summon(game, "minecraft:oak_boat", 64.25, "{}");
                assert_eq!(burns(game, |game| game.tick_boats()), 2);
                assert!(game.entities.boats.is_empty(), "the lava breaks the boat");
            }
            // A cart's behaviour runs `applyEffectsFromBlocks` twice a tick (after
            // `move`, then in `OldMinecartBehavior.tick`): the second hurt breaks it.
            "minecart" => {
                summon(game, "minecraft:minecart", 64.25, "{}");
                assert_eq!(burns(game, |game| game.tick_carts()), 2);
                assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
            }
            // `Invulnerable`: `ExperienceOrb.hurtServer` refuses each hurt, so
            // `lavaHurt` plays nothing, but `LAVA_IGNITE` lights it. The next
            // tick's `baseTick` burns the fire down to 299 (its burn refused too)
            // and the cauldron lights it to 300 again.
            "invulnerable_orb" => {
                summon(
                    game,
                    "minecraft:experience_orb",
                    64.25,
                    "{Value:1,Invulnerable:1b}",
                );
                for _ in 0..2 {
                    assert_eq!(burns(game, ordered_tick), 0);
                    let orb = &game.entities.orbs[0];
                    assert_eq!((orb.health, orb.fire_ticks), (5, 300));
                }
            }
            // `VehicleEntity.hurtServer` refuses both hurts: no burn sound, no
            // damage, and the boat burns at 300 after each tick. Lava's
            // CLEAR_FREEZE (`lavaIgnite` clears it too) thaws it in the first
            // pass, which ends with the extinguish sound (`wasFreezing &&
            // !isFreezing()`); later passes find it thawed.
            "invulnerable_boat" => {
                summon(
                    game,
                    "minecraft:oak_boat",
                    64.25,
                    "{Invulnerable:1b,TicksFrozen:100}",
                );
                assert_eq!(game.entities.boats[0].ticks_frozen, 100);
                for thaws in [1, 0] {
                    let heard = burns_and_extinguishes(game, |game| game.tick_boats());
                    assert_eq!(heard, (0, thaws));
                    let boat = &game.entities.boats[0];
                    assert_eq!((boat.damage, boat.fire_ticks), (0.0, 300));
                    assert_eq!(boat.ticks_frozen, 0);
                }
            }
            // A cart has no `baseTick`: its fire stays at 300.
            "invulnerable_minecart" => {
                summon(
                    game,
                    "minecraft:minecart",
                    64.25,
                    "{Invulnerable:1b,TicksFrozen:100}",
                );
                assert_eq!(game.entities.carts[0].ticks_frozen, 100);
                for thaws in [1, 0] {
                    let heard = burns_and_extinguishes(game, |game| game.tick_carts());
                    assert_eq!(heard, (0, thaws));
                    let cart = &game.entities.carts[0];
                    assert_eq!((cart.damage, cart.fire_ticks), (0.0, 300));
                    assert_eq!(cart.ticks_frozen, 0);
                }
            }
            // A boat that starts in the cauldron's cell and rises out of it in one
            // tick: its box ends above the cauldron, but the first
            // `applyEffectsFromBlocks` sweeps the move it recorded and the second
            // the line from where the tick started, and both start in the
            // cauldron. Two hurts break it.
            "rising_boat" => {
                let nbt = "{NoGravity:1b,Motion:[0.0d,0.6d,0.0d]}";
                summon(game, "minecraft:oak_boat", 64.5, nbt);
                assert_eq!(burns(game, |game| game.tick_boats()), 2);
                assert!(
                    game.entities.boats.is_empty(),
                    "the swept lava breaks the boat"
                );
            }
            // The same move with the hurts refused: the box ends clear of the
            // cauldron (its top is at 65), and the swept contact still lit it.
            "rising_invulnerable_boat" => {
                let nbt = "{NoGravity:1b,Invulnerable:1b,Motion:[0.0d,0.6d,0.0d]}";
                summon(game, "minecraft:oak_boat", 64.5, nbt);
                assert_eq!(burns(game, |game| game.tick_boats()), 0);
                let boat = &game.entities.boats[0];
                assert!(
                    boat.bounds().min_position().y > 65.0,
                    "{:?}",
                    boat.core.position
                );
                assert_eq!(boat.fire_ticks, 300);
            }
            // A guest's packet lifts the boat it drives out of the cauldron
            // between two ticks. `handleMoveVehicle`'s `vehicle.move`
            // recorded that move, so the boat's first `applyEffectsFromBlocks`
            // sweeps it from inside the cauldron: lit, and one hurt. The
            // second looks only where the boat is (`commonTick` set its
            // `oldPosition` there), clear of the cauldron.
            "driven_boat_leaving_the_cauldron" => {
                lift_driven_boat(game);
                assert_eq!(burns(game, |game| game.tick_boats()), 1);
                let b = &game.entities.boats[0];
                assert_eq!(b.fire_ticks, 300);
            }
            // Teleporting the boat after that move drops it
            // (`teleportSetPosition`'s `clearMovementThisTick`): its passes
            // look only where it was sent, clear of the cauldron.
            "driven_boat_teleported_after_its_move" => {
                lift_driven_boat(game);
                let [x, _, z] = CAULDRON;
                let command = format!("tp @e[type=minecraft:oak_boat] {} 66 {}", x + 3, z);
                assert!(game.as_console(|g| g.run_command(&command)));
                assert_eq!(burns(game, |game| game.tick_boats()), 0);
                assert_eq!(game.entities.boats[0].fire_ticks, 0);
            }
            // A driver who gets out after that move leaves it recorded: only
            // `applyEffectsFromBlocks` empties `movementThisTick`, so the
            // boat's own tick sweeps it.
            "boat_left_by_its_driver_after_its_move" => {
                lift_driven_boat(game);
                let host = game.server.lan.as_mut().unwrap();
                host.hub.guests.update(0, |g| g.vehicle = None);
                assert_eq!(burns(game, |game| game.tick_boats()), 1);
                assert_eq!(game.entities.boats[0].fire_ticks, 300);
            }
            // The boat this game's own player rides meets the lava like any
            // other: its two passes break it and put the player off.
            "ridden_boat" => {
                summon(game, "minecraft:oak_boat", 64.25, "{}");
                let boat = &game.entities.boats[0];
                let (id, at) = (boat.core.id, boat.core.position);
                let mut player = sunrise_sim::motion::PlayerMotion::new(game.motion, at);
                player.entity_id = 511;
                game.common.player = Some(player);
                game.common.riding = Some(id);
                assert_eq!(burns(game, |game| game.tick_boats()), 2);
                assert!(game.entities.boats.is_empty(), "the lava breaks the boat");
                assert_eq!(game.common.riding, None);
            }
            // `OldMinecartBehavior`'s `applyEffectsFromBlocks`
            // (`AbstractMinecart.applyEffectsFromBlocks`) only looks at the cart's
            // box where it is, after its move and again in its tick: a cart that
            // rises out of the cauldron in one tick never meets it.
            "rising_minecart" => {
                let nbt = "{NoGravity:1b,Motion:[0.0d,0.6d,0.0d]}";
                summon(game, "minecraft:minecart", 64.5, nbt);
                assert_eq!(burns(game, |game| game.tick_carts()), 0);
                let cart = &game.entities.carts[0];
                assert!(
                    cart.bounds().min_position().y > 65.0,
                    "{:?}",
                    cart.core.position
                );
                assert_eq!((cart.damage, cart.fire_ticks), (0.0, 0));
            }
            // `NewMinecartBehavior` goes to `Entity.applyEffectsFromBlocks`, twice
            // for the track step `comeOffTrack` makes: the first sweeps the move,
            // the second the line from `oldPosition`, and both start in the
            // cauldron. Two hurts break it.
            "rising_new_minecart" => {
                with_new_minecarts(game);
                let nbt = "{NoGravity:1b,Motion:[0.0d,0.6d,0.0d]}";
                summon(game, "minecraft:minecart", 64.5, nbt);
                assert_eq!(burns(game, |game| game.tick_carts()), 2);
                assert!(
                    game.entities.carts.is_empty(),
                    "the swept lava breaks the cart"
                );
            }
            // `Silent`: `lavaHurt` plays nothing, but the hurts land.
            "silent_orb" => {
                summon(
                    game,
                    "minecraft:experience_orb",
                    64.25,
                    "{Value:1,Silent:1b}",
                );
                assert_eq!(burns(game, ordered_tick), 0);
                let orb = &game.entities.orbs[0];
                assert_eq!((orb.health, orb.fire_ticks), (1, 300));
            }
            // The thaw's extinguish sound has no `Silent` check
            // (`playEntityOnFireExtinguishedSound`).
            "silent_boat" => {
                summon(
                    game,
                    "minecraft:oak_boat",
                    64.25,
                    "{Silent:1b,TicksFrozen:100}",
                );
                let heard = burns_and_extinguishes(game, |game| game.tick_boats());
                assert_eq!(heard, (0, 1));
                assert!(game.entities.boats.is_empty(), "the lava breaks the boat");
            }
            "silent_minecart" => {
                summon(
                    game,
                    "minecraft:minecart",
                    64.25,
                    "{Silent:1b,TicksFrozen:100}",
                );
                let heard = burns_and_extinguishes(game, |game| game.tick_carts());
                assert_eq!(heard, (0, 1));
                assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
            }
            // A cart runs no `Entity.baseTick`: nothing burns its fire down.
            "burning_minecart" => {
                for _ in 0..2 {
                    let (fire, extinguished) = if game.entities.carts.is_empty() {
                        burning_cart_in(game, "minecraft:air")
                    } else {
                        let extinguished =
                            heard(game, "minecraft:entity.generic.extinguish_fire", |game| {
                                game.tick_carts()
                            });
                        (game.entities.carts[0].fire_ticks, extinguished)
                    };
                    assert_eq!((fire, extinguished), (300, 0));
                }
            }
            // `WaterFluid.entityInside`'s `EXTINGUISH` puts it out, with the sound.
            "burning_minecart_in_water" => {
                assert_eq!(burning_cart_in(game, "minecraft:water"), (0, 1));
            }
            // `PowderSnowBlock.entityInside`: the burning cart melts the powder
            // snow (`mob_griefing`), then `EXTINGUISH` puts it out.
            "burning_minecart_in_powder_snow" => {
                assert_eq!(burning_cart_in(game, "minecraft:powder_snow"), (0, 1));
                let [x, y, z] = CAULDRON;
                let state = game.world.block(x, y, z);
                assert_eq!(&*game.res.facts().get(state).name, "minecraft:air");
            }
            // A mod cancels each hurt (`native_vehicle_damage`): `hurtServer`
            // returns false, so `lavaHurt` plays nothing, while LAVA_IGNITE still
            // lights the vehicle.
            "cancelled_boat" => {
                summon(game, "minecraft:oak_boat", 64.25, "{}");
                assert_eq!(burns(game, |game| game.tick_boats()), 0);
                let boat = &game.entities.boats[0];
                assert_eq!((boat.damage, boat.fire_ticks), (0.0, 300));
            }
            "cancelled_minecart" => {
                summon(game, "minecraft:minecart", 64.25, "{}");
                assert_eq!(burns(game, |game| game.tick_carts()), 0);
                let cart = &game.entities.carts[0];
                assert_eq!((cart.damage, cart.fire_ticks), (0.0, 300));
            }
            // A frozen boat on the edge between two cauldrons meets both in its
            // first pass: thawed, then two hurts break it there. The thaw's
            // extinguish sound still plays, after the two burn sounds, since
            // `applyEffectsFromBlocks` checks it after `applyAndClear`.
            "frozen_boat_between_cauldrons" => {
                let [x, y, z] = CAULDRON;
                let command = format!("setblock {} {y} {z} minecraft:lava_cauldron", x + 1);
                assert!(game.as_console(|g| g.run_command(&command)));
                let at = [f64::from(x + 1), 64.25, f64::from(z) + 0.5];
                game.summon_with_nbt("minecraft:oak_boat", at, "{TicksFrozen:100}")
                    .unwrap()
                    .expect("summon the boat");
                let heard = burns_and_extinguishes(game, |game| game.tick_boats());
                assert_eq!(heard, (2, 1));
                assert!(game.entities.boats.is_empty(), "the lava breaks the boat");
            }
            // A fire block clears the frost too (`BaseFireBlock.entityInside`'s
            // CLEAR_FREEZE, and `igniteForSeconds(8)`), with the extinguish
            // sound; `Invulnerable` refuses its `inFire` hurts.
            "frozen_boat_on_fire" => {
                // Fire needs a floor to stay; the fixture's chunks are empty.
                let [x, y, z] = CAULDRON;
                let command = format!("setblock {x} {} {z} minecraft:stone", y - 1);
                assert!(game.as_console(|g| g.run_command(&command)));
                replace_cauldron(game, "minecraft:fire");
                let state = game.world.block(x, y, z);
                assert_eq!(&*game.res.facts().get(state).name, "minecraft:fire");
                summon(
                    game,
                    "minecraft:oak_boat",
                    64.0,
                    "{Invulnerable:1b,TicksFrozen:100}",
                );
                let heard = burns_and_extinguishes(game, |game| game.tick_boats());
                assert_eq!(heard, (0, 1));
                let boat = &game.entities.boats[0];
                assert_eq!((boat.damage, boat.ticks_frozen), (0.0, 0));
                assert_eq!(boat.fire_ticks, 160);
            }
            // A cart the lava breaks is gone after its tick, and a mod listening
            // to `entity_tick_post` is still told about it, which the hook does
            // for an entity removed in its tick.
            "told_minecart" => {
                summon(game, "minecraft:minecart", 64.25, "{}");
                let id = game.entities.carts[0].core.id;
                game.tick_carts();
                assert!(game.entities.carts.is_empty(), "the lava breaks the cart");
                assert_eq!(*TOLD_POST.lock().unwrap(), [id]);
            }
            // `InsideBlockEffectApplier.StepBasedCollector` applies a pass's
            // steps in order. A boat that starts in water and moves toward lava
            // fluid two blocks on stays short of it on the first tick (the
            // water slows it). On the second its box still starts in the water
            // and ends in the lava: the water's EXTINGUISH (the first step)
            // comes before the lava's LAVA_IGNITE (a later step), so it ends
            // lit. `Invulnerable` keeps it whole.
            "boat_from_water_into_lava" => {
                let [x, y, z] = CAULDRON;
                set_block(game, [x, y, z], "minecraft:water");
                set_block(game, [x + 2, y, z], "minecraft:lava");
                let nbt = "{Invulnerable:1b,NoGravity:1b,Motion:[1.5d,0.0d,0.0d]}";
                summon(game, "minecraft:oak_boat", 64.0, nbt);
                for fire in [0, 300] {
                    game.tick_boats();
                    assert_eq!(game.entities.boats[0].fire_ticks, fire);
                }
                let boat = &game.entities.boats[0];
                assert!(
                    boat.bounds().max_position().x > f64::from(x + 2),
                    "{:?}",
                    boat.core.position
                );
            }
            // The same order for a `NewMinecartBehavior` cart, whose passes
            // sweep too: it falls from water through an air gap into lava fluid
            // and ends lit. The harness's server can't turn the experiment on.
            "new_minecart_from_water_into_lava" => {
                with_new_minecarts(game);
                let [x, y, z] = CAULDRON;
                set_block(game, [x, y - 1, z], "minecraft:stone");
                set_block(game, [x, y, z], "minecraft:lava");
                set_block(game, [x, y + 2, z], "minecraft:water");
                let nbt = "{Invulnerable:1b,Motion:[0.0d,-1.5d,0.0d]}";
                summon(game, "minecraft:minecart", 66.0, nbt);
                game.tick_carts();
                let cart = &game.entities.carts[0];
                assert!(
                    cart.core.position.y < f64::from(y) + 0.888,
                    "{:?}",
                    cart.core.position
                );
                assert_eq!(cart.fire_ticks, 300);
            }
            // `AbstractMinecart.tick`'s own `isInLava` check after the passes:
            // a cart between powder snow and lava fluid (placed after a tick
            // on stone; `mob_griefing` off, so the snow stays) is lit and put
            // out by each pass, then relit.
            "minecart_relit_by_its_own_lava_check" => {
                let [x, y, z] = CAULDRON;
                replace_cauldron(game, "minecraft:air");
                set_block(game, [x, y - 1, z], "minecraft:stone");
                set_block(game, [x + 1, y - 1, z], "minecraft:stone");
                let at = [f64::from(x + 1), f64::from(y), f64::from(z) + 0.5];
                game.summon_with_nbt("minecraft:minecart", at, "{Invulnerable:1b}")
                    .unwrap()
                    .unwrap();
                game.tick_carts();
                assert_eq!(game.entities.carts[0].fire_ticks, 0);
                assert!(game.as_console(|g| g.run_command("gamerule mob_griefing false")));
                set_block(game, [x, y, z], "minecraft:powder_snow");
                set_block(game, [x + 1, y, z], "minecraft:lava");
                game.tick_carts();
                let cart = &game.entities.carts[0];
                assert_eq!((cart.fire_ticks, cart.ticks_frozen), (300, 0));
            }
            // A cart that lava fluid reaches after a tick on stone: the first
            // pass's `lavaHurt` (40 damage), the second's, which breaks it,
            // then the tick's own, which `VehicleEntity.hurtServer` takes for
            // the removed cart: three burn sounds.
            "minecart_broken_in_lava_still_burns" => {
                let [x, y, z] = CAULDRON;
                replace_cauldron(game, "minecraft:air");
                set_block(game, [x, y - 1, z], "minecraft:stone");
                summon(game, "minecraft:minecart", f64::from(y), "{}");
                game.tick_carts();
                set_block(game, [x, y, z], "minecraft:lava");
                assert_eq!(burns(game, |game| game.tick_carts()), 3);
                assert!(game.entities.carts.is_empty());
            }
            // A TNT minecart in the cauldron: fire destroys it at the first
            // `lavaHurt` (`MinecartTNT.shouldSourceDestroy`), whose
            // `destroy` primes the fuse (two `nextInt(20)`) before the burn
            // sound; the second hurt finds it primed and plays its sound. All
            // from the cart's own random. The fuse read is the primed value:
            // vanilla has already counted it down once by the end of this
            // tick, Sunrise does that a tick late (#7643).
            "tnt_minecart_draws_from_its_own_random" => {
                use sunrise_core::random::RandomSource as _;
                summon(
                    game,
                    "minecraft:tnt_minecart",
                    f64::from(CAULDRON[1]) + 0.25,
                    "{}",
                );
                let mut random = game.entities.carts[0].random.clone();
                assert_eq!(burns(game, |game| game.tick_carts()), 2);
                let fuse = random.next_int_bound(20).unwrap() + random.next_int_bound(20).unwrap();
                let _ = random.next_float();
                let _ = random.next_float();
                let cart = &game.entities.carts[0];
                assert_eq!(cart.fuse, fuse);
                assert_eq!(cart.random.clone().next_int(), random.next_int());
            }
            // The shared walk's steps for a move split by axis (up two
            // blocks, then one east): powder snow on the way up (step 1),
            // stone above it (step 2), then lava fluid on the way east (step
            // 1 of that segment). The stone advances the step, so the snow's
            // EXTINGUISH and the lava's LAVA_IGNITE stay in separate steps,
            // in that order.
            "walk_steps_across_axes" => {
                let [x, y, z] = CAULDRON;
                replace_cauldron(game, "minecraft:air");
                set_block(game, [x, y + 1, z], "minecraft:powder_snow");
                set_block(game, [x, y + 2, z], "minecraft:stone");
                set_block(game, [x + 1, y + 2, z], "minecraft:lava");
                let from = sunrise_core::geometry::Vec3::new(
                    f64::from(x) + 0.5,
                    f64::from(y) + 0.25,
                    f64::from(z) + 0.5,
                );
                let delta = sunrise_core::geometry::Vec3::new(1.0, 2.0, 0.0);
                let movement = sunrise_sim::entities::Movement {
                    from,
                    to: from.add_vector(delta),
                    wanted: Some(delta),
                };
                let steps = game.vehicle_inside_steps(&[movement], half_block, 0.0, true, true);
                let met: Vec<_> = steps.iter().map(|s| (s.snow.len(), s.lava)).collect();
                assert_eq!(met, [(1, 0), (0, 1)]);
            }
            // A cell a move enters is visited, effect or not: water entered
            // above its surface by one move is not met by the next one, which
            // goes down into it.
            "walk_keeps_a_visited_cell" => {
                let [x, y, z] = CAULDRON;
                replace_cauldron(game, "minecraft:water");
                let at = |up: f64| {
                    sunrise_core::geometry::Vec3::new(
                        f64::from(x) + 0.5,
                        f64::from(y) + up,
                        f64::from(z) + 0.5,
                    )
                };
                let moves =
                    [(1.2, 0.95), (0.95, 0.5)].map(|(from, to)| sunrise_sim::entities::Movement {
                        from: at(from),
                        to: at(to),
                        wanted: None,
                    });
                let steps = game.vehicle_inside_steps(&moves, half_block, 0.0, true, true);
                assert!(steps.iter().all(|s| !s.water), "{steps:?}");
                // The second move alone does meet it.
                let steps = game.vehicle_inside_steps(&moves[1..], half_block, 0.0, true, true);
                assert!(steps.iter().any(|s| s.water), "{steps:?}");
            }
            case => panic!("unknown case {case:?}"),
        })
    };
    if case.starts_with("cancelled_") {
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "cancel_vehicle_damage",
            Box::new(CancelVehicleDamage),
        )]
        .into();
        mod_platform::testing::with_mods(mods, run);
    } else if case == "told_minecart" {
        let mods: mod_api::Mods =
            vec![mod_api::ModEntry::new("told_post", Box::new(ToldPost))].into();
        mod_platform::testing::with_mods(mods, run);
    } else {
        run();
    }
}
