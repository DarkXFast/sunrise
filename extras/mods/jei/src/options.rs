//! JEI's options (Java JEI's config screen, the wrench beside the search box): a button right of the list's search
//! box opens a panel over the list with the options as toggles. Kept in `config/jei/options.txt`, `name=true|false`
//! a line.
//!
//! - Cheat mode: a click on a list item gives it (left: a stack, right: one) instead of showing its recipes, as Java
//!   JEI's cheat mode does; Shift-click still gives a stack either way.
//! - Edit mode: hidden items are listed on red and Ctrl-click hides or shows one (`hidden`, `/jei edit`).
//! - Bookmarks: show the bookmark bar.
//! - Item list: show JEI's item list (Ctrl+O toggles it, as Java JEI's overlay toggle).

use crate::state::{Jei, Target, inside};
use mod_api::*;

const FILE: &str = "jei/options.txt";
const ROW: f32 = 14.0;

/// The options, in the panel's order: (name in the file, translation key, English).
pub(crate) const OPTIONS: [(&str, &str, &str); 4] = [
    ("cheat_mode", "jei.config.cheat", "Cheat mode: a click gives the item"),
    ("edit_mode", "jei.config.edit", "Edit mode: Ctrl-click hides an item"),
    ("bookmarks", "jei.config.bookmarks", "Show bookmarks"),
    ("item_list", "jei.config.list", "Show the item list (Ctrl+O)"),
];

/// The value of option `i` in `jei`.
pub(crate) fn get(jei: &Jei, i: usize) -> bool {
    match i {
        0 => jei.cheat_mode,
        1 => jei.edit_mode,
        2 => !jei.hide_bookmarks,
        _ => !jei.hide_list,
    }
}

fn set(jei: &mut Jei, i: usize, on: bool) {
    match i {
        0 => jei.cheat_mode = on,
        1 => jei.edit_mode = on,
        2 => jei.hide_bookmarks = !on,
        _ => jei.hide_list = !on,
    }
}

/// Reads the file once per game.
pub(crate) fn load(jei: &mut Jei, host: &dyn Host) {
    if jei.options_loaded {
        return;
    }
    jei.options_loaded = true;
    let Ok(bytes) = std::fs::read(host.config_dir().join(FILE)) else { return };
    for line in String::from_utf8_lossy(&bytes).lines() {
        let Some((name, value)) = line.trim().split_once('=') else { continue };
        if let Some(i) = OPTIONS.iter().position(|(n, _, _)| *n == name.trim()) {
            set(jei, i, value.trim() == "true");
        }
    }
}

pub(crate) fn save(jei: &Jei, host: &dyn Host) {
    let text: String = OPTIONS.iter().enumerate().map(|(i, (n, _, _))| format!("{n}={}\n", get(jei, i))).collect();
    let path = host.config_dir().join(FILE);
    if let Err(e) = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, text.as_bytes())) {
        eprintln!("[jei] options not saved: {e:?}");
    }
}

/// The options button's rect: right of the search box (`search` is the box as the layout gives it).
pub(crate) fn button_rect(search: [f32; 4]) -> [f32; 4] {
    [search[0] + search[2] + 2.0, search[1], search[3], search[3]]
}

