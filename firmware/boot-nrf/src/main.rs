//! The bootloader of the nRF52840, for the core board and the dongle.
//!
//! It swaps the program that runs and the one that an update left, if there is one, and starts what is then in the
//! first place. When a new program didn't say that it works before the next restart, it swaps them back.
#![no_std]
#![no_main]

use core::{cell::RefCell, panic::PanicInfo};

use deck_core::update::{NRF_WATCHDOG_TICKS, NRF52840 as LAYOUT};
use defmt_rtt as _;
use embassy_boot_nrf::{BootLoader, BootLoaderConfig, WatchdogFlash};
use embassy_embedded_hal::flash::partition::BlockingPartition;
use embassy_nrf::{
    Peripherals,
    nvmc::Nvmc,
    wdt::{self, HaltConfig},
};
use embassy_sync::blocking_mutex::{Mutex, raw::NoopRawMutex};
use embedded_storage::nor_flash::ReadNorFlash as _;

#[cortex_m_rt::entry]
fn main() -> ! {
    #[expect(
        unsafe_code,
        reason = "nobody else has them, and starting the chip's clocks is the program's business"
    )]
    // SAFETY: this runs once, and drops them before the program starts.
    let p = unsafe { Peripherals::steal() };
    let mut config = wdt::Config::default();
    config.timeout_ticks = NRF_WATCHDOG_TICKS;
    config.action_during_debug_halt = HaltConfig::Pause;

    let mut flash = Nvmc::new(p.NVMC);
    let loader = if is_swap_due(&mut flash) {
        // A new program that hangs is stopped by the watchdog, and the next start brings the old one back. The
        // self-tests don't know the watchdog, so it stays off otherwise.
        let flash = Mutex::<NoopRawMutex, _>::new(RefCell::new(WatchdogFlash::start(flash, p.WDT, config)));
        BootLoader::<4_096>::try_prepare(BootLoaderConfig {
            active: BlockingPartition::new(&flash, LAYOUT.active, LAYOUT.active_size),
            dfu: BlockingPartition::new(&flash, LAYOUT.next, LAYOUT.next_size()),
            state: BlockingPartition::new(&flash, LAYOUT.state, LAYOUT.active.saturating_sub(LAYOUT.state)),
        })
        // The watchdog restarts the chip, and the swap goes on where it was.
        .unwrap_or_else(|_| halt())
    } else {
        BootLoader
    };
    #[expect(unsafe_code, reason = "a jump to another program")]
    // SAFETY: the program is linked for this address, and nothing of this one goes on.
    unsafe {
        loader.load(LAYOUT.base.saturating_add(LAYOUT.active))
    }
}

/// Whether a new program waits, or is on trial.
fn is_swap_due(flash: &mut Nvmc<'_>) -> bool {
    /// What an update writes in the first word.
    const SWAP: [u8; 4] = [0xF0; 4];
    let mut word = [0; 4];
    flash.read(LAYOUT.state, &mut word).is_ok() && word == SWAP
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
