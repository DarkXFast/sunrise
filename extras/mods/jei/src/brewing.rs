//! JEI's Brewing category (`BrewingRecipeCategory`): every `minecraft:brewing` recipe the game lists (26.3 keeps
//! brewing as recipe files, vanilla's and content mods'), as a brewing stand: the reagent on top, the bottle in, the
//! bottle out, blaze powder. A game that lists none gets vanilla's mixes from the table below
//! (`PotionBrewing.addVanillaMixes`).

use crate::subtypes::potion_json;
use crate::vanilla::Ctx;
use crate::view::{Card, Role};
use mod_api::*;

/// `addStartMix(ingredient, potion)`: water + it makes mundane, awkward + it makes the potion.
const START: &[(&str, &str)] = &[
    ("breeze_rod", "wind_charged"),
    ("slime_block", "oozing"),
    ("stone", "infested"),
    ("cobweb", "weaving"),
    ("magma_cream", "fire_resistance"),
    ("rabbit_foot", "leaping"),
    ("sugar", "swiftness"),
    ("glistering_melon_slice", "healing"),
    ("spider_eye", "poison"),
    ("ghast_tear", "regeneration"),
    ("blaze_powder", "strength"),
];

/// `addMix(from, ingredient, to)`.
const MIXES: &[(&str, &str, &str)] = &[
    ("water", "glowstone_dust", "thick"),
    ("water", "redstone", "mundane"),
    ("water", "nether_wart", "awkward"),
    ("awkward", "golden_carrot", "night_vision"),
    ("night_vision", "redstone", "long_night_vision"),
    ("night_vision", "fermented_spider_eye", "invisibility"),
    ("long_night_vision", "fermented_spider_eye", "long_invisibility"),
    ("invisibility", "redstone", "long_invisibility"),
    ("fire_resistance", "redstone", "long_fire_resistance"),
    ("leaping", "redstone", "long_leaping"),
    ("leaping", "glowstone_dust", "strong_leaping"),
    ("leaping", "fermented_spider_eye", "slowness"),
    ("long_leaping", "fermented_spider_eye", "long_slowness"),
    ("slowness", "redstone", "long_slowness"),
    ("slowness", "glowstone_dust", "strong_slowness"),
    ("awkward", "turtle_helmet", "turtle_master"),
    ("turtle_master", "redstone", "long_turtle_master"),
    ("turtle_master", "glowstone_dust", "strong_turtle_master"),
    ("swiftness", "fermented_spider_eye", "slowness"),
    ("long_swiftness", "fermented_spider_eye", "long_slowness"),
    ("swiftness", "redstone", "long_swiftness"),
    ("swiftness", "glowstone_dust", "strong_swiftness"),
    ("awkward", "pufferfish", "water_breathing"),
    ("water_breathing", "redstone", "long_water_breathing"),
    ("healing", "glowstone_dust", "strong_healing"),
    ("healing", "fermented_spider_eye", "harming"),
    ("strong_healing", "fermented_spider_eye", "strong_harming"),
    ("harming", "glowstone_dust", "strong_harming"),
    ("poison", "fermented_spider_eye", "harming"),
    ("long_poison", "fermented_spider_eye", "harming"),
    ("strong_poison", "fermented_spider_eye", "strong_harming"),
    ("poison", "redstone", "long_poison"),
    ("poison", "glowstone_dust", "strong_poison"),
    ("regeneration", "redstone", "long_regeneration"),
    ("regeneration", "glowstone_dust", "strong_regeneration"),
    ("strength", "redstone", "long_strength"),
    ("strength", "glowstone_dust", "strong_strength"),
    ("water", "fermented_spider_eye", "weakness"),
    ("weakness", "redstone", "long_weakness"),
    ("awkward", "phantom_membrane", "slow_falling"),
    ("slow_falling", "redstone", "long_slow_falling"),
];

const CONTAINERS: [&str; 3] = ["minecraft:potion", "minecraft:splash_potion", "minecraft:lingering_potion"];

/// Every mix as (from potion, ingredient item, to potion), all ids with their namespace, in vanilla's order.
fn mixes() -> Vec<(String, String, String)> {
    let mc = |s: &str| format!("minecraft:{s}");
    let mut out: Vec<(String, String, String)> = Vec::new();
    // `addVanillaMixes` registers the plain mixes and the start mixes interleaved; JEI lists them in that order. The
    // plain table first, then each start mix's two, keeps every one of them and stays close to it.
    for (from, ing, to) in MIXES {
        out.push((mc(from), mc(ing), mc(to)));
    }
    for (ing, to) in START {
        out.push((mc("water"), mc(ing), mc("mundane")));
        out.push((mc("awkward"), mc(ing), mc(to)));
    }
    out
}

/// The cards, laid out as JEI's brewing stand: the ingredient on top, the potion in, the potion out, blaze powder.
pub(crate) fn cards(cx: &Ctx<'_>, index: usize) -> Vec<Card> {
    // 26.3's brewing is data: `minecraft:brewing` recipe files, vanilla's and every content mod's, which the game
    // lists as recipes of that type. The table below is only for a game that lists none.
    let recipes = cx.host.recipes_of_type("minecraft:brewing");
    if !recipes.is_empty() {
        return recipes.iter().filter_map(|r| recipe_card(cx, index, &r.json)).collect();
    }
    table_cards(cx, index)
}

