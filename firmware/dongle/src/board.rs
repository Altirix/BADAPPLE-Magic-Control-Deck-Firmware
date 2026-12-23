//! The dongle's pins. `cargo test` checks the table against the board's netlist.

use embassy_nrf::{
    Peri, Peripherals, bind_interrupts,
    gpio::{AnyPin, Level, Output, OutputDrive},
    peripherals, saadc,
};

bind_interrupts!(
    /// The interrupts and what handles them. The radio's and USB's are in each program.
    pub struct Irqs {
        SAADC => saadc::InterruptHandler;
    }
);

/// Writes the struct and the way to fill it from one table.
macro_rules! pins {
    ($($name:ident: $pin:ident = $net:literal,)+) => {
        /// The pins, by function.
        struct Pins {
            $(#[doc = concat!("Net `", $net, "`.")] $name: Peri<'static, AnyPin>,)+
        }

        macro_rules! take_pins {
            ($p:ident) => { Pins { $($name: $p.$pin.into(),)+ } };
        }
    };
}

pins! {
    led: P1_04 = "LED_STATUS",
}

/// The dongle after reset.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct Board {
    /// The LED.
    pub led: Output<'static>,
    /// USB.
    pub usb: Peri<'static, peripherals::USBD>,
    /// What Bluetooth needs, the chip's own flash included.
    pub bluetooth: fw_nrf::bluetooth::Parts,
    /// The radio, for its test.
    pub radio: Peri<'static, peripherals::RADIO>,
    /// The watchdog.
    pub watchdog: Peri<'static, peripherals::WDT>,
    /// The analogue converter.
    pub adc: Peri<'static, peripherals::SAADC>,
}

impl Board {
    /// Hands out the parts.
    #[must_use]
    pub fn new(p: Peripherals) -> Self {
        let pins = take_pins!(p);
        Self {
            led: Output::new(pins.led, Level::Low, OutputDrive::Standard),
            usb: p.USBD,
            bluetooth: fw_nrf::bluetooth_parts!(p),
            radio: p.RADIO,
            watchdog: p.WDT,
            adc: p.SAADC,
        }
    }
}
