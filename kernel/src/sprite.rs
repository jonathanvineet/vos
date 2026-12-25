//! Pictures: app icons and the emblem, drawn ahead of time by `tools/gen_art.py`.

static ICONS_DATA: &[u8] = include_bytes!("../art/icons.bin");
static EMBLEM: &[u8] = include_bytes!("../art/emblem.bin");
static RING: &[u8] = include_bytes!("../art/ring.bin");
static MARK: &[u8] = include_bytes!("../art/mark.bin");

/// Grey and straight (not premultiplied) alpha, `w * h` of each.
#[derive(Clone, Copy)]
pub struct Sprite {
    pub w: usize,
    pub h: usize,
    pub grey: &'static [u8],
    pub alpha: &'static [u8],
    /// The grey from which on it turns into the theme's accent, and how fast.
    accent: (u8, u32),
}

impl Sprite {
    /// How much accent is in one of its greys. Icons have their lines at 235 and the
    /// light those give off at 255; on the emblem it is where the light catches it.
    #[inline(always)]
    pub fn heat(&self, grey: u8) -> u32 {
        (grey.saturating_sub(self.accent.0) as u32 * self.accent.1).min(255)
    }
}

/// In the order of `vos_abi::ui::icon`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Emblem,
    Shield,
    Editor,
    Bell,
    Windows,
    Apps,
    Monitor,
    Warning,
    Terminal,
    Files,
    Settings,
    Calculator,
    Clock,
    Trash,
}

const ALL: [Icon; 14] = [
    Icon::Emblem,
    Icon::Shield,
    Icon::Editor,
    Icon::Bell,
    Icon::Windows,
    Icon::Apps,
    Icon::Monitor,
    Icon::Warning,
    Icon::Terminal,
    Icon::Files,
    Icon::Settings,
    Icon::Calculator,
    Icon::Clock,
    Icon::Trash,
];

impl Icon {
    pub fn from_index(i: u8) -> Option<Icon> {
        ALL.get(i as usize).copied()
    }
}

/// The sizes there are, in the order of the file.
const SIZES: [usize; 6] = [20, 32, 44, 64, 96, 128];

const fn before(slot: usize) -> usize {
    let (mut sum, mut i) = (0, 0);
    while i < slot {
        sum += SIZES[i] * SIZES[i] * 2;
        i += 1;
    }
    sum
}

const EACH: usize = before(SIZES.len());
const _: () = assert!(include_bytes!("../art/icons.bin").len() == EACH * ALL.len());

/// `icon` at one of `SIZES`, or at the largest below `size`.
pub fn get(icon: Icon, size: usize) -> Sprite {
    let slot = SIZES.iter().rposition(|&s| s <= size).unwrap_or(0);
    let n = SIZES[slot];
    let at = icon as usize * EACH + before(slot);
    Sprite { w: n, h: n, grey: &ICONS_DATA[at..at + n * n], alpha: &ICONS_DATA[at + n * n..at + 2 * n * n], accent: (235, 13) }
}

fn sized(d: &'static [u8]) -> (usize, usize, &'static [u8]) {
    (u16::from_le_bytes([d[0], d[1]]) as usize, u16::from_le_bytes([d[2], d[3]]) as usize, &d[4..])
}

/// The large one, behind everything.
pub fn emblem() -> Sprite {
    let (w, h, d) = sized(EMBLEM);
    Sprite { w, h, grey: &d[..w * h], alpha: &d[w * h..], accent: (45, 3) }
}

/// The instrument round the emblem: the lower right quarter of the light it adds.
pub fn ring() -> (usize, usize, &'static [u8]) {
    sized(RING)
}

/// The small flat one, coverage only.
pub fn mark() -> (usize, usize, &'static [u8]) {
    sized(MARK)
}
