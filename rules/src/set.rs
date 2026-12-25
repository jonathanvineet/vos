//! Settings, and switching off, in plain words.

use crate::{ask, is_one_of, phrase, strip, word, Plan, Planner, Token};
use alloc::format;
use alloc::string::{String, ToString};
use vos_abi::plan::step;
use vos_abi::setting::{self, ALL};

/// What people call a setting. Longer names first.
const NAMES: [(&str, usize); 24] = [
    ("brightness", setting::BRIGHTNESS),
    ("night light", setting::WARMTH),
    ("night mode", setting::WARMTH),
    ("night-light", setting::WARMTH),
    ("drifting lights", setting::MOTES),
    ("drifting-lights", setting::MOTES),
    ("particles", setting::MOTES),
    ("animations", setting::MOTION),
    ("animation", setting::MOTION),
    ("do not disturb", setting::QUIET),
    ("do-not-disturb", setting::QUIET),
    ("seconds", setting::SECONDS),
    ("pointer speed", setting::POINTER),
    ("pointer-speed", setting::POINTER),
    ("mouse speed", setting::POINTER),
    ("scrolling", setting::SCROLL),
    ("double-click", setting::DOUBLE),
    ("double click", setting::DOUBLE),
    ("language model", setting::MODEL),
    ("ai model", setting::MODEL),
    ("ai-model", setting::MODEL),
    ("ai-sharing", setting::SHARE),
    ("clock-shift", setting::SHIFT),
    ("theme", setting::THEME),
];

/// A model may not decide these. They are about what it may do itself.
const NOT_FOR_MODELS: [usize; 2] = [setting::MODEL, setting::SHARE];

impl Planner<'_> {
    /// Switch off or start again. False if the words are about something else.
    pub(crate) fn power(&mut self, c: &[Token]) -> Plan<bool> {
        if c.iter().any(|t| t.quoted) {
            return Ok(false);
        }
        let said = phrase(c).to_ascii_lowercase();
        let ends = ["", " vos", " the computer", " the machine", " computer", " the system", " this computer"];
        let is = |verbs: &[&str]| verbs.iter().any(|v| said.strip_prefix(v).is_some_and(|rest| ends.contains(&rest)));
        // "restart busy" is about a program, and "turn off" alone about anything.
        let what = if is(&["restart", "reboot", "start again"]) {
            "restart"
        } else if is(&["shut down", "shutdown", "power off", "switch off", "turn off"]) && !["turn off", "switch off"].contains(&said.as_str()) {
            "off"
        } else {
            return Ok(false);
        };
        self.step(step::POWER, "You asked for it.".to_string(), &[what])?;
        Ok(true)
    }

    /// Change a setting. False if the words are about something else.
    pub(crate) fn setting(&mut self, c: &[Token]) -> Plan<bool> {
        let verb = word(&c[0]);
        let shows = matches!(verb, "show" | "hide");
        let makes = matches!(verb, "make" | "put");
        if c.iter().any(|t| t.quoted) || !(shows || makes || matches!(verb, "use" | "set" | "turn" | "switch" | "change" | "enable" | "disable" | "mute" | "dim")) {
            return Ok(false);
        }
        let said = phrase(c).to_ascii_lowercase();
        let has = |w: &[&str]| c.iter().any(|t| is_one_of(t, w));
        let screen = has(&["screen", "display", "it", "picture"]);
        let mouse = has(&["mouse", "pointer", "cursor"]);

        // Something relative to what is.
        let more = |now: i32, by: i32, which: usize| (now + by).clamp(ALL[which].min, ALL[which].max);
        let step = if screen && has(&["brighter", "lighter"]) {
            Some((setting::BRIGHTNESS, 15))
        } else if screen && has(&["darker", "dimmer"]) || verb == "dim" && screen {
            Some((setting::BRIGHTNESS, -15))
        } else if mouse && has(&["faster", "quicker"]) {
            Some((setting::POINTER, 2))
        } else if mouse && has(&["slower"]) {
            Some((setting::POINTER, -2))
        } else {
            None
        };
        if let Some((which, by)) = step {
            let now = self.world.setting(which);
            let to = more(now, by, which);
            if to == now {
                return ask(format!("{} is already as far as it goes.", ALL[which].title));
            }
            return self.change(which, to);
        }
        if makes && !has(&["theme"]) {
            return Ok(false);
        }

        // A theme by its name, with or without the word.
        let theme = setting::THEMES.iter().position(|t| has_words(&said, &t.to_ascii_lowercase()));
        if let Some(t) = theme.filter(|_| !shows) {
            return self.change(setting::THEME, t as i32);
        }
        let hours = [("12", 0), ("24", 1)].iter().find(|(h, _)| has_words(&said, &format!("{h}-hour")) || has_words(&said, &format!("{h} hour")));
        if let Some((_, v)) = hours {
            return self.change(setting::CLOCK, *v);
        }
        let quiet = has_words(&said, "notifications") || verb == "mute";
        let which = match NAMES.iter().find(|(n, _)| has_words(&said, n)) {
            Some((_, w)) => *w,
            None if quiet => setting::QUIET,
            None => {
                // "set a timer" and "show the plan" are for others.
                return Ok(false);
            }
        };
        let s = &ALL[which];
        let on = if has(&["off", "disable", "hide", "mute"]) {
            Some(false)
        } else if has(&["on", "enable", "show"]) {
            Some(true)
        } else {
            None
        };
        let last = phrase(strip(&c[c.len() - 1..], &[]));
        let value = last.trim_end_matches('%');
        if which == setting::THEME {
            return ask(format!("Which theme? There are {}.", setting::THEMES.join(", ")));
        }
        let to = match on {
            // Turning the notifications off is turning "Do not disturb" on.
            Some(on) if which == setting::QUIET && quiet => Some((!on) as i32),
            Some(on) if s.is_switch() => Some(on as i32),
            Some(on) if which == setting::WARMTH => Some(if on { 50 } else { 0 }),
            _ => s.parse(value),
        };
        match to {
            Some(v) => self.change(which, v),
            None if s.values.is_empty() => ask(format!("{} can be set from {} to {}.", s.title, s.min, s.max)),
            None => ask(format!("{} can be {}.", s.title, s.values.join(" or ").to_ascii_lowercase())),
        }
    }

    pub(crate) fn set_suggested(&mut self, key: &str, value: &str) -> Plan<()> {
        let which = match setting::find(key) {
            Some(w) if !NOT_FOR_MODELS.contains(&w) => w,
            _ => return ask("It wanted to change a setting that it may not.".to_string()),
        };
        match ALL[which].parse(value) {
            Some(v) => self.change(which, v).map(drop),
            None => ask(format!("{} cannot be set to that.", ALL[which].title)),
        }
    }

    fn change(&mut self, which: usize, to: i32) -> Plan<bool> {
        let s = &ALL[which];
        let value: String = s.name(to).map_or_else(|| to.to_string(), |n| n.to_ascii_lowercase());
        self.step(step::SET, format!("You asked to change {}.", s.title.to_ascii_lowercase()), &[s.key, &value])?;
        Ok(true)
    }
}

/// Whether `what` is in `said` as whole words.
fn has_words(said: &str, what: &str) -> bool {
    said.match_indices(what).any(|(i, _)| {
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        edge(said[..i].chars().next_back()) && edge(said[i + what.len()..].chars().next())
    })
}
