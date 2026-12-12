//! On-board button mapping: what each button does, in the Standard layer and
//! the Hypershift layer (a second set of functions while the Hypershift
//! button is held).
//!
//! Mappings live in the mouse's on-board profiles. `02/0C` writes one
//! record, `02/8E` reads a page of them:
//!
//! ```text
//! write: <profile> <button> <layer> <function> <size> <data…>
//!        (a disabled button is just <profile> <button> <layer>)
//! read:  <profile> <layer> <offset> → the same header, then records
//!        <button> <function> <size> <data…>, at least 8 bytes apart,
//!        at most 9 per page
//! ```
//!
//! Layer 0 is Standard, 1 Hypershift. Layout from Rz3's protocol notes
//! (MIT, measured on a Basilisk V3 Pro 35K); button ids and function
//! codes checked against what Synapse stored on a Basilisk V3 Pro (00ab).

/// A button the mouse lets us map: its id in mapping records, the setting
/// ids for both layers, and its name.
pub struct Button {
    pub id: u8,
    /// `None` = not mappable in the Standard layer (left click: remapping
    /// it would leave no way to click the UI to undo it).
    pub standard: Option<&'static str>,
    pub hypershift: &'static str,
    pub label: &'static str,
}

/// The Basilisk V3 Pro's buttons, in the order Synapse lists them.
pub const BASILISK_V3_PRO_BUTTONS: &[Button] = &[
    Button {
        id: 0x01,
        standard: None,
        hypershift: "hs_left",
        label: "Left click",
    },
    Button {
        id: 0x02,
        standard: Some("btn_right"),
        hypershift: "hs_right",
        label: "Right click",
    },
    Button {
        id: 0x03,
        standard: Some("btn_wheel"),
        hypershift: "hs_wheel",
        label: "Scroll click",
    },
    Button {
        id: 0x09,
        standard: Some("btn_scroll_up"),
        hypershift: "hs_scroll_up",
        label: "Scroll up",
    },
    Button {
        id: 0x0A,
        standard: Some("btn_scroll_down"),
        hypershift: "hs_scroll_down",
        label: "Scroll down",
    },
    Button {
        id: 0x34,
        standard: Some("btn_tilt_left"),
        hypershift: "hs_tilt_left",
        label: "Wheel tilt left",
    },
    Button {
        id: 0x35,
        standard: Some("btn_tilt_right"),
        hypershift: "hs_tilt_right",
        label: "Wheel tilt right",
    },
    Button {
        id: 0x04,
        standard: Some("btn_back"),
        hypershift: "hs_back",
        label: "Mouse button 4",
    },
    Button {
        id: 0x05,
        standard: Some("btn_forward"),
        hypershift: "hs_forward",
        label: "Mouse button 5",
    },
    Button {
        id: 0x0F,
        standard: Some("btn_clutch"),
        hypershift: "hs_clutch",
        label: "Sensitivity clutch",
    },
    Button {
        id: 0x6A,
        standard: Some("btn_scroll_mode"),
        hypershift: "hs_scroll_mode",
        label: "Scroll mode button",
    },
    Button {
        id: 0x60,
        standard: Some("btn_dpi"),
        hypershift: "hs_dpi",
        label: "DPI button",
    },
    Button {
        id: 0x0E,
        standard: Some("btn_profile"),
        hypershift: "hs_profile",
        label: "Profile button",
    },
];

/// Function codes of a mapping record.
const F_MOUSE: u8 = 0x01;
const F_KEY: u8 = 0x02;
const F_DPI: u8 = 0x06;
const F_PROFILE: u8 = 0x07;
const F_MEDIA: u8 = 0x0A;
const F_REPEAT: u8 = 0x0E;
const F_SCROLL_MODE: u8 = 0x12;

/// One thing a button can do: its menu entry ("Category › Name") and its
/// record.
pub struct Action {
    pub label: String,
    pub function: u8,
    pub data: Vec<u8>,
}

/// Between a category and an action in a menu entry. The UI groups a
/// choice whose options all have it into tabs (DESIGN.md › Buttons).
pub const SEP: &str = " › ";

pub const DISABLED: &str = "Other › Disabled";
/// Shown for a mapping OpenPeriph has no name for (a macro, or a key
/// combination set in Synapse). Choosing it changes nothing.
pub const OTHER: &str = "Other › Set elsewhere (macro or combination)";

/// Ctrl, Shift, Alt, Win (left), as in a HID keyboard report.
const CTRL: u8 = 0x01;
const SHIFT: u8 = 0x02;
const ALT: u8 = 0x04;
const WIN: u8 = 0x08;

