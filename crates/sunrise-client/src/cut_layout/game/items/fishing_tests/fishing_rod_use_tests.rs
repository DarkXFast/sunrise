//! A bite reeled in with `use_fishing_rod` rolls the vanilla `minecraft:gameplay/fishing` table.
use std::sync::Arc;
use sunrise_command::args::GameMode;
use sunrise_core::geometry::Vec3;
use sunrise_core::random::{EntityRandom, LegacyRandom, LevelRandom};
use sunrise_gameplay::game::native_entity_refs::tests::{bind_local_player, with_game_at};
use sunrise_gameplay_common::game::fishing_common::State;
use sunrise_items::items::ItemStack;
use sunrise_level::chunk::Chunk;
use sunrise_sim::motion::PlayerMotion;

/// `new java.util.Random(42).nextInt(6) + 1`.
const ORB_OF_SEED_42: i32 = 3;

/// Casts, fills a pool reaching `reach` blocks from the hook's column around it, lets the hook tick once on a bite and reels it in.
fn catch_in_pool(reach: i32, open_water: bool) {
    let root = crate::prepared_test_root::prepared_root(&[]);
    with_game_at(root, |game| {
        game.with_turn(|game, lp| {
            let (water, stone) = {
                let registry = &game.pack.assets.registry;
                (
                    registry.default_state("minecraft:water").unwrap(),
                    registry.default_state("minecraft:stone").unwrap(),
                )
            };
            let chunks = &mut lp.common.lv.world.chunks;
            chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            game.hold_console_body(
                lp,
                Box::new(PlayerMotion::new(game.motion, Vec3::new(8.5, 64.0, 8.5))),
            );
            lp.common.pl.inventory[0] = Some(ItemStack::new("minecraft:fishing_rod", 1));
            lp.common.pl.selected = 0;
            lp.common.pl.mode = GameMode::Survival;
            bind_local_player(game, lp, 12, 0x1234);
            game.level.seed = 12345;
            *lp.common.lv.world.random.get_mut() = LevelRandom::for_level(LegacyRandom::new(12345));
            game.load_server_loot();

            let rod = lp.common.pl.inventory[0].clone().unwrap();
            assert!(game.use_fishing_rod(lp, &rod));
            let key = lp.common.lv.bodies.hooks.iter().next().expect("a cast").0;
            let at = lp.common.lv.store.base(key).unwrap().position();
            let [x, y, z] = [at.x, at.y, at.z].map(|c| c.floor() as i32);
            for dx in -3i32..=3 {
                for dz in -3i32..=3 {
                    let wet = dx.abs() <= reach && dz.abs() <= reach;
                    let state = if wet { water } else { stone };
                    for depth in 0..3 {
                        let world = &mut lp.common.lv.world;
                        world.set(x + dx, y - depth, z + dz, state).unwrap();
                    }
                }
            }
            let hook = lp.common.lv.bodies.hooks.get_mut(key).unwrap();
            hook.state = State::Bobbing;
            hook.nibble = 20;
            hook.open_water = true;
            game.tick_hook_body(lp, key).unwrap();
            let hook = lp.common.lv.bodies.hooks.get(key).unwrap();
            assert!(hook.nibble > 0, "the fish still bites");
            assert_eq!(hook.open_water, open_water, "the hook's open water");
            *lp.common.lv.store.random_mut(key).unwrap() =
                EntityRandom::own(LegacyRandom::new(42));

            let items = lp.common.lv.bodies.items.iter().len();
            let orbs = lp.common.lv.bodies.orbs.iter().len();
            assert!(game.use_fishing_rod(lp, &rod));

            let bodies = &lp.common.lv.bodies;
            let caught: Vec<_> = bodies
                .items
                .iter()
                .skip(items)
                .map(|(_, item)| (item.stack.item.to_string(), item.stack.count))
                .collect();
            let orbs: Vec<_> = bodies
                .orbs
                .iter()
                .skip(orbs)
                .map(|(_, orb)| orb.value)
                .collect();
            let custom = lp.common.pl.stats.values.get("minecraft:custom");
            let fish_caught = custom
                .and_then(|stats| stats.get("minecraft:fish_caught"))
                .copied()
                .unwrap_or(0);
            let rod_damage = lp.common.pl.inventory[0].as_ref().unwrap().damage;
            println!(
                "open water {open_water}: {caught:?} orbs {orbs:?} fish_caught {fish_caught} rod damage {rod_damage}"
            );
            assert_eq!(caught.len(), 1, "one caught item: {caught:?}");
            assert_eq!(orbs, [ORB_OF_SEED_42]);
            assert_eq!(fish_caught, 1);
            assert_eq!(rod_damage, 1);
            assert!(bodies.hooks.iter().next().is_none());
        });
    });
}

#[test]
#[ignore = "daily"]
fn using_the_rod_on_a_bite_in_open_water_catches_a_fish() {
    catch_in_pool(3, true);
}

#[test]
#[ignore = "daily"]
fn using_the_rod_on_a_bite_in_a_small_pool_catches_a_fish() {
    catch_in_pool(0, false);
}
