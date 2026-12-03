use crate::legacy::registry::{IndexedRecipe, call_plugin};
use crate::vanilla::Ctx;
use crate::view::{Card, Category, Role, Well};
use crate::{CategoryIcon, RecipeCategory, RecipeIngredientRole, TypedIngredient};
use mod_api::DrawContext;
use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

/// The original category draws its own backgrounds and labels in the port's recipe window.
#[derive(Clone)]
pub(crate) struct PluginCard {
    category: Arc<dyn RecipeCategory>,
    entry: IndexedRecipe,
}

impl fmt::Debug for PluginCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginCard")
            .field("recipe_type", &self.entry.recipe_type)
            .field("recipe", &self.entry.recipe.id)
            .finish()
    }
}

impl PluginCard {
    pub(crate) fn draw(&self, draw: &mut dyn DrawContext, origin: [f32; 2], mouse: [f32; 2], ticks: i32) {
        call_plugin(self.entry.recipe_type.as_str(), "draw", || {
            self.category.draw(&self.entry.recipe, &self.entry.layout.slots, draw, origin, mouse, ticks);
        });
    }
}

pub(crate) fn add(cx: &Ctx<'_>, categories: &mut Vec<Category>, cards: &mut Vec<Card>) {
    let (registered, recipes_by_type, catalysts_by_type) = {
        let Ok(state) = crate::gui::client_state().lock() else { return };
        (
            state.registry.categories.clone(),
            state.registry.recipes_by_type.clone(),
            state.registry.catalysts_by_type.clone(),
        )
    };
    let mut seen: HashSet<(usize, String)> = cards.iter().map(|card| (card.category, card.recipe.clone())).collect();
    for category in &registered {
        let ty = category.recipe_type();
        let Some(recipes) = recipes_by_type.get(&ty) else { continue };
        let catalysts: Vec<_> = catalysts_by_type.get(&ty).into_iter().flatten().filter_map(|ingredient| {
            if let TypedIngredient::Item(stack) = ingredient { Some(stack.item()) } else { None }
        }).collect();
        let index = match categories.iter().position(|c| c.id == ty.as_str()) {
            Some(index) => {
                for catalyst in catalysts {
                    if !categories[index].catalysts.contains(&catalyst) {
                        categories[index].catalysts.push(catalyst);
                    }
                }
                index
            }
            None => {
                let icon = match category.icon() {
                    Some(CategoryIcon::Ingredient(TypedIngredient::Item(item))) => Some(item.item()),
                    _ => catalysts.first().copied(),
                };
                categories.push(Category {
                    id: ty.as_str().to_owned(),
                    title: cx.host.text_string(&category.title()),
                    icon,
                    catalysts,
                });
                categories.len() - 1
            }
        };
        for (ordinal, recipe) in recipes.iter().enumerate() {
            let id = recipe.recipe.id.clone().unwrap_or_else(|| format!("{}:{ordinal}", ty.as_str()));
            if !seen.insert((index, id.clone())) { continue }
            let mut card = Card::new(index, [category.width() as f32, category.height() as f32], &id);
            card.shapeless = recipe.layout.shapeless.is_some();
            for slot in &recipe.layout.slots {
                let at = [slot.x as f32, slot.y as f32];
                let role = match slot.role {
                    RecipeIngredientRole::Input => Role::Input,
                    RecipeIngredientRole::Output => Role::Output,
                    RecipeIngredientRole::Catalyst | RecipeIngredientRole::RenderOnly => Role::Other,
                };
                let mut items = Vec::new();
                for ingredient in &slot.ingredients {
                    match ingredient {
                        TypedIngredient::Item(stack) => items.push((stack.item(), stack.count())),
                        TypedIngredient::Fluid(stack) => card.wells.push(Well {
                            rect: [at[0], at[1], slot.width as f32, slot.height as f32],
                            role, fluid: ingredient.resource_id(cx.host), amount: stack.amount,
                            capacity: stack.amount.max(1), bare: !slot.draw_background, overlay: None,
                        }),
                        TypedIngredient::Custom(_) => {}
                    }
                }
                if !items.is_empty() || slot.ingredients.is_empty() {
                    card.slot(at, role, items);
                }
                if !slot.tooltip_lines.is_empty() {
                    card.hovers.push((
                        [at[0], at[1], slot.width as f32, slot.height as f32],
                        slot.tooltip_lines.iter().map(|line| cx.host.text_string(line)).collect(),
                    ));
                }
            }
            card.plugin = Some(PluginCard { category: category.clone(), entry: recipe.clone() });
            cards.push(card);
        }
    }
}

