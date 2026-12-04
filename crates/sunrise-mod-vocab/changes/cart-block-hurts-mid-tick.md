# Minecart block hurts land in the middle of its tick

A minecart's block-contact hurts (a block's `EntityWrite::Hurt` from `step_on`, each `lavaHurt` of lava fluid or a filled lava cauldron, and the cart's own end-of-tick lava check) now land where vanilla's `Entity.applyEffectsFromBlocks` applies them, in the middle of the cart's tick, instead of after it (#7643). A TNT minecart that lava primes counts its fuse down in the same tick, a cart's burn sound comes before its pass's extinguish sound, and a cart a hurt breaks takes no later block pass or `NewMinecartBehavior` track step but goes on with the rest of its tick, as vanilla's removed cart does: a spawner minecart's spawner still ticks, a minecart on the old movement still pushes and picks up (`OldMinecartBehavior.pushAndPickupEntities`; `NewMinecartBehavior` stops stepping, so pushes no more), a TNT minecart's fuse still counts down and explodes it, and a command block minecart that an activator rail activated still runs its command. Its drops and removal effects come at the hurt, but its row stays in the list, removed, until its tick ends, so mods, selectors and other entities see it as gone while its own tick reads it. Boats still queue theirs for after the tick. The stable `mod_api` surface is unchanged: the `vehicle_damage` and `vehicle_destroy` hooks and `entity_invulnerability_check` fire as before, now during the cart's tick, with the cart stored as its tick has left it so far. These native mixin targets change:

Changed signatures (each now returns whether the cart is still in the level):
- `cart_block_effects(&mut self, c: &mut Minecart, old: Vec3)` now returns `bool`.
- `cart_fire_pass(&mut self, c: &mut Minecart, old: Vec3)` now returns `bool`.
- `cart_in_lava(&mut self, c: &mut Minecart)` now returns `bool`.

`move_along_track` and `come_off_track` still return whether the cart is in the level, but a cart a block hurt broke in their move finishes it and they return true.

New targets: `hurt_ticked_cart(&mut self, c: &mut Minecart, hurts: &mut dyn Iterator<Item = ContactHurt>) -> bool` on `ServerGame`, and `cart_pass_finish` (the end of a pass: rain, the extinguish sound, the fire reset). `vehicle_contact_hurt` still runs for every block-contact hurt that is not `lavaHurt`, boats' and minecarts' alike; `apply_vehicle_contact_hurts` now runs only a boat's queue.

`/summon` of a minecart with no NBT now draws its UUID from the cart's own random, as `Entity.<init>` does, so the cart's random starts where vanilla's does and the next entity's seed is not used up by it.
