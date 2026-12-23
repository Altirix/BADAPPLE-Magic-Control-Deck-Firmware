//! The status LED.

use embassy_futures::select::{Either, select};
use embassy_nrf::gpio::Output;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::Timer;

/// What the LED tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub enum Light {
    /// Starting up: on.
    Starting,
    /// All is well: off.
    Running,
    /// The battery test waits for the charger to be unplugged: slow, even blinks.
    Unplug,
    /// Something is wrong: this many blinks, a pause, and again.
    Trouble(Trouble),
}

/// The blink codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub enum Trouble {
    /// 2 blinks: the charger does not answer.
    Charger,
    /// 3 blinks: the battery does not fit the resistor that sets the cell count, or is flat.
    Battery,
    /// 4 blinks: the battery is plugged in backwards.
    ReversedBattery,
    /// 5 blinks: only one of the A2141's two keyboard expanders answers.
    Keyboard,
    /// 6 blinks: charging stopped to protect the battery.
    Charging,
}

impl Trouble {
    const fn blinks(self) -> u8 {
        match self {
            Self::Charger => 2,
            Self::Battery => 3,
            Self::ReversedBattery => 4,
            Self::Keyboard => 5,
            Self::Charging => 6,
        }
    }
}

static LIGHT: Signal<CriticalSectionRawMutex, Light> = Signal::new();

/// Changes what the LED shows.
pub fn show(light: Light) {
    LIGHT.signal(light);
}

/// Drives the LED.
#[embassy_executor::task]
pub async fn run(mut led: Output<'static>) -> ! {
    let mut light = Light::Starting;
    loop {
        // The same light again must not start its pattern over: long ones would never end.
        let change = async {
            loop {
                let next = LIGHT.wait().await;
                if next != light {
                    return next;
                }
            }
        };
        let shine = async {
            loop {
                pattern(&mut led, light).await;
            }
        };
        let Either::First(next) = select(change, shine).await;
        light = next;
    }
}

async fn pattern(led: &mut Output<'static>, light: Light) {
    match light {
        Light::Starting => {
            led.set_high();
            core::future::pending::<()>().await;
        }
        Light::Running => {
            led.set_low();
            core::future::pending::<()>().await;
        }
        Light::Unplug => {
            led.set_high();
            Timer::after_secs(1).await;
            led.set_low();
            Timer::after_secs(1).await;
        }
        Light::Trouble(trouble) => {
            for _ in 0..trouble.blinks() {
                led.set_high();
                Timer::after_millis(150).await;
                led.set_low();
                Timer::after_millis(250).await;
            }
            Timer::after_millis(1_200).await;
        }
    }
}
