//! The bootloader of the Touch Bar's RP2354A.
//!
//! It swaps the program that runs and the one that an update left, if there is one, and starts what is then in the
//! first place. When a new program didn't say that it works before the next restart, it swaps them back.
#![no_std]
#![no_main]

use core::{cell::RefCell, panic::PanicInfo};

use deck_core::update::RP2354A as LAYOUT;
use defmt_rtt as _;
use embassy_boot_rp::{BootLoader, BootLoaderConfig, State, WatchdogFlash};
use embassy_embedded_hal::flash::partition::BlockingPartition;
use embassy_rp::{
    config::Config,
    flash::{Blocking, Flash},
    peripherals::FLASH,
};
use embassy_sync::blocking_mutex::{Mutex, raw::NoopRawMutex};
use embassy_time::Duration;

/// All of the chip's flash.
const FLASH_SIZE: usize = 2 * 1024 * 1024;
/// The program feeds it from here on. The chip's limit is 16 s.
const WATCHDOG: Duration = Duration::from_secs(10);

#[cortex_m_rt::entry]
fn main() -> ! {
    let mut p = embassy_rp::init(Config::default());
    let loader = if is_swap_due(&mut Flash::new_blocking(p.FLASH.reborrow())) {
        // A new program that hangs is stopped by the watchdog, and the next start brings the old one back. The
        // self-tests don't know the watchdog, so it stays off otherwise.
        let flash = WatchdogFlash::<FLASH_SIZE>::start(p.FLASH, p.WATCHDOG, WATCHDOG);
        let flash = Mutex::<NoopRawMutex, _>::new(RefCell::new(flash));
        BootLoader::<4_096>::try_prepare(BootLoaderConfig {
            active: BlockingPartition::new(&flash, LAYOUT.active, LAYOUT.active_size),
            dfu: BlockingPartition::new(&flash, LAYOUT.next, LAYOUT.next_size()),
            state: BlockingPartition::new(&flash, LAYOUT.state, LAYOUT.active.saturating_sub(LAYOUT.state)),
        })
        // The watchdog restarts the chip, and the swap goes on where it was.
        .unwrap_or_else(|_| halt())
    } else {
        BootLoader { state: State::Boot }
    };
    #[expect(unsafe_code, reason = "a jump to another program")]
    // SAFETY: the program is linked for this address, and nothing of this one goes on.
    unsafe {
        loader.load(LAYOUT.base.saturating_add(LAYOUT.active))
    }
}

/// Whether a new program waits, or is on trial.
fn is_swap_due(flash: &mut Flash<'_, FLASH, Blocking, FLASH_SIZE>) -> bool {
    /// What an update writes first.
    const SWAP: u8 = 0xF0;
    let mut byte = [0];
    flash.blocking_read(LAYOUT.state, &mut byte).is_ok() && byte == [SWAP]
}

fn halt() -> ! {
    loop {
        cortex_m::asm::nop();
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    halt()
}
