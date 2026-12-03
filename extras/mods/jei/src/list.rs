//! JEI's item list (`IngredientListOverlay`), drawn by JEI itself beside a container screen: the page row on top,
//! the grid of the search's matches, the search box at the bottom. The grid skips every cell an extra area covers
//! (`extra_areas::areas`: the game's own regions, AE2's upgrade and view cell columns...) and flows the items into
//! the cells left, as JEI's `IngredientGrid` does around `getGuiExtraAreas`; nothing is drawn under another mod's
//! panel.
//!
//! Clicks on an item show its recipes (right: its uses), Shift gives a stack; R, U and A act on the item under the
//! pointer; the wheel over the list turns its page. The search box takes the keyboard while it has focus.

use crate::extra_areas::Grid;
use crate::state::{Jei, Target, inside};
use mod_api::*;

const CELL: f32 = 18.0;
/// The page row's height above the grid, and the search box's below it.
const NAV: f32 = 20.0;
const SEARCH: f32 = 20.0;
const MARGIN: f32 = 4.0;

/// Where the list sits this frame: its whole rect, the grid and its usable cells, the page row's buttons and the search
/// box. None when there is no room beside the screen.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub rect: [f32; 4],
    pub grid: Grid,
    pub cells: Vec<usize>,
    pub prev: [f32; 4],
    pub next: [f32; 4],
    pub search: [f32; 4],
}

/// The list's layout right of `screen` on a GUI of size `gui`, around `areas`.
pub(crate) fn layout(screen: [f32; 4], gui: [f32; 2], areas: &[[f32; 4]]) -> Option<Layout> {
    let left = screen[0] + screen[2] + MARGIN;
    let width = gui[0] - MARGIN - left;
    let columns = (width / CELL).floor() as usize;
    let top = MARGIN + NAV;
    let bottom = gui[1] - MARGIN - SEARCH - 2.0;
    let rows = ((bottom - top) / CELL).floor() as usize;
    if columns == 0 || rows == 0 {
        return None;
    }
    let grid_w = columns as f32 * CELL;
    let x = (left + (width - grid_w) / 2.0).floor();
    let grid = Grid { origin: [x, top], columns, rows, cell: CELL };
    // Areas grown by 2 pixels: a panel's shadow or border (the effects panel's) never touches an item.
    let padded: Vec<[f32; 4]> = areas.iter().map(|a| [a[0] - 2.0, a[1] - 2.0, a[2] + 4.0, a[3] + 4.0]).collect();
    let cells = grid.open_cells(&padded);
    // The page row keeps clear of the areas too: "<" moves right past any that covers it.
    let mut prev_x = x;
    while let Some(a) = areas.iter().find(|&&a| crate::extra_areas::overlaps([prev_x, MARGIN, 13.0, 13.0], a)) {
        prev_x = (a[0] + a[2] + 1.0).ceil();
        if prev_x > x + grid_w - 40.0 {
            prev_x = x;
            break;
        }
    }
    Some(Layout {
        rect: [x, MARGIN, grid_w, gui[1] - 2.0 * MARGIN],
        grid,
        cells,
        prev: [prev_x, MARGIN, 13.0, 13.0],
        next: [x + grid_w - 13.0, MARGIN, 13.0, 13.0],
        // Room for the options button right of the box (`options::button_rect`).
        search: [x, gui[1] - MARGIN - SEARCH, grid_w - SEARCH - 2.0, SEARCH],
    })
}

/// The number of pages `count` items take in `per_page` cells (at least one).
pub(crate) fn pages(count: usize, per_page: usize) -> usize {
    if per_page == 0 { 1 } else { count.div_ceil(per_page).max(1) }
}

/// What one page of the list draws, worked out once per page, search, layout or list change (Java JEI's
/// `IngredientListBatchRenderer`): each frame only draws it. Its key is everything it is made from.
#[derive(Clone, Debug)]
pub(crate) struct PageCache {
    key: (([f32; 4], [f32; 2]), Vec<[f32; 4]>, usize, u64),
    layout: Layout,
    pages: usize,
    label: String,
    label_x: f32,
    /// "<" and ">" centred in their buttons.
    arrows_x: [f32; 2],
    /// Each shown item: its cell, where its icon goes, the item, its stack when it has components (parsed once
    /// here, not every frame), and its target.
    cells: Vec<([f32; 4], [f32; 2], ItemKey, Option<ItemStack>, Target)>,
    /// The cells of hidden items, drawn on red in edit mode (by `cells` index).
    hidden: Vec<usize>,
}

