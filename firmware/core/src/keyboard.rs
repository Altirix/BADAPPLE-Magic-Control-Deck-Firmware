//! The A2141's keyboard: the matrix behind two expanders, and the light.

use deck_core::keyboard::{
    debounce::Debouncer,
    matrix::{A2141_LAYOUT, Matrix},
};
use embassy_nrf::pwm::{DutyCycle, SimpleConfig, SimplePwm};
use embassy_time::{Ticker, Timer};
use fw_nrf::usb::CAPS_LOCK;

use crate::{board::KeyLightPort, i2c::Device, input, settings};

/// Counts of the 16 MHz clock in one period: 8 kHz.
const LIGHT_PERIOD: u16 = 2_000;

/// Scans the keyboard for good.
#[embassy_executor::task]
pub async fn run(mut matrix: Matrix<Device>) -> ! {
    loop {
        if let Err(error) = scan(&mut matrix).await {
            defmt::warn!("the keyboard's expanders stopped answering: {}", error);
        }
        input::keyboard(deck_core::keyboard::KeySet::EMPTY);
        Timer::after_millis(100).await;
    }
}

async fn scan(
    matrix: &mut Matrix<Device>,
) -> Result<(), <Device as embedded_hal_async::i2c::ErrorType>::Error> {
    matrix.init().await?;
    let mut debouncer = Debouncer::<{ settings::DEBOUNCE_SCANS }>::new();
    let mut ticker = Ticker::every(settings::SCAN_PERIOD);
    loop {
        let contacts = matrix.scan().await?;
        // Keep the last state while the keys held can't be told apart.
        if !contacts.is_ambiguous() {
            input::keyboard(debouncer.update(&contacts).keys(&A2141_LAYOUT));
        }
        if let Some(on) = CAPS_LOCK.try_take() {
            matrix.set_caps_led(on).await?;
        }
        ticker.next().await;
    }
}

/// The A2141's keyboard light. Dropping it switches it off.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct KeyLight {
    pwm: SimplePwm<'static>,
}

impl KeyLight {
    /// Takes the pin. The light is off until [`KeyLight::set`].
    #[must_use]
    pub fn new(port: KeyLightPort) -> Self {
        let mut config = SimpleConfig::default();
        config.max_duty = LIGHT_PERIOD;
        config.prescaler = embassy_nrf::pwm::Prescaler::Div1;
        let mut light = Self { pwm: SimplePwm::new_1ch(port.pwm, port.pin, &config) };
        light.set(0);
        light
    }

    /// Sets the brightness.
    pub fn set(&mut self, level: u8) {
        let on = u32::from(LIGHT_PERIOD).saturating_mul(u32::from(level)) / 255;
        self.pwm.set_duty(0, DutyCycle::inverted(u16::try_from(on).unwrap_or(0)));
    }
}

/// Sets the light and keeps it.
#[embassy_executor::task]
pub async fn light(port: KeyLightPort) {
    let mut light = KeyLight::new(port);
    light.set(settings::KEY_LIGHT);
    core::future::pending::<()>().await;
}
