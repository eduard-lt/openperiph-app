//! What the window shows: profiles, the mouse's buttons and the actions a
//! button can take. Demo data for now: nothing here talks to the service yet.

use std::collections::BTreeMap;

/// A button on the mouse picture.
pub struct ButtonSpot {
    pub id: &'static str,
    pub name: &'static str,
    /// Label column: left or right of the picture.
    pub left: bool,
    /// Top of the label, in points from the top of the picture box.
    pub y: f32,
    /// Where the leader line ends on the picture, in picture-box points.
    pub anchor: (f32, f32),
    /// What the button does out of the box.
    pub default: &'static str,
}

/// Basilisk V3 Pro. The picture box is 600 x 460 points; the picture sits in
/// it at (196, 26), 208 x 418 (the SVG notes how its own units map).
pub const BASILISK: [ButtonSpot; 13] = [
    spot(
        "left",
        "Left click",
        true,
        40.0,
        (256.0, 113.0),
        "Left click",
    ),
    spot(
        "tiltl",
        "Wheel tilt left",
        true,
        96.0,
        (294.0, 108.0),
        "Scroll left",
    ),
    spot("m5", "Side front", true, 208.0, (211.0, 183.0), "Forward"),
    spot("m4", "Side back", true, 264.0, (211.0, 223.0), "Back"),
    spot(
        "clutch",
        "Sensitivity clutch",
        true,
        152.0,
        (209.0, 145.0),
        "Sensitivity clutch",
    ),
    spot(
        "bottom",
        "Bottom button",
        true,
        386.0,
        (300.0, 395.0),
        "Cycle profiles",
    ),
    spot(
        "right",
        "Right click",
        false,
        40.0,
        (344.0, 113.0),
        "Right click",
    ),
    spot("up", "Scroll up", false, 92.0, (300.0, 81.0), "Scroll up"),
    spot(
        "wheel",
        "Wheel click",
        false,
        144.0,
        (303.0, 102.0),
        "Middle click",
    ),
    spot(
        "down",
        "Scroll down",
        false,
        248.0,
        (300.0, 136.0),
        "Scroll down",
    ),
    spot(
        "tiltr",
        "Wheel tilt right",
        false,
        196.0,
        (306.0, 116.0),
        "Scroll right",
    ),
    spot(
        "mode",
        "Scroll mode button",
        false,
        300.0,
        (300.0, 156.5),
        "Scroll mode toggle",
    ),
    spot(
        "dpi",
        "DPI button",
        false,
        352.0,
        (300.0, 185.0),
        "Cycle DPI up",
    ),
];

const fn spot(
    id: &'static str,
    name: &'static str,
    left: bool,
    y: f32,
    anchor: (f32, f32),
    default: &'static str,
) -> ButtonSpot {
    ButtonSpot {
        id,
        name,
        left,
        y,
        anchor,
        default,
    }
}

/// A group of actions in the picker.
pub struct Category {
    pub name: &'static str,
    pub actions: &'static [&'static str],
}

pub const RESTORE: &str = "Restore default";

pub const CATEGORIES: &[Category] = &[
    Category {
        name: "Default",
        actions: &[RESTORE],
    },
    Category {
        name: "Mouse",
        actions: &[
            "Left click",
            "Right click",
            "Middle click",
            "Back",
            "Forward",
            "Double click",
            "Scroll up",
            "Scroll down",
            "Scroll left",
            "Scroll right",
        ],
    },
    Category {
        name: "Keyboard",
        actions: &[
            "Left Ctrl",
            "Left Shift",
            "Left Alt",
            "Space",
            "Esc",
            "Tab",
            "Enter",
            "F1",
            "F2",
            "F3",
            "F4",
            "Record a key or shortcut…",
        ],
    },
    Category {
        name: "Sensitivity",
        actions: &[
            "Sensitivity clutch",
            "Cycle DPI up",
            "Cycle DPI down",
            "DPI stage 1",
            "DPI stage 2",
            "DPI stage 3",
            "DPI stage 4",
            "DPI stage 5",
        ],
    },
    Category {
        name: "Macro",
        actions: &["Record a new macro…"],
    },
    Category {
        name: "Profiles",
        actions: &["Cycle profiles", "Next profile", "Previous profile"],
    },
    Category {
        name: "Lighting",
        actions: &[
            "Next effect",
            "Lights on / off",
            "Brightness up",
            "Brightness down",
        ],
    },
    Category {
        name: "Media",
        actions: &[
            "Play / pause",
            "Next track",
            "Previous track",
            "Volume up",
            "Volume down",
            "Mute",
            "Mic mute",
        ],
    },
    Category {
        name: "Launch",
        actions: &["Open a program…", "Open a website…", "Open a folder…"],
    },
    Category {
        name: "Windows",
        actions: &[
            "Copy",
            "Paste",
            "Undo",
            "Screenshot",
            "Task view",
            "Show desktop",
            "Lock PC",
            "Switch app",
        ],
    },
    Category {
        name: "Type text",
        actions: &["Type a saved text…"],
    },
    Category {
        name: "Scroll wheel",
        actions: &["Scroll mode toggle", "Smart reel on / off"],
    },
    Category {
        name: "Disabled",
        actions: &["Do nothing"],
    },
    Category {
        name: "Second layer",
        actions: &["Second layer (hold)"],
    },
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Static,
    Breathing,
    Spectrum,
    Reactive,
    Off,
}

