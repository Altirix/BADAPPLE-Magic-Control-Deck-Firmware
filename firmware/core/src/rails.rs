//! The switched supplies, and the order they must be switched in.

use embassy_nrf::{
    Peri,
    gpio::{AnyPin, Level, Output, OutputDrive},
};
use embassy_time::Timer;

use crate::board::Resting;

/// The supplies, the Touch Bar controller's reset and the charger's enable.
#[expect(missing_debug_implementations, reason = "holds pins, which have no state to print")]
pub struct Rails {
    peripherals: Output<'static>,
    touch_bar: Output<'static>,
    haptic: Output<'static>,
    /// Open drain: pulled up on the Touch Bar board.
    touch_bar_run: Output<'static>,
    /// Open drain, and never driven high: it leads to a pin that must not see a voltage while the chip is off.
    _touch_bar_bootsel_l: Output<'static>,
    charge_l: Output<'static>,
    resting: Resting,
}

impl Rails {
    pub(crate) fn new(
        peripherals: Peri<'static, AnyPin>,
        touch_bar: Peri<'static, AnyPin>,
        haptic: Peri<'static, AnyPin>,
        touch_bar_run: Peri<'static, AnyPin>,
        touch_bar_bootsel_l: Peri<'static, AnyPin>,
        charge_enable_l: Peri<'static, AnyPin>,
        resting: Resting,
    ) -> Self {
        let off = |pin| Output::new(pin, Level::Low, OutputDrive::Standard);
        let open_drain = |pin, level| Output::new(pin, level, OutputDrive::Standard0Disconnect1);
        Self {
            peripherals: off(peripherals),
            touch_bar: off(touch_bar),
            haptic: off(haptic),
            touch_bar_run: open_drain(touch_bar_run, Level::Low),
            _touch_bar_bootsel_l: open_drain(touch_bar_bootsel_l, Level::High),
            charge_l: Output::new(charge_enable_l, Level::High, OutputDrive::Standard),
            resting,
        }
    }

    /// Switches on 3.3 V and 5 V for the trackpad and the keyboard.
    pub async fn peripherals_on(&mut self) {
        self.peripherals.set_high();
        Timer::after_millis(20).await;
    }

    /// Switches on the Touch Bar board and lets its controller start.
    pub async fn touch_bar_on(&mut self) {
        if self.touch_bar.is_set_high() {
            return;
        }
        self.touch_bar_run.set_low();
        self.touch_bar.set_high();
        // The display's supply switch has no slew control: let the rails settle first.
        Timer::after_millis(10).await;
        self.touch_bar_run.set_high();
    }

    /// Switches on the 10 V boost for the trackpad's clicks. Only for own packs of one or two cells.
    pub fn haptic_boost_on(&mut self) {
        self.haptic.set_high();
    }

    /// Lets the charger charge, or not. Its registers have a say too.
    pub fn allow_charging(&mut self, allowed: bool) {
        self.charge_l.set_level(if allowed { Level::Low } else { Level::High });
    }

    /// Switches everything off, in the order the hardware notes give. The trackpad, the link and the keyboard light
    /// can't be used after this.
    pub fn all_off(&mut self) {
        self.charge_l.set_high();
        self.touch_bar_run.set_low();
        self.haptic.set_low();
        // Before the supplies: a pin still high would feed the chips behind it.
        self.resting.apply();
        self.touch_bar.set_low();
        self.peripherals.set_low();
    }
}
