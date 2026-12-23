//! The core board: pins, buses, rails and tasks. The rules they follow are in `deck-core`, where the host tests
//! can reach them.
//!
//! `src/bin/deck.rs` is the program, `src/bin/battery-test.rs` the same with a battery test, `src/bin/deck-selftest.rs` the initialisation tests, and
//! `src/bin/try-*.rs` try one part each by hand.
#![no_std]

use core::panic::PanicInfo;

pub mod app;
pub mod bench;
pub mod bluetooth;
pub mod board;
pub mod i2c;
pub mod keyboard;
pub mod led;
pub mod link;
pub mod power;
pub mod rails;
pub mod settings;
pub mod start;
pub mod storage;
pub mod trackpad;
pub mod update;

/// Prints the reason, and ends in a fault that `probe-rs` shows the calls for.
///
/// `panic-probe` does the same, but would leave the charger on while a debugger holds the chip.
#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    cortex_m::interrupt::disable();
    board::make_safe();
    defmt::error!("{}", defmt::Display2Format(info));
    cortex_m::asm::udf()
}
