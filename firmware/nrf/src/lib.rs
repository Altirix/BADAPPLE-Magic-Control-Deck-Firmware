//! What the core board and the dongle share. Both carry the same nRF52840, wired the same way: no DC/DC
//! inductors, no 32.768 kHz crystal.
#![no_std]

pub mod bluetooth;
pub mod checks;
pub mod mailbox;
pub mod radio;
pub mod update;
pub mod usb;

use deck_core::update::NRF_WATCHDOG_TICKS;
use embassy_nrf::{
    Peri, Peripherals,
    config::{Config, HfclkSource, LfclkSource, Reg0Voltage},
    interrupt::{Interrupt, InterruptExt as _, Priority},
    pac, peripherals,
    wdt::{self, HaltConfig, WatchdogHandle},
};

/// How the chip gets its supply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub enum Supply {
    /// 3.3 V on VDD and VDDH: the core.
    External,
    /// 5 V on VDDH, and the chip's own regulator makes 3.3 V: the dongle. The setting is written once to the
    /// chip's configuration memory, and the chip then resets by itself.
    Internal,
}

/// Starts the chip: the 32 MHz crystal, the RC oscillator for the low-frequency clock, both DC/DC converters off.
#[must_use]
pub fn start(supply: Supply) -> Peripherals {
    let mut config = Config::default();
    config.hfclk_source = HfclkSource::ExternalXtal;
    config.lfclk_source = LfclkSource::InternalRC;
    // No inductors are fitted: turning a converter on browns the chip out.
    config.dcdc.reg0 = false;
    config.dcdc.reg1 = false;
    config.dcdc.reg0_voltage = match supply {
        Supply::External => None,
        Supply::Internal => Some(Reg0Voltage::_3V3),
    };
    // The radio's interrupts must be able to interrupt all others.
    config.gpiote_interrupt_priority = Priority::P3;
    config.time_interrupt_priority = Priority::P3;
    let peripherals = embassy_nrf::init(config);
    for interrupt in [
        Interrupt::TWISPI0,
        Interrupt::TWISPI1,
        Interrupt::SPI2,
        Interrupt::UARTE0,
        Interrupt::SAADC,
        Interrupt::USBD,
    ] {
        interrupt.set_priority(Priority::P3);
    }
    calibrate_rc();
    peripherals
}

/// Starts the watchdog, or takes it over from the bootloader, which starts it with the same settings before it tries a
/// new program.
#[must_use]
pub fn watchdog(peripheral: Peri<'static, peripherals::WDT>) -> Option<WatchdogHandle> {
    let mut config = wdt::Config::default();
    config.timeout_ticks = NRF_WATCHDOG_TICKS;
    config.action_during_debug_halt = HaltConfig::Pause;
    if let Ok((_, [handle])) = wdt::Watchdog::try_new::<_, 1>(peripheral, config) {
        Some(handle)
    } else {
        defmt::error!("the watchdog already runs with other settings");
        None
    }
}

/// Trims the RC oscillator against the crystal, which takes about 16 ms. The Bluetooth controller repeats it by itself.
fn calibrate_rc() {
    pac::CLOCK.events_done().write_value(0);
    pac::CLOCK.tasks_cal().write_value(1);
    // Nothing may find it half done. The limit is for a crystal that does not run: `checks::clocks` tells.
    for _ in 0..1_000 {
        if pac::CLOCK.events_done().read() != 0 {
            break;
        }
        cortex_m::asm::delay(3_200);
    }
    pac::CLOCK.events_done().write_value(0);
}

/// Why the chip last started, and clears it: the bits add up otherwise.
#[must_use]
pub fn take_reset_reasons() -> pac::power::regs::Resetreas {
    let reasons = pac::POWER.resetreas().read();
    pac::POWER.resetreas().write_value(reasons);
    reasons
}

/// Keeps, while the chip is off, whether it went off because the battery was empty.
pub fn remember_empty(empty: bool) {
    pac::POWER.gpregret2().write(|register| register.set_gpregret(u8::from(empty)));
}

/// What [`remember_empty`] kept, and forgets it. False after the supply was gone.
#[must_use]
pub fn take_empty() -> bool {
    let empty = pac::POWER.gpregret2().read().gpregret() == 1;
    remember_empty(false);
    empty
}
