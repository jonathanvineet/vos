//! What the user can set. One list for everyone: the kernel keeps and checks the
//! values, the Settings app shows them, the terminal and the planner name them.

pub struct Setting {
    /// Its name in `/system/settings`, in the terminal and in plans.
    pub key: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// Names of the values from 0 on, or none if it is a number.
    pub values: &'static [&'static str],
    pub min: i32,
    pub max: i32,
    pub default: i32,
}

pub const THEME: usize = 0;
pub const BRIGHTNESS: usize = 1;
pub const WARMTH: usize = 2;
pub const MOTES: usize = 3;
pub const MOTION: usize = 4;
pub const QUIET: usize = 5;
pub const CLOCK: usize = 6;
pub const SECONDS: usize = 7;
pub const SHIFT: usize = 8;
pub const POINTER: usize = 9;
pub const SCROLL: usize = 10;
pub const DOUBLE: usize = 11;
pub const MODEL: usize = 12;
pub const SHARE: usize = 13;
pub const COUNT: usize = 14;

pub const THEMES: [&str; 6] = ["Dark Knight", "Detective", "Batcave", "Joker", "Red Hood", "Noir"];
pub const SWITCH: [&str; 2] = ["off", "on"];

const fn choice(key: &'static str, title: &'static str, about: &'static str, values: &'static [&'static str], default: i32) -> Setting {
    Setting { key, title, about, values, min: 0, max: values.len() as i32 - 1, default }
}

const fn number(key: &'static str, title: &'static str, about: &'static str, min: i32, max: i32, default: i32) -> Setting {
    Setting { key, title, about, values: &[], min, max, default }
}

/// In the order of the numbers above.
pub static ALL: [Setting; COUNT] = [
    choice("theme", "Theme", "The colours of everything", &THEMES, 0),
    number("brightness", "Brightness", "How light the picture is, in percent", 30, 100, 100),
    number("night-light", "Night light", "Warmer colours for the evening, in percent", 0, 100, 0),
    choice("motes", "Drifting lights", "Points of light over the desktop", &SWITCH, 1),
    choice("animations", "Animations", "Windows and panels move instead of jumping", &SWITCH, 1),
    choice("do-not-disturb", "Do not disturb", "Notifications only go to the list behind the bell", &SWITCH, 0),
    choice("clock", "Clock", "How the time is written", &["12-hour", "24-hour"], 1),
    choice("clock-seconds", "Show seconds", "In the clock of the menu bar", &SWITCH, 0),
    number("clock-shift", "Shift the clock", "Minutes added to the computer's own clock", -840, 840, 0),
    number("pointer-speed", "Pointer speed", "How far the pointer goes, from 1 to 9", 1, 9, 5),
    choice("scrolling", "Scrolling", "Natural moves the page with your fingers", &["Usual", "Natural"], 0),
    number("double-click", "Double-click time", "Longest pause between the two clicks", 200, 900, 400),
    choice("ai-model", "Language model", "If VOS was started with one, the AI may ask it", &SWITCH, 1),
    choice("ai-sharing", "Share the processor", "The AI may slow down programs that keep it busy", &SWITCH, 1),
];

/// The number of a setting by its key.
pub fn find(key: &str) -> Option<usize> {
    ALL.iter().position(|s| s.key == key)
}

impl Setting {
    pub fn is_switch(&self) -> bool {
        self.values.len() == 2 && self.values[0] == SWITCH[0]
    }

    pub fn allows(&self, value: i32) -> bool {
        (self.min..=self.max).contains(&value)
    }

    /// A value from its name or its digits.
    pub fn parse(&self, text: &str) -> Option<i32> {
        let value = if self.values.is_empty() {
            text.parse().ok()?
        } else {
            self.values.iter().position(|v| v.eq_ignore_ascii_case(text))? as i32
        };
        self.allows(value).then_some(value)
    }

    /// The name of a value, if it has one.
    pub fn name(&self, value: i32) -> Option<&'static str> {
        self.values.get(usize::try_from(value).ok()?).copied()
    }
}