/// Keys of the Keyboard tab: name and HID usage (keyboard page). A key
/// alone is `02 00 <usage>`; Synapse stores a held Ctrl as `02 00 E0`.
const KEYS: &[(&str, u8)] = &[
    ("Ctrl", 0xE0),
    ("Shift", 0xE1),
    ("Alt", 0xE2),
    ("Win", 0xE3),
    ("Right Ctrl", 0xE4),
    ("Right Shift", 0xE5),
    ("Right Alt", 0xE6),
    ("Space", 0x2C),
    ("Enter", 0x28),
    ("Esc", 0x29),
    ("Tab", 0x2B),
    ("Backspace", 0x2A),
    ("Delete", 0x4C),
    ("Insert", 0x49),
    ("Home", 0x4A),
    ("End", 0x4D),
    ("Page up", 0x4B),
    ("Page down", 0x4E),
    ("Up", 0x52),
    ("Down", 0x51),
    ("Left", 0x50),
    ("Right", 0x4F),
    ("Caps lock", 0x39),
    ("Print screen", 0x46),
    ("Scroll lock", 0x47),
    ("Pause", 0x48),
    ("Menu", 0x65),
    ("-", 0x2D),
    ("=", 0x2E),
    ("[", 0x2F),
    ("]", 0x30),
    ("\\", 0x31),
    (";", 0x33),
    ("'", 0x34),
    ("`", 0x35),
    (",", 0x36),
    (".", 0x37),
    ("/", 0x38),
    ("Num lock", 0x53),
    ("Numpad /", 0x54),
    ("Numpad *", 0x55),
    ("Numpad -", 0x56),
    ("Numpad +", 0x57),
    ("Numpad Enter", 0x58),
    ("Numpad .", 0x63),
];

/// Windows shortcuts: name, modifiers, usage. One report per press, so
/// they work with OpenPeriph closed and on any PC.
const SHORTCUTS: &[(&str, u8, u8)] = &[
    ("Copy (Ctrl+C)", CTRL, 0x06),
    ("Paste (Ctrl+V)", CTRL, 0x19),
    ("Cut (Ctrl+X)", CTRL, 0x1B),
    ("Undo (Ctrl+Z)", CTRL, 0x1D),
    ("Redo (Ctrl+Y)", CTRL, 0x1C),
    ("Select all (Ctrl+A)", CTRL, 0x04),
    ("Switch app (Alt+Tab)", ALT, 0x2B),
    ("Close window (Alt+F4)", ALT, 0x3D),
    ("Task view (Win+Tab)", WIN, 0x2B),
    ("Show desktop (Win+D)", WIN, 0x07),
    ("File Explorer (Win+E)", WIN, 0x08),
    ("Settings (Win+I)", WIN, 0x0C),
    ("Clipboard history (Win+V)", WIN, 0x19),
    ("Screenshot (Win+Shift+S)", WIN | SHIFT, 0x16),
    ("Task Manager (Ctrl+Shift+Esc)", CTRL | SHIFT, 0x29),
    ("Lock PC (Win+L)", WIN, 0x0F),
    ("Previous desktop (Ctrl+Win+Left)", CTRL | WIN, 0x50),
    ("Next desktop (Ctrl+Win+Right)", CTRL | WIN, 0x4F),
];

fn push(out: &mut Vec<Action>, category: &str, name: &str, function: u8, data: &[u8]) {
    out.push(Action {
        label: format!("{category}{SEP}{name}"),
        function,
        data: data.to_vec(),
    });
}