/// A brewing recipe file's ids: one (`"minecraft:water"`) or a list.
fn ids(v: &mod_api::serde_json::Value) -> Vec<String> {
    match v {
        mod_api::serde_json::Value::String(s) => vec![s.clone()],
        mod_api::serde_json::Value::Array(a) => a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    }
}

/// One card from a `minecraft:brewing` file: `input` {item, potion_contents: {potions}}, `reagent` {item}, `output`
/// {id, components, count}. The input slot steps through every item and potion it takes.
fn recipe_card(cx: &Ctx<'_>, index: usize, json: &mod_api::serde_json::Value) -> Option<Card> {
    let input = &json["input"];
    let potions = input.get("potion_contents").map(|c| ids(&c["potions"])).unwrap_or_default();
    let mut inputs: Vec<(ItemKey, String)> = Vec::new();
    for item in ids(&input["item"]) {
        let Some(k) = cx.key(&item) else { continue };
        if potions.is_empty() {
            inputs.push((k, String::new()));
        } else {
            inputs.extend(potions.iter().map(|p| (k, potion_json(p))));
        }
    }
    let reagents: Vec<ItemKey> = ids(&json["reagent"]["item"]).iter().filter_map(|i| cx.key(i)).collect();
    let output = &json["output"];
    let out = cx.key(output["id"].as_str()?)?;
    let out_components = output.get("components").filter(|c| c.as_object().is_some_and(|o| !o.is_empty())).map(|c| c.to_string()).unwrap_or_default();
    let count = output["count"].as_u64().unwrap_or(1).max(1) as u32;
    if inputs.is_empty() || reagents.is_empty() {
        return None;
    }
    let mut c = Card::new(index, [114.0, 61.0], "");
    c.slot([24.0, 3.0], Role::Input, reagents.iter().map(|k| (*k, 1)).collect());
    c.slot([1.0, 37.0], Role::Input, inputs.iter().map(|(k, _)| (*k, 1)).collect());
    if let Some(s) = c.slots.last_mut() {
        s.components = inputs.iter().map(|(_, c)| c.clone()).collect();
    }
    c.slot([81.0, 37.0], Role::Output, vec![(out, count)]);
    if let Some(s) = c.slots.last_mut() {
        s.components = vec![out_components];
    }
    if let Some(b) = cx.key("minecraft:blaze_powder") {
        c.slot([1.0, 3.0], Role::Other, vec![(b, 1)]);
    }
    c.arrow = Some([48.0, 37.0]);
    Some(c)
}

/// Vanilla's mixes from the table, for a game that lists no brewing recipes.
fn table_cards(cx: &Ctx<'_>, index: usize) -> Vec<Card> {
    let potions = cx.potions;
    let known = |p: &str| potions.iter().any(|q| q == p);
    let blaze = cx.key("minecraft:blaze_powder");
    let mut out = Vec::new();
    let card = |input: (ItemKey, String), ingredient: ItemKey, output: (ItemKey, String)| {
        let mut c = Card::new(index, [114.0, 61.0], "");
        c.slot([24.0, 3.0], Role::Input, vec![(ingredient, 1)]);
        c.slot([1.0, 37.0], Role::Input, vec![(input.0, 1)]);
        if let Some(s) = c.slots.last_mut() {
            s.components = vec![input.1];
        }
        c.slot([81.0, 37.0], Role::Output, vec![(output.0, 1)]);
        if let Some(s) = c.slots.last_mut() {
            s.components = vec![output.1];
        }
        if let Some(b) = blaze {
            c.slot([1.0, 3.0], Role::Other, vec![(b, 1)]);
        }
        c.arrow = Some([48.0, 37.0]);
        c
    };
    for (from, ing, to) in mixes() {
        let (Some(ingredient), true, true) = (cx.key(&ing), known(&from), known(&to)) else { continue };
        for container in CONTAINERS {
            let Some(item) = cx.key(container) else { continue };
            out.push(card((item, potion_json(&from)), ingredient, (item, potion_json(&to))));
        }
    }
    // The container mixes, for every potion: gunpowder makes it a splash potion, dragon's breath a lingering one.
    let pairs = [("minecraft:potion", "minecraft:gunpowder", "minecraft:splash_potion"), ("minecraft:splash_potion", "minecraft:dragon_breath", "minecraft:lingering_potion")];
    for (from, ing, to) in pairs {
        let (Some(from), Some(ing), Some(to)) = (cx.key(from), cx.key(ing), cx.key(to)) else { continue };
        for p in potions {
            out.push(card((from, potion_json(p)), ing, (to, potion_json(p))));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_mixes_give_mundane_from_water_and_the_potion_from_awkward() {
        let m = mixes();
        let has = |a: &str, b: &str, c: &str| m.iter().any(|(x, y, z)| x == a && y == b && z == c);
        assert!(has("minecraft:water", "minecraft:sugar", "minecraft:mundane"));
        assert!(has("minecraft:awkward", "minecraft:sugar", "minecraft:swiftness"));
        assert!(has("minecraft:water", "minecraft:nether_wart", "minecraft:awkward"));
        assert!(has("minecraft:strong_poison", "minecraft:fermented_spider_eye", "minecraft:strong_harming"));
        assert_eq!(m.len(), MIXES.len() + 2 * START.len());
    }
}
