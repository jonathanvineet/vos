//! The library VOS programs are written against.

#![no_std]

extern crate alloc;

pub mod files;
mod heap;
mod rt;
pub mod sys;
pub mod text;
pub mod ui;
pub mod widgets;

pub use sys::Handle;
pub use vos_abi::{
    calendar, days_in, right, setting, weekday, Error, ProcessInfo, Stat, SystemInfo, FOREVER, MAX_MESSAGE, STATUS_FAULT, STATUS_KILLED, DAYS, MONTHS,
};

use core::fmt::{self, Write};

/// By convention the first handle a program is given is the console.
pub const CONSOLE: Handle = Handle(0);

struct Console;

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for part in s.as_bytes().chunks(512) {
            // A program without a console just runs quietly.
            if sys::write(CONSOLE, part) != Err(Error::BadHandle) {
                continue;
            }
            // Started from a terminal, it has a channel to it instead. Wait for
            // the terminal to catch up rather than lose lines.
            while sys::send(CONSOLE, part, None) == Err(Error::Limit) {
                sys::sleep_ms(5);
            }
        }
        Ok(())
    }
}

/// Print one line in one call, so lines from different programs do not mix.
pub fn print_line(args: fmt::Arguments) {
    let _ = Console.write_str(&alloc::format!("{args}"));
}

#[macro_export]
macro_rules! println {
    ($($arg:tt)*) => { $crate::print_line(format_args!($($arg)*)) };
}

/// Declare the program's entry point: `fn(handle_count, argument) -> u32`,
/// returning the exit status.
#[macro_export]
macro_rules! main {
    ($f:path) => {
        #[no_mangle]
        extern "C" fn _start(handles: u64, arg: *const u8, len: u64) -> ! {
            // The kernel copied this into our memory before we started.
            let arg = unsafe { core::slice::from_raw_parts(arg, len as usize) };
            let f: fn(usize, &'static [u8]) -> u32 = $f;
            $crate::sys::exit(f(handles as usize, arg))
        }
    };
}

/// Exit status of a program that panicked.
pub const STATUS_PANIC: u32 = 101;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("panicked: {info}");
    sys::exit(STATUS_PANIC)
}
