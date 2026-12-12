//! The device page's tabs (Razer-style): sections grouped by what they are
//! about, so a device with many settings shows a few at a time. Narrow
//! windows show every section in one list instead (main.slint). In a wide
//! window each tab's sections go into two columns, balanced by height.

use slint::{Model, SharedString};

use crate::SectionData;

/// Tabs in the order they show. The first one present opens by default.
pub const ORDER: [&str; 7] = [
    "Performance",
    "Buttons",
    "Lighting",
    "Audio",
    "Power",
    "Settings",
    "Profiles",
];

/// Fewer distinct groups than this: no tabs, one list.
const MIN_TABS: usize = 3;

/// The tab a section belongs to, from its title.
pub fn tab_of(title: &str) -> &'static str {
    let t = title.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&["profile"]) {
        "Profiles"
    } else if has(&["light", "rgb", "colour", "color", "zone"]) {
        "Lighting"
    } else if has(&["button", "hypershift", "keymap", "mapping", "macro", "key"]) {
        "Buttons"
    } else if has(&[
        "sensor",
        "dpi",
        "scroll",
        "wheel",
        "polling",
        "performance",
        "sensitivity",
        "pointer",
    ]) {
        "Performance"
    } else if has(&[
        "audio", "sound", "mic", "sidetone", "equal", "chat", "volume",
    ]) {
        "Audio"
    } else if has(&["power", "battery", "sleep"]) {
        "Power"
    } else {
        "Settings"
    }
}

/// A rough height, for balancing two columns.
fn weight(s: &SectionData) -> usize {
    3 + s.rows.row_count() * 2 + s.more.row_count().min(1) * 2 + s.zones.row_count() * 2
}

/// Give every section its tab and column. Returns the tabs to show (empty:
/// one list). `profile`: the app's Profile group shows, under "Profiles".
pub fn arrange(sections: &mut [SectionData], profile: bool) -> Vec<SharedString> {
    let mut present: Vec<&'static str> = sections.iter().map(|s| tab_of(&s.title)).collect();
    if profile {
        present.push("Profiles");
    }
    let tabs: Vec<&'static str> = ORDER
        .iter()
        .copied()
        .filter(|t| present.contains(t))
        .collect();
    let tabbed = tabs.len() >= MIN_TABS;
    // Two columns per tab (or over the whole list), the next section to
    // the shorter one.
    let mut heights: std::collections::HashMap<&str, [usize; 2]> = Default::default();
    for s in sections.iter_mut() {
        let tab = if tabbed { tab_of(&s.title) } else { "" };
        let h = heights.entry(tab).or_default();
        let col = if h[1] < h[0] { 1 } else { 0 };
        s.first_tab = h[0] == 0 && h[1] == 0;
        s.first_col = h[col] == 0;
        h[col] += weight(s);
        s.tab = tab.into();
        s.col = col as i32;
    }
    if tabbed {
        // "About this device" gets its own tab at the end.
        tabs.into_iter()
            .chain(std::iter::once("About"))
            .map(SharedString::from)
            .collect()
    } else {
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sec(title: &str) -> SectionData {
        SectionData {
            title: title.into(),
            ..Default::default()
        }
    }

    #[test]
    fn titles_fall_into_tabs() {
        assert_eq!(tab_of("Sensor"), "Performance");
        assert_eq!(tab_of("On-board profiles"), "Profiles");
        assert_eq!(tab_of("Buttons (Hypershift)"), "Buttons");
        assert_eq!(tab_of("Lighting"), "Lighting");
        assert_eq!(tab_of("Power"), "Power");
        assert_eq!(tab_of("Audio"), "Audio");
        assert_eq!(tab_of("Display"), "Settings");
    }

    #[test]
    fn few_groups_mean_no_tabs() {
        let mut s = vec![sec("Audio"), sec("Power")];
        assert!(arrange(&mut s, false).is_empty());
        assert_eq!(s[0].tab, "");
    }

    #[test]
    fn razer_like_device_gets_tabs_in_order() {
        let mut s = vec![
            sec("On-board profiles"),
            sec("Sensor"),
            sec("Buttons"),
            sec("Power"),
            sec("Lighting"),
        ];
        let tabs = arrange(&mut s, true);
        let tabs: Vec<&str> = tabs.iter().map(|t| t.as_str()).collect();
        assert_eq!(
            tabs,
            [
                "Performance",
                "Buttons",
                "Lighting",
                "Power",
                "Profiles",
                "About"
            ]
        );
        assert_eq!(s[1].tab, "Performance");
        assert_eq!(s[1].col, 0);
        assert!(s[1].first_tab && s[1].first_col);
    }
}