/// Draws the list for this frame and records its targets (items, buttons) for clicks, keys and tooltips.
/// `areas` are the screen's extra areas (`extra_areas::areas`), asked by the caller before JEI's state was locked.
pub(crate) fn draw(jei: &mut Jei, host: &dyn ClientHost, draw: &mut dyn DrawContext, screen: &ScreenView<'_>, areas: &[[f32; 4]], mouse: [f32; 2]) {
    let gui = draw.size();
    let fresh = jei.list_cache.as_ref().is_some_and(|c| {
        c.key.0 == (screen.rect, gui) && c.key.1 == areas && c.key.2 == jei.list_page && c.key.3 == jei.listed_gen
    });
    if !fresh {
        let Some(l) = layout(screen.rect, gui, areas) else {
            jei.list = None;
            jei.list_cache = None;
            return;
        };
        let per_page = l.cells.len();
        let pages = pages(jei.listed.len(), per_page);
        jei.list_page = jei.list_page.min(pages - 1);
        let start = jei.list_page * per_page;
        let cells = l
            .cells
            .iter()
            .zip(jei.listed.iter().skip(start))
            .map(|(slot, (item, components))| {
                let r = l.grid.cell_rect(*slot);
                let at = [r[0] + 1.0, r[1] + 1.0];
                if let Some(fluid) = crate::state::entry_fluid(components) {
                    (r, at, *item, None, Target::Fluid(fluid.to_owned(), 1000))
                } else if components.is_empty() {
                    (r, at, *item, None, Target::Stack(*item))
                } else {
                    (r, at, *item, crate::api::stack_with(*item, 1, components), Target::Sub(*item, components.clone()))
                }
            })
            .collect::<Vec<_>>();
        let hidden = if jei.edit_mode {
            jei.listed.iter().skip(start).take(cells.len()).enumerate().filter(|(_, (k, c))| crate::hidden::is_hidden(jei, *k, c)).map(|(i, _)| i).collect()
        } else {
            Vec::new()
        };
        let label = format!("{}/{}", jei.list_page + 1, pages);
        let tw = draw.text_width(&label);
        // Centred between the two buttons.
        let (from, to) = (l.prev[0] + l.prev[2], l.next[0]);
        let label_x = (from + (to - from - tw) / 2.0).floor();
        let arrow_x = |r: [f32; 4], a: &str| r[0] + ((r[2] - draw.text_width(a)) / 2.0).floor() + 0.5;
        let arrows_x = [arrow_x(l.prev, "<"), arrow_x(l.next, ">")];
        jei.list = Some(l.clone());
        jei.list_cache = Some(PageCache {
            key: ((screen.rect, gui), areas.to_vec(), jei.list_page, jei.listed_gen),
            layout: l,
            pages,
            label,
            label_x,
            arrows_x,
            cells,
            hidden,
        });
    }
    // Out of the state while it draws (the targets go into the state), back at the end.
    let Some(c) = jei.list_cache.take() else { return };
    if jei.list.is_none() {
        jei.list = Some(c.layout.clone());
    }
    let l = &c.layout;
    // The page row: "<", "page/pages", ">".
    for ((r, label, target), x) in [(l.prev, "<", Target::ListPrev), (l.next, ">", Target::ListNext)].into_iter().zip(c.arrows_x) {
        crate::window::button(draw, r, inside(r, mouse), c.pages > 1);
        draw.text(label, [x, r[1] + 3.0], 0xFFFF_FFFF, true);
        jei.targets.push((r, target));
    }
    draw.text(&c.label, [c.label_x, l.prev[1] + 3.0], 0xFFFF_FFFF, true);
    // The grid: this page's items.
    let t = std::time::Instant::now();
    for &i in &c.hidden {
        let at = c.cells[i].1;
        draw.fill([at[0] - 1.0, at[1] - 1.0, 18.0, 18.0], 0xC0C0_2020);
    }
    for (r, at, item, stack, target) in &c.cells {
        match (stack, target) {
            (_, Target::Fluid(fluid, _)) => draw.fluid(fluid, *at, 16.0),
            (None, _) => {
                draw.item(*item, *at, 16.0);
            }
            (Some(stack), _) => draw.gui_draw_item_with(stack, *at, None),
        }
        if inside(*r, mouse) {
            draw.fill([at[0], at[1], 16.0, 16.0], 0x80FF_FFFF);
        }
    }
    crate::perf::add(&crate::perf::ITEMS, t);
    jei.targets.extend(c.cells.iter().map(|(r, _, _, _, target)| (*r, target.clone())));
    // The search box.
    let s = l.search;
    draw.fill(s, if jei.search_focus { 0xFFFF_FFFF } else { 0xFFA0_A0A0 });
    draw.fill([s[0] + 1.0, s[1] + 1.0, s[2] - 2.0, s[3] - 2.0], 0xFF00_0000);
    let mut text = jei.search.clone();
    while !text.is_empty() && draw.text_width(&text) > s[2] - 10.0 {
        text.remove(0);
    }
    // A Ctrl+A selection: highlighted as vanilla's edit boxes do.
    if jei.search_all && jei.search_focus {
        let tw = draw.text_width(&text);
        draw.fill([s[0] + 3.0, s[1] + 5.0, tw + 2.0, 10.0], 0xFF00_00FF);
    } else if jei.search_focus && (jei.millis / 300) % 2 == 0 {
        text.push('_');
    }
    draw.text(&text, [s[0] + 4.0, s[1] + 6.0], 0xFFE0_E0E0, true);
    jei.targets.push((s, Target::ListSearch));
    let grid = [l.grid.origin[0], l.grid.origin[1], l.grid.columns as f32 * l.grid.cell, l.grid.rows as f32 * l.grid.cell];
    crate::options::draw(jei, host, draw, grid, s, mouse);
    jei.list_cache = Some(c);
}

