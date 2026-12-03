//! Vanilla's recipe categories, laid out as JEI lays them out (`CraftingRecipeCategory`, `AbstractCookingCategory`,
//! `StoneCuttingRecipeCategory`, `SmithingRecipeCategory`), from the recipes in force as the fork's API gives them
//! (`Host::recipes_of_type`). Shaped recipes are read from their file so each ingredient keeps its cell.

use crate::view::{Card, Category, Role};
use mod_api::serde_json::Value;
use mod_api::*;
use std::collections::HashMap;

pub(crate) const CRAFTING: &str = "minecraft:crafting";

/// The built-in categories: (id, title key, icon, recipe types). Sunrise lists recipes by recipe type, as
/// vanilla's `RecipeManager` does: every `crafting_*` serializer is `minecraft:crafting`, every `smithing_*`
/// `minecraft:smithing`; a card tells them apart by its file's `type` ([`serializer`]).
pub(crate) const CATEGORIES: &[(&str, &str, &str, &[&str])] = &[
    (
        CRAFTING,
        "jei.category.crafting",
        "minecraft:crafting_table",
        &["minecraft:crafting"],
    ),
    ("minecraft:smelting", "jei.category.smelting", "minecraft:furnace", &["minecraft:smelting"]),
    ("minecraft:blasting", "jei.category.blasting", "minecraft:blast_furnace", &["minecraft:blasting"]),
    ("minecraft:smoking", "jei.category.smoking", "minecraft:smoker", &["minecraft:smoking"]),
    (
        "minecraft:campfire_cooking",
        "jei.category.campfire",
        "minecraft:campfire",
        &["minecraft:campfire_cooking"],
    ),
    ("minecraft:stonecutting", "jei.category.stonecutter", "minecraft:stonecutter", &["minecraft:stonecutting"]),
    (
        "minecraft:smithing",
        "jei.category.smithing",
        "minecraft:smithing_table",
        &["minecraft:smithing"],
    ),
    ("minecraft:fuel", "jei.category.fuel", "minecraft:furnace", &[]),
    ("minecraft:brewing", "jei.category.brewing", "minecraft:brewing_stand", &[]),
    ("minecraft:compostable", "jei.category.compostable", "minecraft:composter", &[]),
    ("minecraft:anvil", "jei.category.anvil", "minecraft:anvil", &[]),
];

/// More stations for a vanilla category: a campfire's soul twin, the crafter.
fn extra_catalysts(category: &str) -> &'static [&'static str] {
    match category {
        CRAFTING => &["minecraft:crafter"],
        "minecraft:campfire_cooking" => &["minecraft:soul_campfire"],
        "minecraft:anvil" => &["minecraft:chipped_anvil", "minecraft:damaged_anvil"],
        _ => &[],
    }
}

pub(crate) struct Ctx<'a> {
    pub host: &'a dyn Host,
    pub ids: &'a HashMap<String, ItemKey>,
    pub fuels: &'a [ItemKey],
    /// The registered potions' ids, in registry order (`ClientHost::potions`).
    pub potions: &'a [String],
}

