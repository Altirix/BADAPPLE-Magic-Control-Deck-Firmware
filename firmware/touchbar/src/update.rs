//! Takes new firmware for this chip from the core.

use deck_core::update::{Answer, NoRelay, Part, Permission, RP2354A, Request, TRIAL_MS, Updater};
use embassy_embedded_hal::{adapter::BlockingAsync, flash::partition::Partition};
use embassy_rp::{
    Peri,
    flash::{Blocking, Flash},
    peripherals::{FLASH, WATCHDOG},
    watchdog::Watchdog,
};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, mutex::Mutex};
use embassy_time::{Duration, Instant};
use static_cell::StaticCell;

/// All of the chip's flash.
const FLASH_SIZE: usize = 2 * 1024 * 1024;
/// How long the program may hang.
const PATIENCE: Duration = Duration::from_secs(10);

/// The chip hears and shows nothing while it writes.
type ChipFlash = BlockingAsync<Flash<'static, FLASH, Blocking, FLASH_SIZE>>;
type Place = Partition<'static, NoopRawMutex, ChipFlash>;

/// Takes updates, and keeps the watchdog quiet. The bootloader starts it before it tries a new program.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct Updates {
    updater: Updater<Place, Place, NoRelay>,
    watchdog: Watchdog,
    has_heard: bool,
    /// This program has shown that it works.
    has_passed: bool,
}

impl Updates {
    /// Starts the watchdog.
    ///
    /// # Panics
    /// When called twice.
    #[must_use]
    pub fn new(flash: Peri<'static, FLASH>, watchdog: Peri<'static, WATCHDOG>) -> Self {
        static SHARED: StaticCell<Mutex<NoopRawMutex, ChipFlash>> = StaticCell::new();
        let flash = SHARED.init(Mutex::new(BlockingAsync::new(Flash::new_blocking(flash))));
        let next = Partition::new(flash, RP2354A.next, RP2354A.next_size());
        let state = Partition::new(flash, RP2354A.state, RP2354A.active.saturating_sub(RP2354A.state));
        let mut watchdog = Watchdog::new(watchdog);
        watchdog.pause_on_debug(true);
        watchdog.start(PATIENCE);
        // The core has asked someone.
        let updater = Updater::new(Part::TouchBar, next, state, NoRelay, Permission::Always);
        Self { updater, watchdog, has_heard: false, has_passed: false }
    }

    /// The core talks to this program.
    pub const fn heard(&mut self) {
        self.has_heard = true;
    }

    /// Keeps the watchdog quiet. Notes that this program works, once it has run for a while and the core talks to it.
    pub async fn tick(&mut self) {
        self.watchdog.feed(PATIENCE);
        if self.has_passed || !self.has_heard || Instant::now().as_millis() < TRIAL_MS {
            return;
        }
        self.has_passed = true;
        if let Err(problem) = self.updater.passed_trial().await {
            defmt::error!("noting that this program works: {}", problem);
        }
    }

    /// Acts on a request, and returns the answer if one is due.
    pub async fn handle(&mut self, request: Request) -> Option<Answer> {
        self.updater.handle(request, Instant::now().as_millis()).await
    }

    /// A new program waits for a restart.
    #[must_use]
    pub const fn must_restart(&self) -> bool {
        self.updater.must_restart()
    }

    /// Restarts the chip.
    pub fn restart(&mut self) {
        self.watchdog.trigger_reset();
    }
}
