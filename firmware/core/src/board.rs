//! The core board: which pin does what, and the level each one starts at.
//!
//! This is the only file that names pins. `cargo test` checks the table against the board's netlist.

use embassy_nrf::{
    Peri, Peripherals, bind_interrupts, buffered_uarte,
    gpio::{AnyPin, Input, Level, Output, OutputDrive, Pin as _, Port, Pull},
    pac::{
        self,
        gpio::vals::{Dir, Input as InputBuffer, Pull as PullDown, Sense},
        spim::vals::Enable as SpimEnable,
        uarte::vals::Enable as UarteEnable,
    },
    peripherals, saadc, spim, twim,
};

use crate::{
    i2c::{Bus, PdBuses},
    rails::Rails,
};

bind_interrupts!(
    /// The interrupts and what handles them. The radio's and USB's are in each program: Bluetooth takes over some.
    pub struct Irqs {
        TWISPI0 => twim::InterruptHandler<peripherals::TWISPI0>;
        TWISPI1 => twim::InterruptHandler<peripherals::TWISPI1>;
        SPI2 => spim::InterruptHandler<peripherals::SPI2>;
        UARTE0 => buffered_uarte::InterruptHandler<peripherals::UARTE0>;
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
    pd_right_b_sda: P0_02 = "PD_RB_SDA",
    pd_right_b_scl: P0_28 = "PD_RB_SCL",
    pd_right_a_sda: P0_30 = "PD_RA_SDA",
    pd_right_a_scl: P0_31 = "PD_RA_SCL",
    pd_left_a_sda: P0_03 = "PD_LA_SDA",
    pd_left_a_scl: P1_14 = "PD_LA_SCL",
    pd_left_b_sda: P0_06 = "PD_LB_SDA",
    pd_left_b_scl: P0_05 = "PD_LB_SCL",
    link_rx: P0_07 = "LINK_NRF_RX",
    link_tx: P1_08 = "LINK_NRF_TX",
    link_irq: P0_27 = "LINK_IRQ",
    trackpad_enable: P0_11 = "TPAD_SPI_EN",
    trackpad_clock: P0_14 = "TPAD_SPI_CLK",
    trackpad_int_l: P0_15 = "TPAD_SPI_INT_L",
    trackpad_mosi: P0_16 = "TPAD_SPI_MOSI",
    trackpad_select_l: P0_21 = "TPAD_SPI_CS_L",
    trackpad_miso: P0_24 = "TPAD_SPI_MISO",
    trackpad_wake_l: P1_09 = "TPAD_KBD_WAKE_L",
    power_sda: P0_20 = "I2C_PWR_SDA",
    power_scl: P1_00 = "I2C_PWR_SCL",
    led: P0_23 = "LED_STATUS",
    button_l: P0_26 = "PWR_BTN_L",
    haptic_enable: P1_02 = "HAPTIC_EN",
    charger_int_l: P1_04 = "CHG_INT_L",
    charge_enable_l: P1_05 = "CHG_CE_L",
    peripherals_enable: P1_07 = "PERIPH_EN",
    key_light: P1_10 = "KBDLED_PWM",
    touch_bar_enable: P1_11 = "DFR_PWR_EN",
    touch_bar_bootsel_l: P1_12 = "RP_BOOTSEL_L",
    touch_bar_run: P1_13 = "RP_RUN",
}

/// The board after reset: every rail off, charging off, the Touch Bar held in reset.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct Board {
    /// The charger, the gauge and the A2141's keyboard expanders.
    pub power_bus: Bus<'static, peripherals::TWISPI0>,
    /// One USB-PD controller for each port, each on a bus of its own.
    pub pd: PdBuses,
    /// The switched supplies.
    pub rails: Rails,
    /// The charger's interrupt, a short low pulse.
    pub charger_int: Input<'static>,
    /// The power button, low when pressed.
    pub button: Input<'static>,
    /// The status LED.
    pub led: Output<'static>,
    /// The trackpad, and on an A1990 the keyboard.
    pub trackpad: TrackpadPort,
    /// The serial link to the Touch Bar.
    pub link: LinkPort,
    /// The A2141's keyboard light.
    pub key_light: KeyLightPort,
    /// USB, on right port A.
    pub usb: Peri<'static, peripherals::USBD>,
    /// The radio.
    pub radio: Peri<'static, peripherals::RADIO>,
    /// The analogue converter.
    pub adc: Peri<'static, peripherals::SAADC>,
    /// What Bluetooth needs, the chip's own flash included.
    pub bluetooth: fw_nrf::bluetooth::Parts,
    /// The watchdog.
    pub watchdog: Peri<'static, peripherals::WDT>,
}

/// The trackpad's pins and its SPI controller.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct TrackpadPort {
    pub(crate) spi: Peri<'static, peripherals::SPI2>,
    pub(crate) clock: Peri<'static, AnyPin>,
    pub(crate) mosi: Peri<'static, AnyPin>,
    pub(crate) miso: Peri<'static, AnyPin>,
    pub(crate) select_l: Peri<'static, AnyPin>,
    pub(crate) enable: Peri<'static, AnyPin>,
    pub(crate) int_l: Peri<'static, AnyPin>,
}

