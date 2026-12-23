//! What the self-test and the `try-` programs share: powering up safely, and printing what is touched.
//!
//! Charging and the haptic boost stay off, and no port is asked for another voltage.

use deck_core::{
    applespi::Event,
    bq25792::Bq25792,
    gauge::Gauge,
    keyboard::matrix::{Contacts, Matrix},
    power::{Pack, StartUp},
    selftest::{Model, PowerBus},
};
use defmt::{error, info, warn};
use embassy_nrf::{gpio::Input, peripherals};
use embassy_sync::mutex::Mutex;
use embassy_time::{Delay, Timer};
use static_cell::StaticCell;

use crate::{
    i2c::{Bus, Device, SharedBus},
    rails::Rails,
    trackpad::Trackpad,
};

/// Frees the power bus if a reset left it stuck, and lets several drivers share it.
///
/// # Panics
/// When called twice.
pub async fn share(mut bus: Bus<'static, peripherals::TWISPI0>) -> &'static SharedBus {
    static BUS: StaticCell<SharedBus> = StaticCell::new();
    if !bus.is_idle().await {
        bus.free().await;
    }
    BUS.init(Mutex::new(bus))
}

/// Switches on the trackpad's and keyboard's supply if the battery and the charger's settings fit, as `deck` does.
///
/// Returns the battery, too. `None` when they don't, or when the model can't be told: the log says why.
pub async fn power_up(bus: &'static SharedBus, rails: &mut Rails) -> Option<(Model, Pack)> {
    let mut charger = Bq25792::new(Device::new(bus));
    let (cells, now) = match (charger.cells().await, charger.measure(&mut Delay).await) {
        (Ok(cells), Ok(now)) => (cells, now),
        (Err(problem), _) | (_, Err(problem)) => {
            error!("the charger does not answer, so the rails stay off: {}", problem);
            return None;
        }
    };
    let gauge = Gauge::new(Device::new(bus)).read().await.ok();
    let found = StartUp::decide(Pack::identify(cells, gauge.as_ref()), now.vbat_mv);
    let Some(pack) = found.pack() else {
        error!("the battery and the charger's settings don't fit, so the rails stay off: {}, {}", found, now);
        return None;
    };
    rails.peripherals_on().await;
    match PowerBus::scan(&mut Device::new(bus)).await.model() {
        Ok(model) => {
            info!("this is an {}, {}", model, found);
            Some((model, pack))
        }
        Err(reason) => {
            error!("only one keyboard expander answers: {}", reason);
            None
        }
    }
}

/// Prints everything the trackpad's controller sends: fingers, clicks, and an A1990's keys.
pub async fn print_trackpad(trackpad: &mut Trackpad) {
    loop {
        if let Some(event) = next_event(trackpad).await {
            info!("trackpad: {}", event);
        }
    }
}

/// Waits for the trackpad's next event. `None` after a damaged one, which is printed.
pub async fn next_event(trackpad: &mut Trackpad) -> Option<Event> {
    trackpad.wait().await;
    match trackpad.read().await {
        Ok(event) => Some(event),
        Err(problem) => {
            warn!("trackpad: {}", problem);
            Timer::after_millis(200).await;
            None
        }
    }
}

/// Prints the crossing of every key pressed on an A2141: what `A2141_LAYOUT` is to be filled in from. The caps-lock
/// light is on while any key is down.
pub async fn print_matrix(matrix: &mut Matrix<Device>) {
    let mut before = Contacts::OPEN;
    loop {
        match matrix.scan().await {
            Ok(now) if now != before => {
                for (y, x) in now.closed() {
                    info!("key: A2141_LAYOUT[{}][{}]", y, x);
                }
                info!("key: modifiers {=u8:03b}", now.modifiers);
                before = now;
                if let Err(problem) = matrix.set_caps_led(now != Contacts::OPEN).await {
                    warn!("caps-lock light: {}", problem);
                }
            }
            Ok(_) => {}
            Err(problem) => {
                warn!("keyboard: {}", problem);
                Timer::after_millis(200).await;
            }
        }
        Timer::after_millis(20).await;
    }
}

/// Prints every press and release of the power button.
pub async fn print_button(button: &mut Input<'static>) {
    loop {
        button.wait_for_low().await;
        info!("power button pressed");
        Timer::after_millis(20).await;
        button.wait_for_high().await;
        info!("power button released");
        Timer::after_millis(20).await;
    }
}