impl Ctx<'_> {
    pub(crate) fn key(&self, id: &str) -> Option<ItemKey> {
        let id = if id.contains(':') { id.to_owned() } else { format!("minecraft:{id}") };
        self.ids.get(&id).copied()
    }
    /// An ingredient's items, as its display lists them.
    pub(crate) fn ingredient(&self, ing: &Ingredient) -> Vec<(ItemKey, u32)> {
        match ing.item_keys(self.host) {
            Ok(keys) => keys.iter().map(|k| (*k, 1)).collect(),
            Err(_) => ing.order.iter().filter_map(|id| self.key(id)).map(|k| (k, 1)).collect(),
        }
    }
    /// An ingredient from its file's JSON (an id, `#tag`, `{item}`, `{tag}` or a list of them).
    pub(crate) fn ingredient_json(&self, v: &Value) -> Vec<(ItemKey, u32)> {
        if v.is_null() {
            return Vec::new();
        }
        // NeoForge's sized ingredient: {"ingredient": .., "count": n}, and a plain count beside the item.
        let count = v.get("count").and_then(Value::as_u64).unwrap_or(1).max(1) as u32;
        let inner = v.get("ingredient").unwrap_or(v);
        match self.host.recipe_ingredient(&inner.to_string()) {
            Ok(Some(ing)) => self.ingredient(&ing).into_iter().map(|(k, _)| (k, count)).collect(),
            _ => Vec::new(),
        }
    }
    /// A result from its file's JSON (`{id, count}` or a bare id).
    pub(crate) fn result_json(&self, v: &Value) -> Vec<(ItemKey, u32)> {
        if let Some(id) = v.as_str() {
            return self.key(id).map(|k| vec![(k, 1)]).unwrap_or_default();
        }
        let id = v.get("id").or_else(|| v.get("item")).and_then(Value::as_str);
        let count = v.get("count").and_then(Value::as_u64).unwrap_or(1).max(1) as u32;
        id.and_then(|id| self.key(id)).map(|k| vec![(k, count)]).unwrap_or_default()
    }
    fn stack(&self, s: &ItemStack) -> Vec<(ItemKey, u32)> {
        vec![(s.item(), s.count())]
    }
}

pub(crate) fn categories(cx: &Ctx<'_>) -> Vec<Category> {
    CATEGORIES
        .iter()
        .map(|(id, title, icon, _)| {
            let mut catalysts: Vec<ItemKey> = cx.key(icon).into_iter().collect();
            catalysts.extend(extra_catalysts(id).iter().filter_map(|c| cx.key(c)));
            Category { id: (*id).to_owned(), title: (*title).to_owned(), icon: cx.key(icon), catalysts }
        })
        .collect()
}

/// Every vanilla card. `displays` gives a crafting recipe's recipe-book display id, when the server sent it.
pub(crate) fn cards(cx: &Ctx<'_>) -> Vec<Card> {
    let mut out = Vec::new();
    for (index, (category, _, _, kinds)) in CATEGORIES.iter().enumerate() {
        for kind in kinds.iter() {
            for recipe in cx.host.recipes_of_type(kind).iter() {
                if let Some(card) = card(cx, index, category, recipe) {
                    out.push(card);
                }
            }
        }
        if *category == "minecraft:fuel" {
            for fuel in cx.fuels {
                let ticks = cx.host.item_burn_time(*fuel).unwrap_or(0);
                let mut c = Card::new(index, [82.0, 36.0], "");
                c.slot([1.0, 18.0], Role::Input, vec![(*fuel, 1)]);
                c.texts.push(([24.0, 4.0], format!("\u{2}jei.tooltip.burn.ticks\u{3}{ticks}"), 0xFF80_8080));
                c.texts.push(([24.0, 14.0], format!("\u{2}jei.tooltip.burn.items\u{3}{:.1}", ticks as f32 / 200.0), 0xFF80_8080));
                out.push(c);
            }
        }
        if *category == "minecraft:brewing" {
            out.extend(crate::brewing::cards(cx, index));
        }
        if *category == "minecraft:compostable" {
            out.extend(compost_cards(cx, index));
        }
        if *category == "minecraft:anvil" {
            out.extend(anvil_cards(cx, index));
        }
    }
    out
}

/// Every item and its id, in id order (the index's map has none).
fn items_by_id<'a>(cx: &'a Ctx<'_>) -> Vec<(&'a str, ItemKey)> {
    let mut v: Vec<(&str, ItemKey)> = cx.ids.iter().map(|(id, k)| (id.as_str(), *k)).collect();
    v.sort_unstable_by(|a, b| a.0.cmp(b.0));
    v
}

