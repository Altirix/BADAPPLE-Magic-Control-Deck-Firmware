//! The touch panel's pins and program.

use deck_core::{
    panel::Shape,
    selftest::Model,
    touch::{self, Contacts, Controller, Fingers, Glass, Tracker},
};
use embassy_rp::{
    gpio::{Input, Output},
    peripherals::PIO0,
    pio_programs::spi::{self, Spi},
    spi::Async,
};
use embassy_time::{Delay, Timer};

use crate::board::TouchPort;

/// Apple's firmware for the controller of each bar, from `firmware/touchbar/touch-firmware-*.bin`. Empty if the
/// file was not there when this was built: it is not in the repository, because it is Apple's.
static FIRMWARE_A1990: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/touch-firmware-a1990.bin"));
static FIRMWARE_A2141: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/touch-firmware-a2141.bin"));
/// This bar's calibration, from `touch-calibration.bin`. The controller also runs without.
static CALIBRATION: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/touch-calibration.bin"));

/// Failures in a row after which the controller is restarted.
const MAX_FAILURES: u8 = 3;

/// What can go wrong with the touch panel.
pub type Error = touch::Error<spi::Error>;

/// The touch panel.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct Touch {
    controller:
        Controller<Spi<'static, PIO0, 0, Async>, Output<'static>, Output<'static>, Input<'static>, Delay>,
    clock_reset_l: Output<'static>,
    model: Model,
    tracker: Tracker,
    failures: u8,
}

impl Touch {
    /// Takes the pins. The controller stays in reset until [`Self::start`].
    #[must_use]
    pub fn new(port: TouchPort, model: Model) -> Self {
        Self {
            controller: Controller::new(port.spi, port.select_l, port.reset_l, port.int_l, Delay),
            clock_reset_l: port.clock_reset_l,
            model,
            tracker: Tracker::new(Glass::of(model), Shape::of(model)),
            failures: 0,
        }
    }

    /// Changes to the bar of another model. It needs a [`Self::start`], because the firmware is another one too.
    pub fn fit(&mut self, model: Model) {
        self.model = model;
        self.tracker = Tracker::new(Glass::of(model), Shape::of(model));
    }

    /// Starts or restarts the controller. Returns the contacts that were down and must be forgotten.
    ///
    /// # Errors
    /// When the controller does not answer or this build has no firmware for it.
    pub async fn start(&mut self) -> Result<Contacts, Error> {
        // The panel's 32 kHz clock has a reset of its own. Apple's device tree lists the clock as the controller's
        // power-up step, apart from its reset: taken here is that it must run first.
        self.clock_reset_l.set_high();
        Timer::after_millis(5).await;
        self.failures = 0;
        let forgotten = self.tracker.cancel();
        let firmware = match self.model {
            Model::A1990 => FIRMWARE_A1990,
            Model::A2141 => FIRMWARE_A2141,
        };
        self.controller.start(firmware, CALIBRATION).await?;
        Ok(forgotten)
    }

    /// Waits for the controller to have a report. Can be cancelled, unlike [`Self::read`].
    ///
    /// # Errors
    /// None in practice: the pins can't fail.
    pub async fn wait(&mut self) -> Result<(), Error> {
        self.controller.wait().await
    }

    /// Reads what the contacts did. After repeated failures it restarts the controller.
    ///
    /// # Errors
    /// When a restart fails. Call [`Self::start`] to try again.
    pub async fn read(&mut self) -> Result<Contacts, Error> {
        match self.fingers().await {
            Ok(Some(fingers)) => {
                self.failures = 0;
                Ok(self.tracker.report(&fingers))
            }
            Ok(None) => Ok(Contacts::new()),
            Err(error) => {
                defmt::warn!("touch panel: {}", error);
                self.failures = self.failures.saturating_add(1);
                if self.failures < MAX_FAILURES { Ok(Contacts::new()) } else { self.start().await }
            }
        }
    }

    /// Reads a report as the controller gives it, for finding out the size and direction of the glass.
    ///
    /// # Errors
    /// When the report makes no sense.
    pub async fn fingers(&mut self) -> Result<Option<Fingers>, Error> {
        self.controller.read().await
    }
}
