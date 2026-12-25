//! What the AI service and the kernel say to each other.
//!
//! The service only suggests: it sends typed steps down a channel. The kernel
//! checks every one, says in its own words what it will do, asks the user where
//! that is needed, carries it out and logs it. Everything from the service is
//! untrusted.
//!
//! A message is a tag, the number of the request it belongs to (4 bytes, little
//! endian), and fields. A field is its length (2 bytes) and its bytes.

/// To the service.
pub mod ask {
    /// Fields: what the user typed. Answer with `tell::STEP` and `tell::SAY`,
    /// then `tell::END`.
    pub const PLAN: u8 = 1;
}

/// From the service.
pub mod tell {
    /// Fields: name of the backend. Sent when it is ready, and again if another
    /// one takes over.
    pub const HELLO: u8 = 10;
    /// Fields: one byte of `step`, why, and what the step needs.
    pub const STEP: u8 = 11;
    /// Fields: one line of text for the user.
    pub const SAY: u8 = 12;
    /// The plan is complete. Fields: "Rules" if it was made by those
    /// although there is a model.
    pub const END: u8 = 13;
    /// Fields: a process number in decimal, "low" or "normal". Not part of a
    /// request.
    pub const PRIORITY: u8 = 14;
}

pub mod step {
    // These only look, so they need no permission.
    /// app, what to open in it or nothing
    pub const OPEN: u8 = 1;
    /// word, folder
    pub const FIND: u8 = 2;
    /// folder
    pub const LIST: u8 = 3;
    /// "memory", "running", "time" or "disk"
    pub const REPORT: u8 = 4;
    // These change something, so the plan waits for the user.
    /// path
    pub const NEW_FOLDER: u8 = 10;
    /// path, text. There must be nothing there.
    pub const NEW_FILE: u8 = 11;
    /// path, text to put on a new line at the end
    pub const APPEND: u8 = 12;
    /// from, to. There must be nothing at `to`.
    pub const MOVE: u8 = 13;
    /// from, to. There must be nothing at `to`.
    pub const COPY: u8 = 14;
    /// key and value of a setting, as `setting::Setting::parse` reads them
    pub const SET: u8 = 15;
    // These cannot be undone, so the user is also asked about each one.
    /// paths, in the order to delete them
    pub const DELETE: u8 = 20;
    /// process number in decimal
    pub const STOP: u8 = 21;
    /// "off" or "restart"
    pub const POWER: u8 = 22;
}

pub const MAX_STEPS: usize = 16;
/// Most paths one `DELETE` may name, so that all of them can be shown.
pub const MAX_PATHS: usize = 6;
/// Longest path a step may name, for the same reason.
pub const MAX_STEP_PATH: usize = 150;
/// Lines the service may say in one answer, and characters in each.
pub const MAX_SAY: usize = 12;
pub const MAX_LINE: usize = 78;
/// Longest text in one step.
pub const MAX_CONTENT: usize = 700;

/// The fields of a message.
pub struct Fields<'a>(&'a [u8]);

/// Take a message apart: tag, request, fields.
pub fn open(message: &[u8]) -> Option<(u8, u32, Fields<'_>)> {
    let (tag, rest) = message.split_first()?;
    let (request, rest) = rest.split_first_chunk::<4>()?;
    Some((*tag, u32::from_le_bytes(*request), Fields(rest)))
}

impl<'a> Iterator for Fields<'a> {
    /// None for a field that is cut short or not UTF-8.
    type Item = Option<&'a str>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let field = self.0.split_first_chunk::<2>().and_then(|(len, rest)| {
            let len = u16::from_le_bytes(*len) as usize;
            let (field, rest) = rest.split_at_checked(len)?;
            self.0 = rest;
            core::str::from_utf8(field).ok()
        });
        if field.is_none() {
            self.0 = &[];
        }
        Some(field)
    }
}

/// Builds a message in a buffer the size of the largest one.
pub struct Message {
    bytes: [u8; crate::MAX_MESSAGE],
    len: usize,
    fits: bool,
}

impl Message {
    pub fn new(tag: u8, request: u32) -> Message {
        let mut m = Message { bytes: [0; crate::MAX_MESSAGE], len: 5, fits: true };
        m.bytes[0] = tag;
        m.bytes[1..5].copy_from_slice(&request.to_le_bytes());
        m
    }

    pub fn field(mut self, text: &str) -> Message {
        let end = self.len + 2 + text.len();
        if end > self.bytes.len() {
            self.fits = false;
            return self;
        }
        self.bytes[self.len..self.len + 2].copy_from_slice(&(text.len() as u16).to_le_bytes());
        self.bytes[self.len + 2..end].copy_from_slice(text.as_bytes());
        self.len = end;
        self
    }

    /// None if it did not all fit.
    pub fn bytes(&self) -> Option<&[u8]> {
        self.fits.then_some(&self.bytes[..self.len])
    }
}