/// JEI's Composting category (`CompostableRecipeCategory`): each item a composter takes, with its chance to raise the
/// level (`ComposterBlock.COMPOSTABLES`, `ItemsHost::item_compost_chance`).
fn compost_cards(cx: &Ctx<'_>, index: usize) -> Vec<Card> {
    let mut out = Vec::new();
    for (_, k) in items_by_id(cx) {
        let Some(chance) = cx.host.item_compost_chance(k).filter(|c| *c > 0.0) else { continue };
        let mut c = Card::new(index, [120.0, 18.0], "");
        c.slot([1.0, 1.0], Role::Input, vec![(k, 1)]);
        let pct = (chance * 100.0).round() as u32;
        c.texts.push(([24.0, 5.0], format!("\u{2}jei.tooltip.compostable\u{3}{pct}%"), 0xFF80_8080));
        out.push(c);
    }
    out
}

/// JEI's Anvil repairs (`AnvilRecipeMaker`): for every damageable item, a three-quarters damaged one with a repair
/// material comes out a quarter better, and two such items make one with both durabilities and a 5% bonus. The
/// materials are tested against the item's `repairable` component (`ItemResource::repairable`) among the
/// items of the repair-material tags and the common ingots, gems and the like.
fn anvil_cards(cx: &Ctx<'_>, index: usize) -> Vec<Card> {
    let items = items_by_id(cx);
    let mut materials: Vec<ItemKey> = Vec::new();
    for tag in ["repairs", "tool_materials", "repair"] {
        for k in crate::port_search::tag_items(cx.host, tag) {
            if !materials.contains(&k) {
                materials.push(k);
            }
        }
    }
    const COMMON: [&str; 12] =
        ["ingot", "gem", "leather", "diamond", "scute", "membrane", "planks", "cobblestone", "emerald", "quartz", "crystal", "plate"];
    for (id, k) in &items {
        let path = id.split(':').nth(1).unwrap_or(id);
        if COMMON.iter().any(|c| path.contains(c)) && !materials.contains(k) {
            materials.push(*k);
        }
    }
    let damage = |d: u32| format!("{{\"minecraft:damage\":{d}}}");
    let mut out = Vec::new();
    for (_, item) in &items {
        let Some(max) = cx.host.max_damage(*item).filter(|m| *m > 1) else { continue };
        let worn = ItemResource::of(&ItemStack::of(*item));
        let repairs: Vec<ItemKey> =
            materials.iter().copied().filter(|m| worn.repairable(cx.host, &ItemResource::of(&ItemStack::of(*m)))).collect();
        // The inputs three quarters damaged, as JEI draws them.
        let worn_damage = max * 3 / 4;
        // Damaged + material: one material repairs a quarter of the durability.
        if !repairs.is_empty() {
            let mut c = Card::new(index, [125.0, 18.0], "");
            c.slot([1.0, 1.0], Role::Input, vec![(*item, 1)]);
            if let Some(s) = c.slots.last_mut() {
                s.components = vec![damage(worn_damage)];
            }
            c.slot([50.0, 1.0], Role::Input, repairs.iter().map(|m| (*m, 1)).collect());
            c.slot([108.0, 1.0], Role::Output, vec![(*item, 1)]);
            if let Some(s) = c.slots.last_mut() {
                s.components = vec![damage(worn_damage.saturating_sub(max / 4))];
            }
            c.texts.push(([37.0, 5.0], "+".to_owned(), 0xFF80_8080));
            c.arrow = Some([73.0, 1.0]);
            out.push(c);
        }
        // Damaged + damaged of the same item: both durabilities plus 5% of the maximum.
        let mut c = Card::new(index, [125.0, 18.0], "");
        for x in [1.0, 50.0] {
            c.slot([x, 1.0], Role::Input, vec![(*item, 1)]);
            if let Some(s) = c.slots.last_mut() {
                s.components = vec![damage(worn_damage)];
            }
        }
        let left = (max.saturating_sub(worn_damage) * 2 + max / 20).min(max);
        c.slot([108.0, 1.0], Role::Output, vec![(*item, 1)]);
        if let Some(s) = c.slots.last_mut() {
            s.components = vec![damage(max - left)];
        }
        c.texts.push(([37.0, 5.0], "+".to_owned(), 0xFF80_8080));
        c.arrow = Some([73.0, 1.0]);
        out.push(c);
    }
    // Enchanted books on items (`AnvilRecipeMaker.getBookEnchantmentRecipes`): for every item an enchantment
    // supports, the item and the book at each level make the enchanted item; the book and the result step through
    // the levels together.
    if let Some(book) = cx.key("minecraft:enchanted_book") {
        let enchantments = cx.host.enchantments();
        for (_, item) in &items {
            if *item == book {
                continue;
            }
            for e in &enchantments {
                if e.max_level == 0 || !cx.host.enchantment_supports(&e.id, *item) {
                    continue;
                }
                let levels: Vec<u32> = (1..=e.max_level).collect();
                let id = mod_api::serde_json::Value::String(e.id.clone());
                let mut c = Card::new(index, [125.0, 18.0], "");
                c.slot([1.0, 1.0], Role::Input, vec![(*item, 1)]);
                c.slot([50.0, 1.0], Role::Input, levels.iter().map(|_| (book, 1)).collect());
                if let Some(s) = c.slots.last_mut() {
                    s.components = levels.iter().map(|l| crate::subtypes::book_json(&e.id, *l)).collect();
                }
                c.slot([108.0, 1.0], Role::Output, levels.iter().map(|_| (*item, 1)).collect());
                if let Some(s) = c.slots.last_mut() {
                    s.components = levels.iter().map(|l| format!("{{\"minecraft:enchantments\":{{{id}:{l}}}}}")).collect();
                }
                c.texts.push(([37.0, 5.0], "+".to_owned(), 0xFF80_8080));
                c.arrow = Some([73.0, 1.0]);
                out.push(c);
            }
        }
    }
    out
}

