//! Ghost ingredients, as Java JEI's `IGhostIngredientHandler`: a mod lists the places on its screen that take an
//! item dragged from JEI's list (a filter slot, a pattern's input), and JEI hands the dropped stack to the mod. The
//! item is never taken from anywhere; the mod decides what dropping it means (it usually sends its own payload to
//! the server, which checks it).
//!
//! ```ignore
//! fn targets(_host: &dyn ClientHost, screen: &ScreenView<'_>) -> Vec<jei::ghost::Target> {
//!     // Each filter slot, by the screen's own layout; `id` comes back to `accept`.
//!     (0..9).map(|i| jei::ghost::Target { rect: [screen.rect[0] + 8.0 + i as f32 * 18.0, screen.rect[1] + 20.0, 16.0, 16.0], id: i }).collect()
//! }
//! fn accept(host: &mut dyn ClientHost, id: u32, stack: &ItemStack) { /* send the filter slot `id` and `stack` to the server */ }
//! jei::ghost::register("mymod:filter", targets, accept);
//! ```
//!
//! While an item from the list is dragged, JEI draws it under the pointer and outlines the targets; releasing it
//! over one calls `accept`.

use mod_api::*;
use std::sync::Mutex;

/// A place that takes a dropped item: its rectangle in GUI pixels, and the mod's own id for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub rect: [f32; 4],
    pub id: u32,
}

/// The places on `screen` that take a dragged item now.
pub type TargetsFn = fn(&dyn ClientHost, &ScreenView<'_>) -> Vec<Target>;
/// Called once when an item is dropped on target `id`.
pub type AcceptFn = fn(&mut dyn ClientHost, u32, &ItemStack);

static HANDLERS: Mutex<Vec<(String, TargetsFn, AcceptFn)>> = Mutex::new(Vec::new());

/// Registers the ghost targets of the screens of menu type `menu` (`ScreenView::menu`, such as `ae2:interface`),
/// or of a mod's own screen by its id (`ScreenView::mod_screen`). Registering the same pair again does nothing.
pub fn register(menu: &str, targets: TargetsFn, accept: AcceptFn) {
    let mut h = HANDLERS.lock().unwrap_or_else(|e| e.into_inner());
    if !h.iter().any(|(m, t, a)| m == menu && std::ptr::fn_addr_eq(*t, targets) && std::ptr::fn_addr_eq(*a, accept)) {
        h.push((menu.to_owned(), targets, accept));
    }
}

/// The targets on `screen`, each with the function that takes a drop on it.
pub(crate) fn targets(host: &dyn ClientHost, screen: &ScreenView<'_>) -> Vec<(Target, AcceptFn)> {
    let handlers: Vec<(TargetsFn, AcceptFn)> = {
        let h = HANDLERS.lock().unwrap_or_else(|e| e.into_inner());
        if h.is_empty() {
            return Vec::new();
        }
        h.iter()
            .filter(|(m, _, _)| screen.menu == Some(m.as_str()) || screen.mod_screen == Some(m.as_str()))
            .map(|(_, t, a)| (*t, *a))
            .collect()
    };
    let mut out = Vec::new();
    for (t, a) in handlers {
        out.extend(t(host, screen).into_iter().filter(|g| g.rect.iter().all(|v| v.is_finite())).map(|g| (g, a)));
    }
    out
}

/// The target under `at`, if any.
pub(crate) fn target_at(targets: &[(Target, AcceptFn)], at: [f32; 2]) -> Option<(Target, AcceptFn)> {
    targets.iter().rev().find(|(g, _)| crate::state::inside(g.rect, at)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &mut dyn ClientHost, _: u32, _: &ItemStack) {}

    #[test]
    fn the_last_target_under_the_pointer_takes_the_drop() {
        let t = |x: f32, id: u32| (Target { rect: [x, 0.0, 16.0, 16.0], id }, none as AcceptFn);
        let list = [t(0.0, 1), t(8.0, 2), t(40.0, 3)];
        assert_eq!(target_at(&list, [10.0, 5.0]).map(|(g, _)| g.id), Some(2));
        assert_eq!(target_at(&list, [2.0, 5.0]).map(|(g, _)| g.id), Some(1));
        assert!(target_at(&list, [30.0, 5.0]).is_none());
    }
}