impl Effect {
    pub const ALL: [Effect; 5] = [
        Effect::Static,
        Effect::Breathing,
        Effect::Spectrum,
        Effect::Reactive,
        Effect::Off,
    ];
    pub const NAMES: [&'static str; 5] = ["Static", "Breathing", "Spectrum", "Reactive", "Off"];
}

/// Everything a profile holds for one mouse.
#[derive(Clone, Debug)]
pub struct Profile {
    pub name: String,
    pub color: u32,
    pub effect: Effect,
    pub brightness: f32,
    pub stages: Vec<u32>,
    /// Index into `stages`.
    pub active: usize,
    pub polling: u32,
    pub free_spin: bool,
    pub smart_reel: bool,
    /// Button id → action, only where it differs from the default. Second
    /// layer entries are keyed `hs:<id>`.
    pub map: BTreeMap<String, String>,
    /// On-board slot the profile came from, if any (1-based).
    pub slot: Option<usize>,
}

impl Profile {
    /// The profile a new mouse starts with: what it is set to now.
    pub fn default_for_device() -> Self {
        Self {
            name: "Default".into(),
            color: 0x8B5CF6,
            effect: Effect::Static,
            brightness: 40.0,
            stages: vec![400, 800, 1600, 3200, 6400],
            active: 2,
            polling: 1000,
            free_spin: false,
            smart_reel: false,
            map: BTreeMap::new(),
            slot: Some(1),
        }
    }

    pub fn dpi(&self) -> u32 {
        self.stages.get(self.active).copied().unwrap_or(0)
    }

    /// What a button does in this profile, on the standard or second layer.
    pub fn action(&self, spot: &ButtonSpot, second: bool) -> String {
        let key = key(spot.id, second);
        match self.map.get(&key) {
            Some(a) => a.clone(),
            None if second => "Not set".into(),
            None => spot.default.into(),
        }
    }

    pub fn set_action(&mut self, spot: &ButtonSpot, second: bool, action: &str) {
        let key = key(spot.id, second);
        if action == RESTORE || (!second && action == spot.default) {
            self.map.remove(&key);
        } else {
            self.map.insert(key, action.to_string());
        }
    }
}

fn key(id: &str, second: bool) -> String {
    if second {
        format!("hs:{id}")
    } else {
        id.to_string()
    }
}

/// The other devices in the rail. Demo only.
pub struct OtherDevice {
    pub name: &'static str,
    pub kind: &'static str,
    pub color: u32,
    /// The big value on its Home card.
    pub big: &'static str,
    pub battery: Option<f32>,
    pub line: &'static str,
}

pub const OTHERS: [OtherDevice; 5] = [
    OtherDevice {
        name: "Arctis Nova 7",
        kind: "Headset",
        color: 0x22C55E,
        big: "64 %",
        battery: Some(0.64),
        line: "Sonar on",
    },
    OtherDevice {
        name: "G502",
        kind: "Mouse",
        color: 0x3B82F6,
        big: "DPI 1600",
        battery: None,
        line: "Wired",
    },
    OtherDevice {
        name: "G610",
        kind: "Keyboard",
        color: 0xE7E9EE,
        big: "Static",
        battery: None,
        line: "Wired, lighting white",
    },
    OtherDevice {
        name: "QwertyKey75",
        kind: "Keyboard",
        color: 0xEAB308,
        big: "Layer 1",
        battery: None,
        line: "Wired",
    },
    OtherDevice {
        name: "Monitors",
        kind: "2 displays",
        color: 0x06B6D4,
        big: "70 %",
        battery: None,
        line: "Brightness, both displays",
    },
];