const STEP: f32 = 18.0;

/// The components a recipe file's `result` gives its stack, as compact JSON (`{"minecraft:custom_data":{..}}`).
pub(crate) fn result_components(json: &Value) -> Option<String> {
    json["result"].get("components").filter(|c| c.as_object().is_some_and(|o| !o.is_empty())).map(Value::to_string)
}

/// The recipe's serializer, its file's `type` (`minecraft:crafting_shaped`); `kind` is its recipe type.
pub(crate) fn serializer(r: &Recipe) -> &str {
    r.json["type"].as_str().unwrap_or(&r.kind)
}


fn card(cx: &Ctx<'_>, index: usize, category: &str, r: &Recipe) -> Option<Card> {
    let json = &*r.json;
    match category {
        CRAFTING => {
            let mut c = Card::new(index, [116.0, 54.0], &r.id);
            c.arrow = Some([61.0, 19.0]);
            c.transfer = true;
            let result = if r.results.is_empty() { cx.result_json(&json["result"]) } else { cx.stack(&r.results[0]) };
            if serializer(r) == "minecraft:crafting_shaped" {
                let pattern: Vec<&str> =
                    json["pattern"].as_array()?.iter().filter_map(Value::as_str).collect();
                let width = pattern.iter().map(|row| row.chars().count()).max().unwrap_or(0);
                let mut keys: HashMap<char, Vec<(ItemKey, u32)>> = HashMap::new();
                if let Some(map) = json["key"].as_object() {
                    for (k, v) in map {
                        if let Some(ch) = k.chars().next() {
                            keys.insert(ch, cx.ingredient_json(v));
                        }
                    }
                }
                let height = pattern.len();
                for (y, row) in pattern.iter().enumerate() {
                    for (x, ch) in row.chars().enumerate() {
                        let stacks = keys.get(&ch).cloned().unwrap_or_default();
                        let cell = y * width + x;
                        let at = grid_at(crafting_index(cell, width, height));
                        let slot = c.slot(at, Role::Input, stacks);
                        slot.cell = Some(cell as u32);
                    }
                }
            } else if serializer(r) == "minecraft:crafting_transmute" {
                c.shapeless = true;
                c.slot([1.0, 1.0], Role::Input, cx.ingredient_json(&json["input"])).cell = Some(0);
                c.slot([1.0 + STEP, 1.0], Role::Input, cx.ingredient_json(&json["material"])).cell = Some(1);
            } else if serializer(r) == "minecraft:crafting_shapeless" {
                c.shapeless = true;
                let list: Vec<Vec<(ItemKey, u32)>> = if r.ingredients.is_empty() {
                    json["ingredients"].as_array()?.iter().map(|v| cx.ingredient_json(v)).collect()
                } else {
                    r.ingredients.iter().map(|i| cx.ingredient(i)).collect()
                };
                let side = if list.len() <= 1 { 1 } else if list.len() <= 4 { 2 } else { 3 };
                for (i, stacks) in list.into_iter().enumerate().take(9) {
                    c.slot(grid_at(crafting_index(i, side, side)), Role::Input, stacks).cell = Some(i as u32);
                }
            } else {
                // A special recipe (map cloning, banner copying, the decorated pot...): no fixed grid to show.
                return None;
            }
            // JEI draws the whole 3x3 grid: the cells no ingredient fills are empty slots.
            let filled: Vec<[u32; 2]> =
                c.slots.iter().map(|s| [((s.at[0] - 1.0) / STEP) as u32, ((s.at[1] - 1.0) / STEP) as u32]).collect();
            for y in 0..3u32 {
                for x in 0..3u32 {
                    if !filled.contains(&[x, y]) {
                        c.slot([1.0 + x as f32 * STEP, 1.0 + y as f32 * STEP], Role::Input, Vec::new());
                    }
                }
            }
            let out = c.slot([95.0, 19.0], Role::Output, result);
            out.big = true;
            // A result with components (AE2's facade of one block) is drawn as itself, and R on that stack finds
            // this recipe only (its subtype, `api::register_subtype`).
            out.components = result_components(json).into_iter().collect();
            Some(c)
        }
        "minecraft:smelting" | "minecraft:blasting" | "minecraft:smoking" | "minecraft:campfire_cooking" => {
            let campfire = category == "minecraft:campfire_cooking";
            let mut c = Card::new(index, [82.0, if campfire { 44.0 } else { 54.0 }], &r.id);
            let input = r.ingredients.first().map(|i| cx.ingredient(i)).unwrap_or_else(|| cx.ingredient_json(&json["ingredient"]));
            let result = r.results.first().map(|s| cx.stack(s)).unwrap_or_else(|| cx.result_json(&json["result"]));
            c.slot([1.0, 1.0], Role::Input, input);
            if !campfire {
                c.slot([1.0, 37.0], Role::Other, cx.fuels.iter().map(|k| (*k, 1)).collect());
            }
            c.slot([61.0, 19.0], Role::Output, result);
            c.arrow = Some([24.0, 18.0]);
            let ticks = r.cooking_time.unwrap_or(200);
            // JEI's furnace card: the arrow fills from the left over the cooking time, the flame burns down from
            // the top over 300 ticks (the vanilla furnace's own sprites).
            use crate::api::{AnimStart, Animation};
            c.animations.push(Animation { sprite: "container/furnace/burn_progress".into(), uv: [0.0, 0.0, 24.0, 16.0], at: [24.0, 18.0], ticks_per_cycle: ticks.max(1) as u32, start: AnimStart::Left, inverted: false });
            if !campfire {
                c.animations.push(Animation { sprite: "container/furnace/lit_progress".into(), uv: [0.0, 0.0, 14.0, 14.0], at: [2.0, 20.0], ticks_per_cycle: 300, start: AnimStart::Top, inverted: true });
            }
            let xp = r.experience.unwrap_or(0.0);
            // JEI writes the experience over the arrow and the time under it.
            if xp > 0.0 {
                c.texts.push(([24.0, if campfire { 0.0 } else { 6.0 }], format!("{xp} XP"), 0xFF80_8080));
            }
            let secs = format!("{}s", ticks as f32 / 20.0);
            c.texts.push(([24.0, if campfire { 36.0 } else { 38.0 }], secs, 0xFF80_8080));
            Some(c)
        }
        "minecraft:stonecutting" => {
            let mut c = Card::new(index, [82.0, 34.0], &r.id);
            let (input, result) = match &r.rule {
                Some(RecipeRule::Stonecutting { input, result }) => (cx.ingredient(input), cx.stack(result)),
                _ => (cx.ingredient_json(&json["ingredient"]), cx.result_json(&json["result"])),
            };
            c.slot([1.0, 9.0], Role::Input, input);
            c.slot([61.0, 9.0], Role::Output, result);
            c.arrow = Some([25.0, 8.0]);
            Some(c)
        }
        "minecraft:smithing" => {
            let mut c = Card::new(index, [108.0, 18.0], &r.id);
            let base = cx.ingredient_json(&json["base"]);
            let addition = cx.ingredient_json(&json["addition"]);
            c.slot([1.0, 1.0], Role::Input, cx.ingredient_json(&json["template"]));
            if serializer(r) == "minecraft:smithing_trim" {
                // The result is the armour piece wearing the trim: the template's pattern in the material's colour.
                // Base, material and result cycle together, one pair a second, as JEI's trim category shows them.
                // 26.3 names the pattern; older data only has the template (`<pattern>_armor_trim_smithing_template`).
                let pattern = json["pattern"].as_str().map(qualify).or_else(|| {
                    json["template"].as_str().map(|t| qualify(t.trim_end_matches("_armor_trim_smithing_template")))
                }).unwrap_or_default();
                let n = base.len().max(addition.len());
                if n == 0 || pattern.is_empty() {
                    return None;
                }
                let pairs: Vec<((ItemKey, u32), (ItemKey, u32))> = (0..n).map(|i| (base[i % base.len().max(1)], addition[i % addition.len().max(1)])).collect();
                c.slot([19.0, 1.0], Role::Input, pairs.iter().map(|p| p.0).collect());
                c.slot([37.0, 1.0], Role::Input, pairs.iter().map(|p| p.1).collect());
                let out = c.slot([91.0, 1.0], Role::Output, pairs.iter().map(|p| (p.0.0, 1)).collect());
                out.components = pairs
                    .iter()
                    .map(|(_, (material, _))| trim_json(&pattern, &trim_material(material.id(cx.host).unwrap_or_default())))
                    .collect();
            } else {
                c.slot([19.0, 1.0], Role::Input, base);
                c.slot([37.0, 1.0], Role::Input, addition);
                c.slot([91.0, 1.0], Role::Output, cx.result_json(&json["result"]));
            }
            c.arrow = Some([61.0, 0.0]);
            Some(c)
        }
        _ => None,
    }
}

