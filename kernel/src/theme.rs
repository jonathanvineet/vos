//! Colour. A pixel in memory is not a colour yet: its low byte says how light it
//! is, and bits 16 to 23 how much of the theme's accent is in it. `canvas::put`
//! looks up what that is in the chosen theme on the way to the display.
//!
//! So everything is drawn once for all themes, blending costs the same as for plain
//! greys, and another theme is only another table: no window is drawn again.

use crate::canvas::Shared;
use crate::{files, log, sched, time};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

pub type Pixel = u32;

/// The two parts of a pixel. The bytes between them are room for sums.
pub const PARTS: u32 = 0x00ff_00ff;
/// A pixel that shows another theme than the chosen one, whose number is in bits 8
/// to 15. Blending turns it into an ordinary one.
const OTHER: u32 = 1 << 31;
/// The same for two at once.
pub const OTHERS: u64 = (OTHER as u64) << 32 | OTHER as u64;

pub const fn pixel(light: u32, accent: u32) -> Pixel {
    light | accent << 16
}

pub const BLACK: Pixel = 0;
pub const VOID: Pixel = 0x05; // fields, text on light
pub const COAL: Pixel = 0x0e; // window and panel body
pub const SLATE: Pixel = 0x17; // title bars, sidebars, cards
pub const IRON: Pixel = 0x26; // buttons, hover
pub const STEEL: Pixel = 0x3a; // selection
pub const FOG: Pixel = 0x98; // secondary text
pub const ICE: Pixel = 0xe0; // primary text
pub const SIGNAL: Pixel = 0xff; // titles, what needs the user
pub const ACCENT: Pixel = pixel(FULL, 255); // what Enter means, what is on
/// Light that something gives off.
pub const GLOW: Pixel = pixel(225, 255);

/// How light the accent is when it is exactly the theme's.
const FULL: u32 = 200;

type Colour = [u8; 3];

pub struct Theme {
    pub name: &'static str,
    pub about: &'static str,
    /// The colours of the greys at `STOPS`.
    ramp: [Colour; 5],
    accent: Colour,
}

const STOPS: [u32; 5] = [0, 23, 58, 152, 255];

pub static THEMES: [Theme; 6] = [
    Theme {
        name: "Dark Knight",
        about: "Gunmetal and signal yellow",
        ramp: [[0, 0, 1], [17, 22, 30], [45, 56, 72], [140, 153, 170], [255, 255, 255]],
        accent: [255, 200, 20],
    },
    Theme {
        name: "Detective",
        about: "Midnight blue and yellow",
        ramp: [[0, 0, 5], [11, 23, 58], [30, 54, 120], [140, 162, 212], [255, 255, 255]],
        accent: [255, 214, 38],
    },
    Theme {
        name: "Batcave",
        about: "Deep water and cyan",
        ramp: [[0, 1, 2], [6, 27, 32], [18, 66, 76], [128, 168, 174], [250, 255, 255]],
        accent: [46, 226, 214],
    },
    Theme {
        name: "Joker",
        about: "Purple and acid green",
        ramp: [[2, 0, 4], [31, 15, 47], [71, 38, 110], [172, 146, 200], [255, 253, 255]],
        accent: [132, 242, 54],
    },
    Theme {
        name: "Red Hood",
        about: "Charcoal and crimson",
        ramp: [[1, 0, 0], [28, 19, 21], [68, 45, 48], [172, 149, 150], [255, 253, 252]],
        accent: [246, 62, 54],
    },
    Theme {
        name: "Noir",
        about: "Black and white",
        ramp: [[0, 0, 0], [23, 23, 23], [58, 58, 58], [152, 152, 152], [255, 255, 255]],
        accent: [226, 226, 226],
    },
];

/// The stops of the ramp, then the accent, in 1/256.
type Look = [[i32; 3]; 6];

fn look(t: &Theme) -> Look {
    let c = |c: Colour| c.map(|v| v as i32 * 256);
    [c(t.ramp[0]), c(t.ramp[1]), c(t.ramp[2]), c(t.ramp[3]), c(t.ramp[4]), c(t.accent)]
}

fn pack(c: [i32; 3]) -> u32 {
    c.iter().fold(0, |all, v| all << 8 | (v >> 8).clamp(0, 255) as u32)
}

fn between(a: [i32; 3], b: [i32; 3], part: i32, of: i32) -> [i32; 3] {
    core::array::from_fn(|i| a[i] + (b[i] - a[i]) * part / of)
}

/// The colour of a light, without and with all of the accent.
fn ends(l: &Look, light: u32) -> (u32, u32) {
    let i = STOPS[1..4].iter().filter(|&&s| s <= light).count();
    let plain = between(l[i], l[i + 1], (light - STOPS[i]) as i32, (STOPS[i + 1] - STOPS[i]) as i32);
    let accent = if light <= FULL {
        between([0; 3], l[5], light as i32, FULL as i32)
    } else {
        // Beyond full it turns paler.
        between(l[5], l[4], (light - FULL) as i32, 2 * (255 - FULL) as i32)
    };
    (pack(plain), pack(accent))
}

fn mixed(a: u32, b: u32, part: u32) -> u32 {
    let one = |mask: u32| ((((a & mask) as u64 * (256 - part) as u64 + (b & mask) as u64 * part as u64) >> 8) as u32) & mask;
    one(0xff00ff) | one(0x00ff00)
}

