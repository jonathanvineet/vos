//! Numbers and dates as people write them.

use alloc::format;
use alloc::string::String;
use vos_abi::calendar;

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    // Tenths, so that no floats are needed.
    let mut v = bytes * 10 / 1024;
    let mut u = 0;
    while v >= 10240 && u < 2 {
        v /= 1024;
        u += 1;
    }
    if v < 100 {
        format!("{}.{} {}", v / 10, v % 10, UNITS[u])
    } else {
        format!("{} {}", v / 10, UNITS[u])
    }
}

const SHORT: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The time today, or the date.
pub fn when(t: u64, now: u64) -> String {
    let (y, m, d, h, min, _) = calendar(t);
    if t / 86_400 == now / 86_400 {
        format!("{h:02}:{min:02}")
    } else if y == calendar(now).0 {
        format!("{d} {}", SHORT[m as usize - 1])
    } else {
        format!("{d} {} {y}", SHORT[m as usize - 1])
    }
}

pub fn date(t: u64) -> String {
    let (y, m, d, h, min, s) = calendar(t);
    format!("{d} {} {y}, {h:02}:{min:02}:{s:02}", SHORT[m as usize - 1])
}

/// How long something has taken.
pub fn span(seconds: u64) -> String {
    let (d, h, m, s) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    match (d, h) {
        (0, 0) => format!("{m} min {s} s"),
        (0, _) => format!("{h} h {m} min"),
        _ => format!("{d} d {h} h"),
    }
}
