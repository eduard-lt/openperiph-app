//! Button mapping (DESIGN.md › Buttons): a section whose choices all name
//! a category ("Keyboard › Ctrl") is a set of remappable buttons. The page
//! shows the buttons around a mouse; click one, then pick its action from
//! category tabs, as in the vendors' own apps. Nothing here knows a vendor:
//! the categories come from the options themselves.

use openperiph_ipc::{SettingKind, SettingState};
use slint::{ModelRc, SharedString, VecModel};

use crate::model::{self, RowState};
use crate::{ButtonData, PickCategory, PickItem, SectionData, SettingData};

/// Between a category and an action in an option.
pub const SEP: &str = " › ";

/// A setting's options, if it is a categorised choice.
fn categorised(st: &SettingState) -> Option<&[String]> {
    match &st.setting.kind {
        SettingKind::Choice(o) if o.len() > 1 && o.iter().all(|o| o.contains(SEP)) => Some(o),
        _ => None,
    }
}

/// The categories of `options`, in the order they first appear, and each
/// option's (category, name).
pub fn split(options: &[String]) -> (Vec<String>, Vec<(usize, String)>) {
    let mut cats: Vec<String> = Vec::new();
    let mut items = Vec::new();
    for o in options {
        let (c, name) = o.split_once(SEP).unwrap_or(("", o.as_str()));
        let ci = match cats.iter().position(|x| x == c) {
            Some(i) => i,
            None => {
                cats.push(c.to_owned());
                cats.len() - 1
            }
        };
        items.push((ci, name.to_owned()));
    }
    (cats, items)
}

/// Fill the section's button map from `items` (its shown settings), if
/// three or more of them are categorised choices with the same options.
/// Returns the settings left for ordinary rows.
pub fn take<'a>(
    device: &str,
    items: Vec<&'a SettingState>,
    enabled: bool,
    rs: &RowState,
    out: &mut SectionData,
) -> Vec<&'a SettingState> {
    let mapped: Vec<&SettingState> = items
        .iter()
        .copied()
        .filter(|s| categorised(s).is_some())
        .collect();
    let Some(first) = mapped.first().and_then(|s| categorised(s)) else {
        return items;
    };
    if mapped.len() < 3 || mapped.iter().any(|s| categorised(s) != Some(first)) {
        return items;
    }
    let (cats, names) = split(first);
    let mut pos = vec![0i32; cats.len()];
    let mut widest = vec![0usize; cats.len()];
    for (c, name) in &names {
        widest[*c] = widest[*c].max(name.chars().count());
    }
    let picks: Vec<PickItem> = names
        .iter()
        .enumerate()
        .map(|(i, (c, name))| {
            let p = PickItem {
                label: ss(name),
                index: i as i32,
                category: *c as i32,
                pos: pos[*c],
            };
            pos[*c] += 1;
            p
        })
        .collect();
    let buttons: Vec<ButtonData> = mapped
        .iter()
        .map(|s| {
            let row: SettingData = model::setting_data(device, s, enabled, rs);
            let (category, action) = match usize::try_from(row.selected)
                .ok()
                .and_then(|i| names.get(i))
            {
                Some((c, n)) => (*c as i32, n.clone()),
                None => (0, "–".to_owned()),
            };
            ButtonData {
                row,
                action: ss(action),
                category,
            }
        })
        .collect();
    out.buttons = ModelRc::new(VecModel::from(buttons));
    out.categories = ModelRc::new(VecModel::from(
        cats.iter()
            .zip(pos.iter().zip(&widest))
            .map(|(c, (n, w))| PickCategory {
                name: ss(c),
                count: *n,
                narrow: *w <= 12,
            })
            .collect::<Vec<_>>(),
    ));
    out.picks = ModelRc::new(VecModel::from(picks));
    items
        .into_iter()
        .filter(|s| categorised(s).is_none())
        .collect()
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_in_first_order() {
        let o: Vec<String> = [
            "Mouse › Left",
            "Keyboard › A",
            "Mouse › Right",
            "Other › Off",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let (cats, items) = split(&o);
        assert_eq!(cats, ["Mouse", "Keyboard", "Other"]);
        assert_eq!(items[2], (0, "Right".to_owned()));
        assert_eq!(items[3], (2, "Off".to_owned()));
    }
}