/// Steps of accent there are, by all lights.
const STEPS: usize = 32;
type Table = [u32; STEPS * 256];

/// What the display shows for each pixel, 0x00RRGGBB. Written only by whoever has the
/// screen: the splash, and then the desktop.
static TABLE: Shared<Table> = Shared(UnsafeCell::new([0; STEPS * 256]));
static NOW: Shared<Look> = Shared(UnsafeCell::new([[0; 3]; 6]));
static FROM: Shared<Look> = Shared(UnsafeCell::new([[0; 3]; 6]));

static CHOSEN: AtomicUsize = AtomicUsize::new(0);
/// When it was chosen, and whether the table has got there.
static SINCE: AtomicU64 = AtomicU64::new(0);
static SHOWN: AtomicUsize = AtomicUsize::new(usize::MAX);
static MOVING: AtomicBool = AtomicBool::new(false);
const CHANGE_US: u64 = 420_000;

fn fill(l: &Look) {
    let table = unsafe { &mut *TABLE.0.get() };
    for light in 0..256 {
        let (plain, accent) = ends(l, light as u32);
        for step in 0..STEPS {
            table[step << 8 | light] = mixed(plain, accent, (step * 256 / (STEPS - 1)) as u32);
        }
    }
}

/// Before anything is shown.
pub fn init() {
    let l = look(&THEMES[0]);
    unsafe { *NOW.0.get() = l };
    SHOWN.store(0, Relaxed);
    fill(&l);
}

/// Move the table on towards the chosen theme. Says whether it changed, so that all
/// of the screen has to be copied again. Only for whoever has the screen.
pub fn step() -> bool {
    let goal = CHOSEN.load(Relaxed);
    let (now, from) = unsafe { (&mut *NOW.0.get(), &mut *FROM.0.get()) };
    if SHOWN.load(Relaxed) != goal {
        SHOWN.store(goal, Relaxed);
        SINCE.store(time::micros(), Relaxed);
        MOVING.store(true, Relaxed);
        *from = *now;
    }
    if !MOVING.load(Relaxed) {
        return false;
    }
    let t = crate::splash::ease(time::micros() - SINCE.load(Relaxed), CHANGE_US) as i32;
    let to = look(&THEMES[goal]);
    *now = core::array::from_fn(|i| between(from[i], to[i], t, 256));
    MOVING.store(t < 256, Relaxed);
    fill(now);
    true
}

pub fn moving() -> bool {
    MOVING.load(Relaxed)
}

pub fn chosen() -> usize {
    CHOSEN.load(Relaxed)
}

pub fn table() -> &'static Table {
    unsafe { &*TABLE.0.get() }
}

/// What the display shows for a pixel.
#[inline(always)]
pub fn shown(table: &Table, p: Pixel) -> u32 {
    if p & OTHER != 0 {
        return sample(p);
    }
    table[(p >> 11 & 0x1f00 | p & 0xff) as usize]
}

#[cold]
fn sample(p: Pixel) -> u32 {
    let (plain, accent) = ends(&look(&THEMES[(p >> 8 & 0xff) as usize % THEMES.len()]), p & 0xff);
    if p >> 16 & 0x7f != 0 { accent } else { plain }
}

/// `p` as theme `i` shows it, whichever is chosen.
pub fn as_in(i: usize, p: Pixel) -> Pixel {
    OTHER | (p & 0x007f_00ff) | (i as u32) << 8
}

// --- remembering it ---------------------------------------------------------

const FILE: &str = "system/theme";
static SAVED: AtomicUsize = AtomicUsize::new(0);
static SAVING: AtomicBool = AtomicBool::new(false);

/// Show the theme that was chosen last time. Needs the files.
pub fn load() {
    let mut name = [0; 32];
    let read = files::with(|fs| {
        let id = fs.find(vos_fs::ROOT, FILE)?;
        fs.read(id, 0, &mut name)
    });
    let Ok(n) = read else { return };
    if let Some(i) = THEMES.iter().position(|t| t.name.as_bytes() == name[..n].trim_ascii()) {
        SAVED.store(i, Relaxed);
        CHOSEN.store(i, Relaxed);
        log!("theme: {}", THEMES[i].name);
    }
}

pub fn choose(i: usize) {
    CHOSEN.store(i % THEMES.len(), Relaxed);
}

/// Remember the chosen theme. The desktop must not wait for files, so a thread does.
pub fn keep() {
    if SAVED.load(Relaxed) != chosen() && !SAVING.swap(true, Relaxed) {
        sched::spawn(sched::NORMAL, save, 0);
    }
}

extern "C" fn save(_: usize) {
    loop {
        let i = chosen();
        let now = time::wall();
        let done = files::with(|fs| {
            let id = fs.find(vos_fs::ROOT, FILE).or_else(|_| fs.create(vos_fs::ROOT, FILE, false, now))?;
            fs.truncate(id, 0, now)?;
            fs.write(id, 0, THEMES[i].name.as_bytes(), now)
        });
        match done {
            Ok(()) => log!("theme: {}, saved", THEMES[i].name),
            Err(_) => log!("theme: {}, but it could not be saved", THEMES[i].name),
        }
        SAVED.store(i, Relaxed);
        SAVING.store(false, Relaxed);
        // It may have changed again meanwhile.
        if chosen() == i || SAVING.swap(true, Relaxed) {
            return;
        }
    }
}
