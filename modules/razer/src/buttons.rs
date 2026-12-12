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

/// One thing a button can do: its name in the UI and its record.
pub struct Action {
    pub label: &'static str,
    pub function: u8,
    pub data: &'static [u8],
}

const fn a(label: &'static str, function: u8, data: &'static [u8]) -> Action {
    Action {
        label,
        function,
        data,
    }
}

pub const DISABLED: &str = "Disabled";
/// Shown for a mapping OpenPeriph has no name for (a macro or key set in
/// Synapse). Choosing it changes nothing.
pub const OTHER: &str = "Other (set elsewhere)";

/// Ctrl, Shift, Alt, Win (left), as in a HID keyboard report.
const CTRL: u8 = 0x01;
const SHIFT: u8 = 0x02;
const ALT: u8 = 0x04;
const WIN: u8 = 0x08;

/// What a button can be set to, in menu order. Matching a record read back
/// compares the function and the leading data bytes listed here.
pub const ACTIONS: &[Action] = &[
    a("Left click", F_MOUSE, &[0x01]),
    a("Right click", F_MOUSE, &[0x02]),
    a("Middle click", F_MOUSE, &[0x03]),
    a("Back (button 4)", F_MOUSE, &[0x04]),
    a("Forward (button 5)", F_MOUSE, &[0x05]),
    a("Scroll up", F_MOUSE, &[0x09]),
    a("Scroll down", F_MOUSE, &[0x0A]),
    // Repeats while held, like Synapse's default for the wheel tilt.
    a("Scroll left", F_REPEAT, &[0x68, 0x00, 0x14]),
    a("Scroll right", F_REPEAT, &[0x69, 0x00, 0x14]),
    // Synapse's default: 400 DPI while held.
    a("Sensitivity clutch", F_DPI, &[0x05, 0x01, 0x90, 0x01, 0x90]),
    a("Cycle DPI stages", F_DPI, &[0x06]),
    a("Switch scroll mode", F_SCROLL_MODE, &[0x01]),
    a("Next on-board profile", F_PROFILE, &[0x04]),
    a("Previous on-board profile", F_PROFILE, &[0x03]),
    a("Volume up", F_MEDIA, &[0x00, 0xE9]),
    a("Volume down", F_MEDIA, &[0x00, 0xEA]),
    a("Mute", F_MEDIA, &[0x00, 0xE2]),
    a("Play / pause", F_MEDIA, &[0x00, 0xCD]),
    a("Next track", F_MEDIA, &[0x00, 0xB5]),
    a("Previous track", F_MEDIA, &[0x00, 0xB6]),
    a("Copy (Ctrl+C)", F_KEY, &[CTRL, 0x06]),
    a("Paste (Ctrl+V)", F_KEY, &[CTRL, 0x19]),
    a("Cut (Ctrl+X)", F_KEY, &[CTRL, 0x1B]),
    a("Undo (Ctrl+Z)", F_KEY, &[CTRL, 0x1D]),
    a("Redo (Ctrl+Y)", F_KEY, &[CTRL, 0x1C]),
    a("Switch app (Alt+Tab)", F_KEY, &[ALT, 0x2B]),
    a("Task view (Win+Tab)", F_KEY, &[WIN, 0x2B]),
    a("Show desktop (Win+D)", F_KEY, &[WIN, 0x07]),
    a("Screenshot (Win+Shift+S)", F_KEY, &[WIN | SHIFT, 0x16]),
    a("Lock PC (Win+L)", F_KEY, &[WIN, 0x0F]),
    a(
        "Previous desktop (Ctrl+Win+Left)",
        F_KEY,
        &[CTRL | WIN, 0x50],
    ),
    a("Next desktop (Ctrl+Win+Right)", F_KEY, &[CTRL | WIN, 0x4F]),
    a("Escape", F_KEY, &[0x00, 0x29]),
    a("Enter", F_KEY, &[0x00, 0x28]),
    // F13–F24: no app uses them by default, so they are free for your own
    // shortcuts (AutoHotkey, game binds).
    a("F13", F_KEY, &[0x00, 0x68]),
    a("F14", F_KEY, &[0x00, 0x69]),
    a("F15", F_KEY, &[0x00, 0x6A]),
    a("F16", F_KEY, &[0x00, 0x6B]),
    a("F17", F_KEY, &[0x00, 0x6C]),
    a("F18", F_KEY, &[0x00, 0x6D]),
    a("F19", F_KEY, &[0x00, 0x6E]),
    a("F20", F_KEY, &[0x00, 0x6F]),
    a("F21", F_KEY, &[0x00, 0x70]),
    a("F22", F_KEY, &[0x00, 0x71]),
    a("F23", F_KEY, &[0x00, 0x72]),
    a("F24", F_KEY, &[0x00, 0x73]),
];

/// The menu: every action, then Disabled and Other.
pub fn options() -> Vec<String> {
    ACTIONS
        .iter()
        .map(|a| a.label)
        .chain([DISABLED, OTHER])
        .map(String::from)
        .collect()
}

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
            return "Sensitivity clutch";
        }
        ACTIONS
            .iter()
            .find(|a| a.function == self.function && self.data.starts_with(a.data))
            .map_or(OTHER, |a| a.label)
    }
}

/// The arguments of the write that sets `button` in `layer` of `profile`
/// to the menu entry `label`. `None` for Other (nothing to write).
pub fn write_args(profile: u8, button: u8, layer: u8, label: &str) -> Option<Vec<u8>> {
    if label == DISABLED {
        return Some(vec![profile, button, layer]);
    }
    let action = ACTIONS.iter().find(|a| a.label == label)?;
    let mut out = vec![
        profile,
        button,
        layer,
        action.function,
        action.data.len() as u8,
    ];
    out.extend_from_slice(action.data);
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
        for a in ACTIONS {
            let args = write_args(1, 0x04, 0, a.label).unwrap();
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
        // button, a macro.
        let mut p = [0u8; 80];
        let recs: &[&[u8]] = &[
            &[0x01, 0x01, 0x01, 0x01],
            &[0x0F, 0x06, 0x05, 0x05, 0x01, 0x90, 0x01, 0x90],
            &[0x6A, 0x12, 0x01, 0x01],
            &[0x34, 0x0E, 0x03, 0x68, 0x00, 0x14],
            &[0x05, 0x03, 0x01, 0x07],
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
                (0x01, "Left click"),
                (0x0F, "Sensitivity clutch"),
                (0x6A, "Switch scroll mode"),
                (0x34, "Scroll left"),
                (0x05, OTHER),
            ]
        );
    }
}
