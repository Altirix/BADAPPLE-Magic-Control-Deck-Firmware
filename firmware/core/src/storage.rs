//! Keeps the settings and the Bluetooth pairings in the chip's flash.

use deck_core::{
    settings::{self, Settings},
    store::Store,
};
use embassy_futures::select::{Either3, select3};
use embassy_sync::{blocking_mutex::raw::ThreadModeRawMutex, signal::Signal};
use embassy_time::{Duration, Instant, Timer};
use fw_nrf::bluetooth::{FlashPart, SharedFlash};
use serde::{Serialize, de::DeserializeOwned};

use crate::{
    app::SAVE,
    bluetooth::{self, Bonds, SAVE_BONDS},
};

/// The last four pages, which `memory.x` keeps free: two for the pairings, two for the settings.
const BONDS: Store<Bonds, { bluetooth::BONDS_RECORD }> = Store::new(0x000F_C000, bluetooth::BONDS_VERSION);
const SETTINGS: Store<Settings> = Store::new(0x000F_E000, settings::VERSION);
/// How long the settings must stay the same before they are written.
///
/// Every step of the light would wear the flash otherwise. It is no longer than the power button is held to switch off, so nothing is lost then.
const SETTLE: Duration = Duration::from_secs(2);

/// The settings were written, or that failed.
pub static SETTINGS_KEPT: Signal<ThreadModeRawMutex, ()> = Signal::new();

/// The chip's flash.
#[expect(missing_debug_implementations, reason = "holds a peripheral, which has no state to print")]
pub struct Storage(FlashPart);

impl Storage {
    /// Takes the flash.
    #[must_use]
    pub const fn new(flash: &'static SharedFlash) -> Self {
        Self(fw_nrf::update::all_of(flash))
    }

    /// The settings kept, or the defaults.
    pub async fn settings(&mut self) -> Settings {
        self.load(&SETTINGS, "settings").await
    }

    /// The Bluetooth pairings kept, or none.
    pub async fn bonds(&mut self) -> Bonds {
        self.load(&BONDS, "pairings").await
    }

    async fn load<T: Default + Serialize + DeserializeOwned, const RECORD: usize>(
        &mut self,
        store: &Store<T, RECORD>,
        what: &str,
    ) -> T {
        match store.load(&mut self.0).await {
            Ok(Some(value)) => return value,
            Ok(None) => defmt::info!("no {} kept: using the defaults", what),
            Err(error) => defmt::error!("reading the {}: {}", what, error),
        }
        T::default()
    }

    async fn save<T: Serialize + DeserializeOwned, const RECORD: usize>(
        &mut self,
        store: &Store<T, RECORD>,
        what: &str,
        value: &T,
    ) {
        if let Err(error) = store.save(&mut self.0, value).await {
            defmt::error!("keeping the {}: {}", what, error);
        }
    }
}

/// Writes the pairings at once when they change, and the settings once they have settled.
#[embassy_executor::task]
pub async fn run(mut storage: Storage) -> ! {
    let mut waiting: Option<(Settings, Instant)> = None;
    loop {
        let settled = async {
            match waiting {
                Some((_, at)) => Timer::at(at).await,
                None => core::future::pending().await,
            }
        };
        match select3(SAVE.wait(), SAVE_BONDS.wait(), settled).await {
            Either3::First(settings) => waiting = Some((settings, Instant::now().saturating_add(SETTLE))),
            Either3::Second(bonds) => storage.save(&BONDS, "pairings", &bonds).await,
            Either3::Third(()) => {
                if let Some((settings, _)) = waiting.take() {
                    storage.save(&SETTINGS, "settings", &settings).await;
                    SETTINGS_KEPT.signal(());
                }
            }
        }
    }
}