pub(crate) fn open_focus(host: &mut dyn mod_api::ClientHost, focus: &crate::Focus) -> bool {
    let uses = focus.role != RecipeIngredientRole::Output;
    let focus = match &focus.ingredient {
        TypedIngredient::Item(stack) => crate::view::Focus::Item(stack.item()),
        TypedIngredient::Fluid(_) => crate::view::Focus::Fluid(focus.ingredient.resource_id(host)),
        TypedIngredient::Custom(_) => return false,
    };
    let millis = crate::state::with(|state| {
        state.wants_index = true;
        state.millis
    });
    crate::ensure_index(host, millis);
    crate::state::with(|state| state.open(focus, uses))
}

pub(crate) fn open_categories(host: &mut dyn mod_api::ClientHost, types: &[crate::RecipeTypeId]) -> bool {
    let millis = crate::state::with(|state| {
        state.wants_index = true;
        state.millis
    });
    crate::ensure_index(host, millis);
    crate::state::with(|state| {
        let tabs: Vec<_> = types.iter().filter_map(|ty| {
            let index = state.categories.iter().position(|category| category.id == ty.as_str())?;
            let cards: Vec<_> = state.cards.iter().enumerate().filter_map(|(i, card)| {
                (card.category == index).then_some(i)
            }).collect();
            (!cards.is_empty()).then_some((index, cards))
        }).collect();
        let Some((first, _)) = tabs.first() else { return false };
        if !state.open(crate::view::Focus::Category(*first), false) {
            return false;
        }
        if let Some(window) = &mut state.window {
            window.tabs = tabs;
        }
        true
    })
}

pub(crate) fn sync_search() {
    static SHARED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    crate::state::with(|state| {
        let (Ok(mut shared), Ok(mut legacy)) = (SHARED.lock(), crate::gui::client_state().lock()) else {
            return;
        };
        if legacy.search_text != *shared {
            state.search.clone_from(&legacy.search_text);
            state.actions.push(crate::state::Action::Panel);
        }
        if state.search != *shared {
            shared.clone_from(&state.search);
            legacy.set_search_text(&shared);
        }
    });
}

#[derive(Clone)]
pub(crate) struct PluginTransfer {
    handler: Arc<dyn crate::RecipeTransferHandler>,
    card: PluginCard,
}

impl fmt::Debug for PluginTransfer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginTransfer").field("card", &self.card).finish()
    }
}

impl PluginCard {
    pub(crate) fn transfer_for(&self, menu: Option<&str>) -> Option<PluginTransfer> {
        let handlers = crate::gui::client_state().lock().ok()?.registry.transfer_handlers.clone();
        let handler = handlers.into_iter().find(|handler| {
            handler.menu_type() == menu && handler.recipe_type() == self.entry.recipe_type
        })?;
        Some(PluginTransfer { handler, card: self.clone() })
    }
}

impl PluginTransfer {
    pub(crate) fn run(&self, host: &mut dyn mod_api::ClientHost, max: bool) -> Result<(), crate::RecipeTransferError> {
        let entry = &self.card.entry;
        call_plugin(entry.recipe_type.as_str(), "transfer", || {
            self.handler.check_transfer(host, &entry.recipe, &entry.layout.slots)?;
            self.handler.transfer(host, &entry.recipe, &entry.layout.slots, max)
        })
        .unwrap_or(Err(crate::RecipeTransferError::Internal))
    }
}
