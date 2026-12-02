use sunrise_items::items::ItemStack;
use sunrise_protocol::packets::play::{
    self, AttributeModifier, AttributeSnapshot, Clientbound as C,
};

fn spawn(dimension: &str) -> play::SpawnInfo {
    play::SpawnInfo {
        dimension_type: 0,
        dimension: dimension.into(),
        seed: 1,
        game_type: 0,
        previous_game_type: None,
        debug: false,
        flat: false,
        last_death: None,
        portal_cooldown: 0,
        sea_level: 63,
    }
}

fn login() -> C {
    C::Login(play::Login {
        player_id: 7,
        hardcore: false,
        levels: vec!["minecraft:overworld".into()],
        max_players: 20,
        chunk_radius: 8,
        simulation_distance: 8,
        reduced_debug_info: false,
        show_death_screen: true,
        limited_crafting: false,
        spawn: spawn("minecraft:overworld"),
        online_mode: false,
        enforces_secure_chat: false,
    })
}

fn position(teleport: i32) -> C {
    C::PlayerPosition(play::PlayerPosition {
        teleport,
        position: [0.5, 65.0, 0.5],
        delta: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
        relatives: 0,
    })
}

/// #13541: a portal's `ClientboundRespawnPacket` keeps the attribute modifiers
/// (`KEEP_ATTRIBUTE_MODIFIERS`): `handleRespawn` gives the new `LocalPlayer`
/// `assignAllValues` of the old one's, the worn armour's among them, and a death's packet
/// only `assignBaseValues`. A new player without them had no armour points, toughness or
/// custom modifier after an End or Nether portal until the armour was worn again.
#[test]
#[ignore = "daily"]
fn a_new_player_after_a_portal_keeps_the_old_ones_modifiers() {
    crate::game::native_entity_refs::tests::with_client_game(|game| {
        let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
        game.connect_local(pipe, "Steve").unwrap();
        game.handle_packet(login()).unwrap();
        game.handle_packet(position(1)).unwrap();
        // The server's attributes for a diamond chestplate (ArmorMaterials.DIAMOND: 8 defence,
        // 2 toughness) and a modifier a command or a datapack gave.
        let armor = game.motion.attributes().id("minecraft:armor").unwrap();
        let toughness = game
            .motion
            .attributes()
            .id("minecraft:armor_toughness")
            .unwrap();
        let modifier = |id: &str, amount| AttributeModifier {
            id: id.into(),
            amount,
            operation: 0,
        };
        game.handle_packet(C::UpdateAttributes(play::UpdateAttributes {
            id: 7,
            values: vec![
                AttributeSnapshot {
                    attribute: armor.registry_id(),
                    base: 0.0,
                    modifiers: vec![
                        modifier("minecraft:armor.chestplate", 8.0),
                        modifier("test:bonus", 3.0),
                    ],
                },
                AttributeSnapshot {
                    attribute: toughness.registry_id(),
                    base: 0.0,
                    modifiers: vec![modifier("minecraft:armor.chestplate", 2.0)],
                },
            ],
        }))
        .unwrap();
        let read = |game: &mut sunrise_client_gameplay::game::ClientGame<'_>, name: &str| {
            game.player.as_mut().unwrap().attribute(name).unwrap()
        };
        assert_eq!(read(game, "minecraft:armor"), 11.0);
        assert_eq!(read(game, "minecraft:armor_toughness"), 2.0);
        // Through the portal: the Respawn keeps all data, the position makes the player.
        game.handle_packet(C::Respawn(play::Respawn {
            spawn: spawn("minecraft:the_end"),
            keep: 3,
        }))
        .unwrap();
        assert!(game.player.is_none());
        game.handle_packet(position(2)).unwrap();
        assert_eq!(read(game, "minecraft:armor"), 11.0);
        assert_eq!(read(game, "minecraft:armor_toughness"), 2.0);
        // Then a Nether portal, the server's attributes arriving before the position: the new
        // player holds them as vanilla's already does.
        game.handle_packet(C::Respawn(play::Respawn {
            spawn: spawn("minecraft:the_nether"),
            keep: 3,
        }))
        .unwrap();
        game.handle_packet(C::UpdateAttributes(play::UpdateAttributes {
            id: 7,
            values: vec![AttributeSnapshot {
                attribute: armor.registry_id(),
                base: 0.0,
                modifiers: vec![modifier("minecraft:armor.chestplate", 8.0)],
            }],
        }))
        .unwrap();
        game.handle_packet(position(3)).unwrap();
        assert_eq!(read(game, "minecraft:armor"), 8.0);
        assert_eq!(read(game, "minecraft:armor_toughness"), 2.0);
        // A death's Respawn keeps no modifiers: base values only.
        game.handle_packet(C::Respawn(play::Respawn {
            spawn: spawn("minecraft:overworld"),
            keep: 0,
        }))
        .unwrap();
        game.handle_packet(position(4)).unwrap();
        assert_eq!(read(game, "minecraft:armor"), 0.0);
        assert_eq!(read(game, "minecraft:armor_toughness"), 0.0);
    });
}

/// `handleLogin` makes the `LocalPlayer` at once, so an `UpdateAttributes` of it that comes
/// before its first position holds (servers that turn the attack cooldown off send a high
/// ATTACK_SPEED right after the login). And only a server's `LivingEntity.tick` gives the
/// player its items' modifiers: a sword taken in hand leaves the sent value alone.
#[test]
#[ignore = "daily"]
fn attributes_sent_before_the_first_position_after_a_login_hold() {
    crate::game::native_entity_refs::tests::with_client_game(|game| {
        let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
        game.connect_local(pipe, "Steve").unwrap();
        game.handle_packet(login()).unwrap();
        let attack_speed = game
            .motion
            .attributes()
            .id("minecraft:attack_speed")
            .unwrap();
        game.handle_packet(C::UpdateAttributes(play::UpdateAttributes {
            id: 7,
            values: vec![AttributeSnapshot {
                attribute: attack_speed.registry_id(),
                base: 1024.0,
                modifiers: Vec::new(),
            }],
        }))
        .unwrap();
        game.handle_packet(position(1)).unwrap();
        assert_eq!(game.main_hand_attack_speed(), 1024.0);
        let selected = game.selected;
        game.inventory[selected] = Some(ItemStack::new("minecraft:diamond_sword", 1));
        game.apply_equipment();
        assert_eq!(game.main_hand_attack_speed(), 1024.0);
    });
}

use sunrise_gameplay_common::game::held_items::HeldItemsGameExt1 as _;
