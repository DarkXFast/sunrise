//! Hiding ingredients, as Java JEI's edit mode does (`IngredientBlacklist`, `config/jei/blacklist.cfg`): `/jei edit`
//! turns edit mode on and off; in it the list shows hidden items too, on a red background, and Ctrl-click hides an
//! item (or shows it again), Ctrl-Shift-click every stack of that item whatever its components. Out of edit mode
//! hidden items are not listed. Kept in `config/jei/hidden.txt`: one id a line, then a space and the stack's
//! components as JSON, or `*` for every stack of the item.

use crate::state::Jei;
use mod_api::*;

const FILE: &str = "jei/hidden.txt";

/// Reads the file once the item index has the ids.
pub(crate) fn load(jei: &mut Jei, host: &dyn Host) {
    if jei.hidden_loaded || jei.ids.is_empty() {
        return;
    }
    jei.hidden_loaded = true;
    let Ok(bytes) = std::fs::read(host.config_dir().join(FILE)) else { return };
    jei.hidden = String::from_utf8_lossy(&bytes).lines().filter_map(|l| parse(jei, l)).collect();
}

fn parse(jei: &Jei, line: &str) -> Option<(ItemKey, Option<String>)> {
    let line = line.trim();
    let (id, rest) = line.split_once(' ').unwrap_or((line, ""));
    let key = *jei.ids.get(id)?;
    let rest = rest.trim();
    Some((key, if rest == "*" { None } else { Some(rest.to_owned()) }))
}

pub(crate) fn save(jei: &Jei, host: &dyn Host) {
    let text: String = jei
        .hidden
        .iter()
        .filter_map(|(k, c)| Some(format!("{} {}\n", k.id(host)?, c.as_deref().unwrap_or("*"))))
        .map(|l| l.replace(" \n", "\n"))
        .collect();
    let path = host.config_dir().join(FILE);
    if let Err(e) = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, text.as_bytes())) {
        eprintln!("[jei] hidden ingredients not saved: {e:?}");
    }
}

/// Whether a list entry (item, components as JSON) is hidden.
pub(crate) fn is_hidden(jei: &Jei, item: ItemKey, components: &str) -> bool {
    jei.hidden.iter().any(|(k, c)| *k == item && c.as_deref().is_none_or(|c| c == components))
}

/// Ctrl-click in edit mode: hides the entry (`all`: every stack of the item), or shows it again when it was hidden.
pub(crate) fn toggle(jei: &mut Jei, item: ItemKey, components: &str, all: bool) {
    if is_hidden(jei, item, components) {
        jei.hidden.retain(|(k, c)| !(*k == item && c.as_deref().is_none_or(|c| all || c == components)));
    } else {
        jei.hidden.push((item, if all { None } else { Some(components.to_owned()) }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stack_or_every_stack_of_an_item_hides_and_shows_again() {
        let mut j = Jei::default();
        let k = mod_api::__private::parts_installation::item_key(7);
        toggle(&mut j, k, "", false);
        assert!(is_hidden(&j, k, ""));
        assert!(!is_hidden(&j, k, "{\"a\":1}"));
        toggle(&mut j, k, "", false);
        assert!(!is_hidden(&j, k, ""));
        toggle(&mut j, k, "{\"a\":1}", true);
        assert!(is_hidden(&j, k, "") && is_hidden(&j, k, "{\"b\":2}"));
        toggle(&mut j, k, "", true);
        assert!(j.hidden.is_empty());
    }
}