fn build() -> Vec<Action> {
    let mut v = Vec::new();
    let m = &mut v;
    push(m, "Mouse", "Left click", F_MOUSE, &[0x01]);
    push(m, "Mouse", "Right click", F_MOUSE, &[0x02]);
    push(m, "Mouse", "Middle click", F_MOUSE, &[0x03]);
    push(m, "Mouse", "Back (button 4)", F_MOUSE, &[0x04]);
    push(m, "Mouse", "Forward (button 5)", F_MOUSE, &[0x05]);
    push(m, "Mouse", "Scroll up", F_MOUSE, &[0x09]);
    push(m, "Mouse", "Scroll down", F_MOUSE, &[0x0A]);
    // Repeats while held, like Synapse's default for the wheel tilt.
    push(m, "Mouse", "Scroll left", F_REPEAT, &[0x68, 0x00, 0x14]);
    push(m, "Mouse", "Scroll right", F_REPEAT, &[0x69, 0x00, 0x14]);
    push(m, "Mouse", "Switch scroll mode", F_SCROLL_MODE, &[0x01]);
    // Synapse's default: 400 DPI while held.
    push(
        m,
        "Sensitivity",
        CLUTCH,
        F_DPI,
        &[0x05, 0x01, 0x90, 0x01, 0x90],
    );
    push(m, "Sensitivity", "Cycle up DPI stages", F_DPI, &[0x06]);
    // Modifiers and common keys first: what buttons are most often set to.
    for (name, usage) in KEYS {
        push(m, "Keyboard", name, F_KEY, &[0, *usage]);
    }
    for (i, c) in ('A'..='Z').enumerate() {
        push(m, "Keyboard", &c.to_string(), F_KEY, &[0, 0x04 + i as u8]);
    }
    for (i, c) in ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0']
        .iter()
        .enumerate()
    {
        push(m, "Keyboard", &c.to_string(), F_KEY, &[0, 0x1E + i as u8]);
    }
    for n in 1..=24u8 {
        // F1–F12 are 3A–45, F13–F24 68–73. F13–F24: no app uses them by
        // default, so they are free for your own shortcuts.
        let usage = if n <= 12 { 0x39 + n } else { 0x5B + n };
        push(m, "Keyboard", &format!("F{n}"), F_KEY, &[0, usage]);
    }
    for n in 0..=9u8 {
        let usage = if n == 0 { 0x62 } else { 0x58 + n };
        push(m, "Keyboard", &format!("Numpad {n}"), F_KEY, &[0, usage]);
    }
    push(
        m,
        "Switch profile",
        "Next on-board profile",
        F_PROFILE,
        &[0x04],
    );
    push(
        m,
        "Switch profile",
        "Previous on-board profile",
        F_PROFILE,
        &[0x03],
    );
    push(m, "Multimedia", "Volume up", F_MEDIA, &[0x00, 0xE9]);
    push(m, "Multimedia", "Volume down", F_MEDIA, &[0x00, 0xEA]);
    push(m, "Multimedia", "Mute", F_MEDIA, &[0x00, 0xE2]);
    push(m, "Multimedia", "Play / pause", F_MEDIA, &[0x00, 0xCD]);
    push(m, "Multimedia", "Next track", F_MEDIA, &[0x00, 0xB5]);
    push(m, "Multimedia", "Previous track", F_MEDIA, &[0x00, 0xB6]);
    push(m, "Multimedia", "Stop", F_MEDIA, &[0x00, 0xB7]);
    for (name, mods, usage) in SHORTCUTS {
        push(m, "Windows shortcuts", name, F_KEY, &[*mods, *usage]);
    }
    v
}

const CLUTCH: &str = "Sensitivity clutch (400 DPI while held)";

/// What a button can be set to, in menu order (categories in the order
/// Synapse lists them). Matching a record read back compares the function
/// and the leading data bytes.
pub fn actions() -> &'static [Action] {
    static ACTIONS: std::sync::OnceLock<Vec<Action>> = std::sync::OnceLock::new();
    ACTIONS.get_or_init(build)
}

/// The menu: every action, then Disabled and Other.
pub fn options() -> Vec<String> {
    actions()
        .iter()
        .map(|a| a.label.clone())
        .chain([DISABLED.to_owned(), OTHER.to_owned()])
        .collect()
}

static CLUTCH_LABEL: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// One record read back: the function and its data.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub function: u8,
    pub data: Vec<u8>,
}

impl Record {
    /// The menu entry this record is.
    pub fn label(&self) -> &'static str {
        if self.function == 0 {
            return DISABLED;
        }
        // The clutch keeps whatever DPI it was given.
        if self.function == F_DPI && self.data.first() == Some(&0x05) {
            return CLUTCH_LABEL.get_or_init(|| format!("Sensitivity{SEP}{CLUTCH}"));
        }
        actions()
            .iter()
            .find(|a| {
                a.function == self.function
                    && self.data.starts_with(&a.data)
                    // A key with modifiers isn't the key alone.
                    && (a.function != F_KEY || self.data.get(..2) == Some(&a.data[..]))
            })
            .map_or(OTHER, |a| a.label.as_str())
    }
}

/// The arguments of the write that sets `button` in `layer` of `profile`
/// to the menu entry `label`. `None` for Other (nothing to write).
pub fn write_args(profile: u8, button: u8, layer: u8, label: &str) -> Option<Vec<u8>> {
    if label == DISABLED {
        return Some(vec![profile, button, layer]);
    }
    let action = actions().iter().find(|a| a.label == label)?;
    let mut out = vec![
        profile,
        button,
        layer,
        action.function,
        action.data.len() as u8,
    ];
    out.extend_from_slice(&action.data);
    Some(out)
}

