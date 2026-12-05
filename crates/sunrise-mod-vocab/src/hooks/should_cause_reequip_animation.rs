//! The `should_cause_reequip_animation` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// NeoForge's `IItemExtension.shouldCauseReequipAnimation`: does the
    /// first-person hand lower and raise again to show `stack`, the stack the
    /// hand holds now, in place of `old`, the stack the hand shows? `hand` is
    /// the logical hand (`Hand::Main` or `Hand::Off`), `slot` is the matching
    /// logical [`EquipmentSlot`] (`EquipmentSlot::MainHand` or
    /// `EquipmentSlot::OffHand`), and `slot_changed` compares the selected
    /// hotbar slot with the previous nonempty main-hand check as in
    /// `ClientHooks.shouldCauseReequipAnimation` (always `false` for the off
    /// hand). `reequip` arrives with vanilla's answer
    /// (`!FirstPersonHandsAndItems.shouldInstantlyReplaceVisibleItem`, after
    /// vanilla's immediate replacements have run). `true` selects the normal
    /// lowering animation; `false` shows `stack` without a re-equip dip. Asked
    /// on each non-busy client tick before updating hand heights, main hand
    /// before off hand, whenever both `old` and `stack` are nonempty; an empty
    /// shown or held stack is not asked. Only the `ItemPart`s attached to
    /// `old`'s item are asked. Client-side.
    #[hook(
        receiver = "read",
        dispatch = "flat",
        side = "client",
        version = 2,
        contract = "listen",
        scope = "item",
        key = "old",
        neoforge = "IItemExtension.shouldCauseReequipAnimation"
    )]
    fn should_cause_reequip_animation(
        stack: &ItemStack,
        old: &ItemStack,
        hand: Hand,
        slot: EquipmentSlot,
        slot_changed: bool,
        reequip: &mut bool,
    );
}