/// The Touch Bar link's pins and its serial port.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct LinkPort {
    pub(crate) uart: Peri<'static, peripherals::UARTE0>,
    pub(crate) timer: Peri<'static, peripherals::TIMER1>,
    pub(crate) ppi: (Peri<'static, peripherals::PPI_CH0>, Peri<'static, peripherals::PPI_CH1>),
    pub(crate) ppi_group: Peri<'static, peripherals::PPI_GROUP0>,
    pub(crate) rx: Peri<'static, AnyPin>,
    pub(crate) tx: Peri<'static, AnyPin>,
}

/// The keyboard light's pin and its PWM.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct KeyLightPort {
    pub(crate) pwm: Peri<'static, peripherals::PWM0>,
    pub(crate) pin: Peri<'static, AnyPin>,
}

impl Board {
    /// Puts every pin at its resting level and hands out the parts.
    #[must_use]
    pub fn new(p: Peripherals) -> Self {
        let pins = take_pins!(p);
        let resting = Resting {
            low: [
                number(&pins.trackpad_clock),
                number(&pins.trackpad_mosi),
                number(&pins.trackpad_select_l),
                number(&pins.trackpad_enable),
                number(&pins.link_tx),
                number(&pins.key_light),
            ],
            pulled_down: [
                number(&pins.trackpad_miso),
                number(&pins.trackpad_int_l),
                number(&pins.trackpad_wake_l),
                number(&pins.link_rx),
                number(&pins.link_irq),
            ],
        };
        resting.apply();
        Self {
            rails: Rails::new(
                pins.peripherals_enable,
                pins.touch_bar_enable,
                pins.haptic_enable,
                pins.touch_bar_run,
                pins.touch_bar_bootsel_l,
                pins.charge_enable_l,
                resting,
            ),
            power_bus: Bus::power(p.TWISPI0, pins.power_sda, pins.power_scl),
            pd: PdBuses::new(
                p.TWISPI1,
                [
                    (pins.pd_left_a_sda, pins.pd_left_a_scl),
                    (pins.pd_left_b_sda, pins.pd_left_b_scl),
                    (pins.pd_right_a_sda, pins.pd_right_a_scl),
                    (pins.pd_right_b_sda, pins.pd_right_b_scl),
                ],
            ),
            charger_int: Input::new(pins.charger_int_l, Pull::Up),
            button: Input::new(pins.button_l, Pull::Up),
            led: Output::new(pins.led, Level::Low, OutputDrive::Standard),
            trackpad: TrackpadPort {
                spi: p.SPI2,
                clock: pins.trackpad_clock,
                mosi: pins.trackpad_mosi,
                miso: pins.trackpad_miso,
                select_l: pins.trackpad_select_l,
                enable: pins.trackpad_enable,
                int_l: pins.trackpad_int_l,
            },
            link: LinkPort {
                uart: p.UARTE0,
                timer: p.TIMER1,
                ppi: (p.PPI_CH0, p.PPI_CH1),
                ppi_group: p.PPI_GROUP0,
                rx: pins.link_rx,
                tx: pins.link_tx,
            },
            key_light: KeyLightPort { pwm: p.PWM0, pin: pins.key_light },
            usb: p.USBD,
            radio: p.RADIO,
            adc: p.SAADC,
            bluetooth: fw_nrf::bluetooth_parts!(p),
            watchdog: p.WDT,
        }
    }
}

/// Sets which level of the charger's interrupt and of the power button wakes the chip from being off.
pub(crate) fn wake_on(charger_int: Sense, button: Sense) {
    // CHG_INT_L and PWR_BTN_L.
    pac::P1.pin_cnf(4).modify(|pin| pin.set_sense(charger_int));
    pac::P0.pin_cnf(26).modify(|pin| pin.set_sense(button));
}

/// Stops charging and the haptic boost at once, when nothing else may work any more.
///
/// Without a debugger the watchdog soon resets the chip, which does the same. With one it stands still, and the charger
/// would go on with its own defaults.
pub(crate) fn make_safe() {
    // CHG_CE_L and HAPTIC_EN.
    pac::P1.outset().write(|out| out.set_pin(5, true));
    pac::P1.outclr().write(|out| out.set_pin(2, true));
}

/// The pins to chips whose supplies are switched, by number: port 1 starts at 32.
///
/// While those are off, a high level would feed them through their inputs, and an open input here would float.
pub(crate) struct Resting {
    low: [u8; 6],
    pulled_down: [u8; 5],
}

impl Resting {
    /// Takes the pins from their drivers, if they have them, and puts them at rest.
    pub(crate) fn apply(&self) {
        pac::SPIM2.enable().write(|spi| spi.set_enable(SpimEnable::Disabled));
        pac::UARTE0.enable().write(|uart| uart.set_enable(UarteEnable::Disabled));
        pac::PWM0.enable().write(|pwm| pwm.set_enable(false));
        for pin in self.low {
            let (port, pin) = register(pin);
            port.outclr().write(|out| out.set_pin(pin, true));
            port.pin_cnf(pin).write(|config| config.set_dir(Dir::Output));
        }
        for pin in self.pulled_down {
            let (port, pin) = register(pin);
            port.pin_cnf(pin).write(|config| {
                config.set_input(InputBuffer::Connect);
                config.set_pull(PullDown::Pulldown);
            });
        }
    }
}

fn number(pin: &Peri<'static, AnyPin>) -> u8 {
    match pin.port() {
        Port::Port0 => pin.pin(),
        Port::Port1 => pin.pin().saturating_add(32),
    }
}

fn register(pin: u8) -> (pac::gpio::Gpio, usize) {
    if pin < 32 { (pac::P0, usize::from(pin)) } else { (pac::P1, usize::from(pin.saturating_sub(32))) }
}
