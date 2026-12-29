//! The prose of `Registrar::register_slot_source_type`, kept out of `notes.rs`.
pub trait Notes {
    #[notes = r#"### Slot sources

- A slot source uses a load-time codec (`ModSlotSourceCodec`) registered by id through `Registrar::register_slot_source_type`. The same registration serves loot tables, item modifiers, and execute. Each entry decodes once at load/bind time into a bound `ModSlotSource`; unknown types or decode errors refuse the load naming the type. `resolve` answers the addressed stacks in stable order; empty means no stacks, not an error. Missing entity or position answers empty. Loot rolls resolve a registered source, including when it is nested in vanilla `group`, `filtered` or `limit_slots`. `/execute if items|slots` and `/item ... from` read those stack copies. `/item replace|fill|override` still writes live slots, so a registered source is refused as a write target."#]
    fn slot_sources();
}