/// A press at `at`: true when the list took it. Clicks on an item show its recipes (button 1: its uses; Shift:
/// a stack of it, as JEI's cheat mode gives); the page buttons turn the page; the search box takes focus, a right
/// click on it clears it. Any other press takes the focus away.
pub(crate) fn press(jei: &mut Jei, at: [f32; 2], button: i32, shift: bool, ctrl: bool) -> bool {
    let Some(l) = jei.list.clone() else {
        jei.search_focus = false;
        return false;
    };
    if !inside(l.rect, at) {
        jei.search_focus = false;
        return false;
    }
    let pages = pages(jei.listed.len(), l.cells.len());
    let target = jei.target_at(at);
    if let Some(t) = &target
        && crate::options::press(jei, t)
    {
        jei.search_focus = false;
        return true;
    }
    match target {
        Some(Target::ListPrev) => {
            jei.list_page = if jei.list_page == 0 { pages - 1 } else { jei.list_page - 1 };
        }
        Some(Target::ListNext) => {
            jei.list_page = (jei.list_page + 1) % pages;
        }
        Some(Target::ListSearch) => {
            jei.search_focus = true;
            if button == 1 && !jei.search.is_empty() {
                jei.set_search(String::new());
            }
            return true;
        }
        // An item acts on the release over it, as Java JEI's click does (`release`): the press is only held, and
        // both are JEI's, so the screen under the list never sees a press, a hold or a drag.
        // Edit mode: Ctrl-click hides the item or shows it again (Ctrl-Shift: every stack of it), as Java JEI's.
        Some(Target::Stack(item)) if jei.edit_mode && ctrl => {
            crate::hidden::toggle(jei, item, "", shift);
            jei.actions.push(crate::state::Action::SaveHidden);
            jei.actions.push(crate::state::Action::Panel);
        }
        Some(Target::Sub(item, components)) if jei.edit_mode && ctrl => {
            crate::hidden::toggle(jei, item, &components, shift);
            jei.actions.push(crate::state::Action::SaveHidden);
            jei.actions.push(crate::state::Action::Panel);
        }
        Some(t @ (Target::Stack(_) | Target::Sub(..) | Target::Fluid(..))) => {
            jei.list_press = Some((t, button, shift));
        }
        _ => {}
    }
    jei.search_focus = false;
    true
}

/// A release: when the press was on a list item and the pointer is still on that item, shows its recipes (button
/// 1: its uses; Shift: a stack of it). True when the press was the list's (the release is JEI's too).
/// The stack of the list item being pressed (dragged), for a ghost target (`ghost`); None for a fluid.
pub(crate) fn pressed_stack(jei: &Jei) -> Option<ItemStack> {
    match &jei.list_press.as_ref()?.0 {
        Target::Stack(k) => Some(ItemStack::of(*k)),
        Target::Sub(k, c) => crate::api::stack_with(*k, 1, c),
        _ => None,
    }
}