/// An id with its namespace (`bolt` is `minecraft:bolt`).
fn qualify(id: &str) -> String {
    if id.contains(':') { id.to_owned() } else { format!("minecraft:{id}") }
}

/// The trim material an addition item gives (`provides_trim_material`): vanilla's materials are named after their
/// item (`minecraft:iron_ingot` is `minecraft:iron`, `minecraft:lapis_lazuli` `minecraft:lapis`).
fn trim_material(item: &str) -> String {
    let (ns, path) = item.split_once(':').unwrap_or(("minecraft", item));
    let name = match path {
        "lapis_lazuli" => "lapis",
        p => p.trim_end_matches("_ingot").trim_end_matches("_shard").trim_end_matches("_brick"),
    };
    format!("{ns}:{name}")
}

/// The `minecraft:trim` component of a trimmed armour piece, as the result slot's components.
fn trim_json(pattern: &str, material: &str) -> String {
    mod_api::serde_json::json!({ "minecraft:trim": { "pattern": pattern, "material": material } }).to_string()
}

#[cfg(test)]
mod trim_tests {
    use super::*;

    #[test]
    fn trim_materials_are_named_after_their_items() {
        assert_eq!(trim_material("minecraft:iron_ingot"), "minecraft:iron");
        assert_eq!(trim_material("minecraft:lapis_lazuli"), "minecraft:lapis");
        assert_eq!(trim_material("minecraft:amethyst_shard"), "minecraft:amethyst");
        assert_eq!(trim_material("minecraft:resin_brick"), "minecraft:resin");
        assert_eq!(trim_material("minecraft:diamond"), "minecraft:diamond");
        assert_eq!(trim_json("minecraft:bolt", "minecraft:iron"), r#"{"minecraft:trim":{"material":"minecraft:iron","pattern":"minecraft:bolt"}}"#);
    }

    /// A crafting result's components (AE2's facade recipes) as its output slot's.
    #[test]
    fn crafting_result_components() {
        let json: Value = mod_api::serde_json::from_str(
            r#"{"result":{"id":"ae2:facade","count":4,"components":{"minecraft:custom_data":{"item":"minecraft:acacia_log"}}}}"#,
        )
        .unwrap();
        let c = result_components(&json).unwrap();
        assert_eq!(c, r#"{"minecraft:custom_data":{"item":"minecraft:acacia_log"}}"#);
        assert_eq!(crate::api::component_value(&c, "minecraft:custom_data").as_deref(), Some(r#"{"item":"minecraft:acacia_log"}"#));
        assert_eq!(result_components(&mod_api::serde_json::from_str(r#"{"result":{"id":"a:b"}}"#).unwrap()), None);
        assert_eq!(result_components(&mod_api::serde_json::from_str(r#"{"result":{"id":"a:b","components":{}}}"#).unwrap()), None);
    }
}

/// `CraftingGridHelper.getCraftingIndex`: where input `i` of a `width` x `height` recipe sits in the 3x3 grid. A
/// one-wide recipe takes the middle column, a one-tall one the middle row, a single input the centre; a 2x2 sits
/// top-left.
fn crafting_index(i: usize, width: usize, height: usize) -> usize {
    if width == 1 {
        if height == 3 || height == 2 { i * 3 + 1 } else { 4 }
    } else if height == 1 {
        i + 3
    } else if width == 2 {
        let mut index = i;
        if i > 1 {
            index += 1;
            if i > 3 {
                index += 1;
            }
        }
        index
    } else if height == 2 {
        i + 3
    } else {
        i
    }
}

/// A grid cell's slot position in the crafting card.
fn grid_at(index: usize) -> [f32; 2] {
    [1.0 + (index % 3) as f32 * STEP, 1.0 + (index / 3) as f32 * STEP]
}

#[cfg(test)]
mod crafting_grid_tests {
    use super::crafting_index;

    /// JEI's placements: a single input in the centre, a one-wide pattern in the middle column, a one-tall one in the
    /// middle row, a 2x2 top-left, a full grid as it is.
    #[test]
    fn inputs_sit_where_jei_puts_them() {
        assert_eq!(crafting_index(0, 1, 1), 4);
        assert_eq!([crafting_index(0, 1, 2), crafting_index(1, 1, 2)], [1, 4]);
        assert_eq!([0, 1, 2].map(|i| crafting_index(i, 3, 1)), [3, 4, 5]);
        assert_eq!([0, 1, 2, 3].map(|i| crafting_index(i, 2, 2)), [0, 1, 3, 4]);
        assert_eq!([0, 1, 2, 3, 4, 5].map(|i| crafting_index(i, 3, 2)), [3, 4, 5, 6, 7, 8]);
        assert_eq!(crafting_index(8, 3, 3), 8);
    }
}

pub use crate::legacy::vanilla::SimpleRecipeData;