/// Draws the button and, when open, the panel over the list's grid; records their targets.
pub(crate) fn draw(jei: &mut Jei, host: &dyn ClientHost, draw: &mut dyn DrawContext, grid: [f32; 4], search: [f32; 4], mouse: [f32; 2]) {
    let b = button_rect(search);
    crate::window::button(draw, b, inside(b, mouse), true);
    // A wrench drawn as three bars, the "settings" look of a small button.
    for i in 0..3 {
        draw.fill([b[0] + 5.0, b[1] + 6.0 + i as f32 * 4.0, b[2] - 10.0, 2.0], if jei.options_open { 0xFFFF_FFA0 } else { 0xFFE0_E0E0 });
    }
    jei.targets.push((b, Target::ListOptions));
    if !jei.options_open {
        return;
    }
    let title = crate::tr(host, "jei.config.title", "JEI Options");
    // Each label wrapped to the panel's width (a narrow list on a big GUI scale cut them), one row per line.
    let text_w = grid[2] - 20.0;
    let labels: Vec<Vec<String>> =
        OPTIONS.iter().map(|(_, key, english)| wrap(draw, &crate::tr(host, key, english), text_w)).collect();
    let h = 18.0 + labels.iter().map(|l| l.len() as f32 * 10.0 + ROW - 10.0).sum::<f32>() + 4.0;
    let panel = [grid[0], grid[1], grid[2], h];
    draw.fill(panel, 0xF010_1010);
    draw.fill([panel[0], panel[1], panel[2], 1.0], 0xFF80_8080);
    draw.fill([panel[0], panel[1] + h - 1.0, panel[2], 1.0], 0xFF80_8080);
    draw.text(&title, [panel[0] + 4.0, panel[1] + 4.0], 0xFFFF_FFFF, true);
    // The panel takes the clicks over it (nothing under it is a target while it is open).
    jei.targets.retain(|(r, t)| !matches!(t, Target::Stack(_) | Target::Sub(..) | Target::Fluid(..)) || !crate::extra_areas::overlaps(*r, panel));
    let mut y = panel[1] + 18.0;
    for (i, lines) in labels.iter().enumerate() {
        let height = lines.len() as f32 * 10.0 + ROW - 10.0;
        let row = [panel[0] + 2.0, y - 1.0, panel[2] - 4.0, height - 1.0];
        if inside(row, mouse) {
            draw.fill(row, 0x40FF_FFFF);
        }
        // A check box: a frame, filled when the option is on.
        draw.fill([row[0] + 2.0, y + 1.0, 9.0, 9.0], 0xFFA0_A0A0);
        draw.fill([row[0] + 3.0, y + 2.0, 7.0, 7.0], if get(jei, i) { 0xFF40_C040 } else { 0xFF20_2020 });
        for (n, line) in lines.iter().enumerate() {
            draw.text(line, [row[0] + 14.0, y + 2.0 + n as f32 * 10.0], 0xFFE0_E0E0, false);
        }
        jei.targets.push((row, Target::ListOption(i)));
        y += height;
    }
}

/// `text` in lines no wider than `width`, broken at spaces (a word wider than the line is cut).
fn wrap(draw: &mut dyn DrawContext, text: &str, width: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let candidate = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
        if draw.text_width(&candidate) <= width || line.is_empty() {
            line = candidate;
        } else {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    for l in &mut lines {
        while l.chars().count() > 1 && draw.text_width(l) > width {
            l.pop();
        }
    }
    lines
}

/// A press on the button or an option row: true when taken.
pub(crate) fn press(jei: &mut Jei, target: &Target) -> bool {
    match target {
        Target::ListOptions => {
            jei.options_open = !jei.options_open;
            true
        }
        Target::ListOption(i) => {
            let on = !get(jei, *i);
            set(jei, *i, on);
            jei.actions.push(crate::state::Action::SaveOptions);
            // Edit mode lists hidden items again (or takes them away).
            jei.actions.push(crate::state::Action::Panel);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_option_toggles_its_own_setting() {
        let mut j = Jei::default();
        assert!(!get(&j, 0) && !get(&j, 1) && get(&j, 2) && get(&j, 3));
        for i in 0..OPTIONS.len() {
            let before = get(&j, i);
            assert!(press(&mut j, &Target::ListOption(i)));
            assert_eq!(get(&j, i), !before);
        }
        assert!(j.cheat_mode && j.edit_mode && j.hide_bookmarks && j.hide_list);
        assert!(press(&mut j, &Target::ListOptions) && j.options_open);
    }
}
