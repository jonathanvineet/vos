//! Numbers and dates as people write them.

use alloc::format;
use alloc::string::String;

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

/// (year, month, day, hour, minute, second) of a time since 1970.
pub fn calendar(t: u64) -> (u64, u64, u64, u64, u64, u64) {
    let (days, s) = (t / 86_400, t % 86_400);
    // Count years from March, so that leap days come last.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + (m <= 2) as u64, m, d, s / 3600, s / 60 % 60, s % 60)
}

const MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The time today, or the date.
pub fn when(t: u64, now: u64) -> String {
    let (y, m, d, h, min, _) = calendar(t);
    if t / 86_400 == now / 86_400 {
        format!("{h:02}:{min:02}")
    } else if y == calendar(now).0 {
        format!("{d} {}", MONTHS[m as usize - 1])
    } else {
        format!("{d} {} {y}", MONTHS[m as usize - 1])
    }
}

pub fn date(t: u64) -> String {
    let (y, m, d, h, min, s) = calendar(t);
    format!("{d} {} {y}, {h:02}:{min:02}:{s:02}", MONTHS[m as usize - 1])
}