pub(crate) fn release(jei: &mut Jei, at: [f32; 2]) -> bool {
    let Some((pressed, button, shift)) = jei.list_press.take() else { return false };
    // A fluid: its recipes (button 1: its uses), when released over the same fluid.
    if let Target::Fluid(fluid, _) = &pressed {
        if matches!(jei.target_at(at), Some(Target::Fluid(f, _)) if f == *fluid) {
            jei.open(crate::view::Focus::Fluid(fluid.clone()), button == 1);
        }
        return true;
    }
    let key = |t: &Target| match t {
        Target::Stack(i) => Some((*i, String::new())),
        Target::Sub(i, c) => Some((*i, c.clone())),
        _ => None,
    };
    let Some((item, components)) = key(&pressed) else { return true };
    if jei.target_at(at).as_ref().and_then(key) != Some((item, components.clone())) {
        return true;
    }
    // Shift, or cheat mode (`options`): give it, a stack (cheat mode's right click: one).
    if shift || jei.cheat_mode {
        // `give` hands out the plain item only (a subtype would come out as the wrong stack).
        if components.is_empty() {
            let count = if jei.cheat_mode && !shift && button == 1 { 1 } else { 64 };
            jei.actions.push(crate::state::Action::Give(item, count));
        }
    } else {
        let focus = jei.focus_of(item, &components);
        jei.open(focus, button == 1);
    }
    true
}

/// The wheel over the list turns its page (up: the one before). True when it was over the list.
pub(crate) fn scroll(jei: &mut Jei, dy: f64, at: [f32; 2]) -> bool {
    let Some(l) = jei.list.as_ref() else { return false };
    if !inside(l.rect, at) || dy == 0.0 {
        return false;
    }
    let pages = pages(jei.listed.len(), l.cells.len());
    jei.list_page = if dy > 0.0 { (jei.list_page + pages - 1) % pages } else { (jei.list_page + 1) % pages };
    true
}

/// A key while the search box has focus: editing keys change the text, Escape and Enter leave the box. True: taken
/// (every key is, while the box has focus, so a letter never reaches the screen under it).
pub(crate) fn key(jei: &mut Jei, key: &str) -> bool {
    if !jei.search_focus {
        return false;
    }
    match key {
        "key.keyboard.escape" | "key.keyboard.enter" | "key.keyboard.keypad.enter" => jei.search_focus = false,
        "key.keyboard.backspace" => {
            let mut s = jei.search.clone();
            s.pop();
            jei.set_search(s);
        }
        _ => {}
    }
    true
}

/// A typed character while the search box has focus. True: taken.
pub(crate) fn typed(jei: &mut Jei, ch: char) -> bool {
    if !jei.search_focus {
        return false;
    }
    if !ch.is_control() && jei.search.chars().count() < 128 {
        let mut s = if std::mem::take(&mut jei.search_all) { String::new() } else { jei.search.clone() };
        s.push(ch);
        jei.set_search(s);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list fills the room right of the screen: whole cells, centred, the page row above and the search box below;
    /// a column an area covers takes no items.
    #[test]
    fn the_grid_fills_the_room_beside_the_screen_and_skips_areas() {
        let screen = [126.0, 20.0, 195.0, 220.0];
        let l = layout(screen, [448.0, 252.0], &[]).unwrap();
        assert_eq!(l.grid.columns, 6);
        assert_eq!(l.grid.rows, 11);
        assert_eq!(l.cells.len(), 66);
        assert!(l.grid.origin[0] >= screen[0] + screen[2]);
        assert_eq!(l.search[1] + l.search[3], 248.0);
        // AE2's view cell column over the grid's first column.
        let column = [l.grid.origin[0] - 2.0, 20.0, 20.0, 100.0];
        let skipped = layout(screen, [448.0, 252.0], &[column]).unwrap();
        assert!(skipped.cells.len() < 66);
        assert!(skipped.cells.iter().all(|&n| !crate::extra_areas::overlaps(skipped.grid.cell_rect(n), column)));
        // A panel reaching the page row pushes "<" right of it.
        let tall = [l.grid.origin[0] - 2.0, 2.0, 20.0, 100.0];
        let pushed = layout(screen, [448.0, 252.0], &[tall]).unwrap();
        assert!(!crate::extra_areas::overlaps(pushed.prev, tall));
        assert!(pushed.prev[0] < pushed.next[0]);
        assert_eq!(layout([0.0, 0.0, 440.0, 252.0], [448.0, 252.0], &[]), None);
    }

    #[test]
    fn pages_round_up() {
        assert_eq!([pages(0, 60), pages(60, 60), pages(61, 60), pages(5, 0)], [1, 1, 2, 1]);
    }
}
