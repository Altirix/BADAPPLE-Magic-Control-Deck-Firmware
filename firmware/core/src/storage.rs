//! Keeps the settings in the chip's flash.

use deck_core::{
    settings::{self, Settings},
    store::Store,
};
use embassy_futures::select::{Either, select};
use embassy_nrf::{Peri, nvmc::Nvmc, peripherals};
use embassy_time::{Duration, Timer};

use crate::app::SAVE;

/// Where the settings are: the last two pages, which `memory.x` keeps free.
const START: u32 = 0x000F_E000;
/// How long the settings must stay the same before they are written.
///
/// Every step of the light would wear the flash
/// otherwise. It is no longer than the power button is held to switch off, so nothing is lost then.
pub const SETTLE: Duration = Duration::from_secs(2);

type SettingsStore = Store<Nvmc<'static>, Settings>;

/// The settings' place in flash.
#[expect(missing_debug_implementations, reason = "holds a peripheral, which has no state to print")]
pub struct Storage(SettingsStore);

impl Storage {
    /// Takes the flash controller.
    #[must_use]
    pub fn new(flash: Peri<'static, peripherals::NVMC>) -> Self {
        Self(Store::new(Nvmc::new(flash), START, settings::VERSION))
    }

    /// The settings kept, or the defaults.
    pub fn load(&mut self) -> Settings {
        match self.0.load() {
            Ok(Some(settings)) => settings,
            Ok(None) => {
                defmt::info!("no settings kept: using the defaults");
                Settings::default()
            }
            Err(error) => {
                defmt::error!("reading the settings: {}", error);
                Settings::default()
            }
        }
    }
}

/// Writes the settings when they have changed. An erase stops the chip for 85 ms, once in 64 changes.
#[embassy_executor::task]
pub async fn run(mut storage: Storage) -> ! {
    loop {
        let mut settings = SAVE.wait().await;
        while let Either::First(newer) = select(SAVE.wait(), Timer::after(SETTLE)).await {
            settings = newer;
        }
        if let Err(error) = storage.0.save(&settings) {
            defmt::error!("keeping the settings: {}", error);
        }
    }
}