/// The records of one reply page (the 80 argument bytes), by button id.
/// Returns them and how many the page held.
pub fn parse_page(args: &[u8; 80]) -> Vec<(u8, Record)> {
    let mut out = Vec::new();
    let mut at = 3;
    while at + 3 <= args.len() {
        let button = args[at];
        if button == 0 {
            break;
        }
        let function = args[at + 1];
        let size = (args[at + 2] as usize).min(16);
        let end = (at + 3 + size).min(args.len());
        out.push((
            button,
            Record {
                function,
                data: args[at + 3..end].to_vec(),
            },
        ));
        at += (3 + size).max(8);
    }
    out
}

/// Records on one page.
pub const PER_PAGE: usize = 9;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_unique() {
        let o = options();
        for (i, l) in o.iter().enumerate() {
            assert!(!o[i + 1..].contains(l), "{l} twice");
        }
    }

    #[test]
    fn every_action_reads_back_as_itself() {
        for a in actions() {
            let args = write_args(1, 0x04, 0, &a.label).unwrap();
            let r = Record {
                function: args[3],
                data: args[5..].to_vec(),
            };
            assert_eq!(r.label(), a.label);
        }
    }

    #[test]
    fn disabled_is_three_bytes_and_other_writes_nothing() {
        assert_eq!(write_args(2, 0x60, 1, DISABLED), Some(vec![2, 0x60, 1]));
        assert_eq!(write_args(2, 0x60, 1, OTHER), None);
    }

    #[test]
    fn page_as_synapse_stored_it() {
        // Profile 2, Standard layer, from a Basilisk V3 Pro set up by
        // Synapse: left click, the clutch at 400 DPI, the scroll mode
        // button, a macro, and Ctrl on the clutch as Synapse stored it for
        // POE2 (profile 3).
        let mut p = [0u8; 80];
        let recs: &[&[u8]] = &[
            &[0x01, 0x01, 0x01, 0x01],
            &[0x0F, 0x06, 0x05, 0x05, 0x01, 0x90, 0x01, 0x90],
            &[0x6A, 0x12, 0x01, 0x01],
            &[0x34, 0x0E, 0x03, 0x68, 0x00, 0x14],
            &[0x05, 0x03, 0x01, 0x07],
            &[0x0F, 0x02, 0x02, 0x00, 0xE0],
            &[0x04, 0x02, 0x02, CTRL | SHIFT, 0x0E],
        ];
        p[..3].copy_from_slice(&[2, 0, 0]);
        let mut at = 3;
        for r in recs {
            p[at..at + r.len()].copy_from_slice(r);
            at += r.len().max(8);
        }
        let got: Vec<(u8, &str)> = parse_page(&p)
            .iter()
            .map(|(b, r)| (*b, r.label()))
            .collect();
        assert_eq!(
            got,
            [
                (0x01, "Mouse › Left click"),
                (
                    0x0F,
                    "Sensitivity › Sensitivity clutch (400 DPI while held)"
                ),
                (0x6A, "Mouse › Switch scroll mode"),
                (0x34, "Mouse › Scroll left"),
                (0x05, OTHER),
                (0x0F, "Keyboard › Ctrl"),
                // Ctrl+Shift+K isn't in the menu: not K.
                (0x04, OTHER),
            ]
        );
    }

    #[test]
    fn every_option_has_a_category() {
        let o = options();
        let mut cats: Vec<&str> = Vec::new();
        for c in o.iter().map(|o| o.split_once(SEP).expect("category").0) {
            if !cats.contains(&c) {
                cats.push(c);
            }
        }
        assert_eq!(
            cats,
            [
                "Mouse",
                "Sensitivity",
                "Keyboard",
                "Switch profile",
                "Multimedia",
                "Windows shortcuts",
                "Other"
            ]
        );
    }

    #[test]
    fn function_keys() {
        let usage = |name: &str| {
            let a = actions()
                .iter()
                .find(|a| a.label == format!("Keyboard{SEP}{name}"))
                .unwrap();
            a.data[1]
        };
        assert_eq!(usage("F1"), 0x3A);
        assert_eq!(usage("F12"), 0x45);
        assert_eq!(usage("F13"), 0x68);
        assert_eq!(usage("F24"), 0x73);
        assert_eq!(usage("A"), 0x04);
        assert_eq!(usage("0"), 0x27);
        assert_eq!(usage("Numpad 1"), 0x59);
        assert_eq!(usage("Numpad 0"), 0x62);
    }
}
