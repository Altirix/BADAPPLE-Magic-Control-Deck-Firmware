//! The Touch Bar board: which pin does what, and the level each one starts at.
//!
//! This is the only file that names pins. `cargo test` checks the table against the board's netlist.

use embassy_rp::{
    Peri, Peripherals, bind_interrupts,
    config::Config,
    dma,
    gpio::{Drive, Flex, Input, Level, Output, Pull, SlewRate},
    i2c::{self, I2c},
    pac::{self, pads::vals::VoltageSelect},
    peripherals::{self, DMA_CH0, DMA_CH1, DMA_CH2, I2C0, PIO0, UART1},
    pio::{self, Pio},
    pio_programs::spi::Spi,
    spi,
    uart::{self, BufferedUart},
};
use static_cell::StaticCell;

use deck_core::link::BAUD;

bind_interrupts!(
    struct Irqs {
        UART1_IRQ => uart::BufferedInterruptHandler<UART1>;
        I2C0_IRQ => i2c::InterruptHandler<I2C0>;
        PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
        DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>,
            dma::InterruptHandler<DMA_CH2>;
    }
);

/// The touch panel's clock. Linux runs the same controller at 11.5 MHz.
const TOUCH_CLOCK: u32 = 8_000_000;

/// The display's DMA channel by number, for the checksum hardware: `DMA_CH0`, as given out below.
pub(crate) const DISPLAY_CHANNEL: u8 = 0;

// The display's lanes by number, for the change between low-power and high-speed mode: it takes less time than the
// pin drivers do. `cargo test` checks these too.

/// `DSI_LP_CLK`, as a bit of the GPIO registers.
pub(crate) const CLOCK_LOW: u32 = 1 << 9;
/// `DSI_LP_D0P`.
pub(crate) const POSITIVE_LOW: u32 = 1 << 10;
/// `DSI_LP_D0N`.
pub(crate) const NEGATIVE_LOW: u32 = 1 << 11;
/// `DSI_HS_CLKP` and `DSI_HS_CLKN`.
pub(crate) const CLOCK_HIGH: [usize; 2] = [12, 13];
/// `DSI_HS_D0P` and `DSI_HS_D0N`.
pub(crate) const DATA_HIGH: [usize; 2] = [14, 15];

/// Writes the struct and the way to fill it from one table.
macro_rules! pins {
    ($($name:ident: $pin:ident = $net:literal,)+) => {
        /// The pins, by function.
        #[expect(dead_code, reason = "names every pin on the board, also those of parts without a driver yet")]
        struct Pins {
            $(#[doc = concat!("Net `", $net, "`.")] $name: Peri<'static, peripherals::$pin>,)+
        }

        macro_rules! take_pins {
            ($p:ident) => { Pins { $($name: $p.$pin,)+ } };
        }
    };
}

pins! {
    display_reset_l: PIN_0 = "DFR_DISP_RESET_L",
    display_int: PIN_1 = "DFR_DISP_INT",
    link_spare: PIN_2 = "LINK_SPARE_1V8",
    link_irq: PIN_3 = "LINK_IRQ_1V8",
    link_tx: PIN_4 = "LINK_RP_TX_1V8",
    link_rx: PIN_5 = "LINK_RP_RX_1V8",
    display_tearing: PIN_8 = "DFR_DISP_TE",
    dsi_low_clock: PIN_9 = "DSI_LP_CLK",
    dsi_low_positive: PIN_10 = "DSI_LP_D0P",
    dsi_low_negative: PIN_11 = "DSI_LP_D0N",
    dsi_high_clock_positive: PIN_12 = "DSI_HS_CLKP",
    dsi_high_clock_negative: PIN_13 = "DSI_HS_CLKN",
    dsi_high_positive: PIN_14 = "DSI_HS_D0P",
    dsi_high_negative: PIN_15 = "DSI_HS_D0N",
    touch_mosi: PIN_16 = "DFR_TOUCH_MOSI",
    touch_select_l: PIN_17 = "DFR_TOUCH_CS_L",
    touch_reserved: PIN_18 = "DFR_TOUCH_RSVD",
    touch_reset_l: PIN_19 = "DFR_TOUCH_RESET_L",
    panel_sda: PIN_20 = "DFR_I2C_SDA",
    panel_scl: PIN_21 = "DFR_I2C_SCL",
    display_vsync: PIN_22 = "DFR_DISP_VSYNC",
    lid_open_l: PIN_23 = "DFR_LID_OPEN_L",
    touch_rom_protect: PIN_24 = "DFR_TOUCH_ROM_WC",
    touch_clock_reset_l: PIN_25 = "DFR_TOUCH_CLK32K_RESET_L",
    touch_int_l: PIN_26 = "DFR_TOUCH_INT_L",
    touch_clock: PIN_27 = "DFR_TOUCH_CLK",
    touch_miso: PIN_28 = "DFR_TOUCH_MISO",
    touch_detect: PIN_29 = "DFR_TOUCH_PANEL_DETECT",
}

/// The board after reset.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct Board {
    /// The serial port to the nRF52840.
    pub link: BufferedUart,
    /// The I2C bus the display and the touch panel share.
    pub panel_bus: I2c<'static, I2C0, i2c::Async>,
    /// The display's pins.
    pub display: DisplayPort,
    /// The touch panel, in reset.
    pub touch: TouchPort,
    /// Goes to the touch panel, and nowhere else.
    pub touch_detect: Peri<'static, peripherals::PIN_29>,
    /// The flash, for updates.
    pub flash: Peri<'static, peripherals::FLASH>,
    /// The watchdog.
    pub watchdog: Peri<'static, peripherals::WATCHDOG>,
    /// Held at their levels for as long as the program runs.
    _held: Held,
}

/// The display's pins.
#[expect(missing_debug_implementations, reason = "holds pins, which have no state to print")]
pub struct DisplayPort {
    pub(crate) reset_l: Output<'static>,
    /// The tearing signal: a pulse for each refresh.
    pub(crate) tearing: Input<'static>,
    /// Both wires of the clock lane. Low-power mode has no clock: it stays high.
    pub(crate) clock: Output<'static>,
    /// The high-speed drivers. They share the lanes with the low-power ones and float until they are needed.
    pub(crate) high_speed: [Flex<'static>; 4],
    /// Feeds the high-speed serialiser.
    pub(crate) channel: dma::Channel<'static>,
    pub(crate) positive: Output<'static>,
    pub(crate) negative: Output<'static>,
}

/// The touch panel's pins.
#[expect(missing_debug_implementations, reason = "holds pins, which have no state to print")]
pub struct TouchPort {
    pub(crate) spi: Spi<'static, PIO0, 0, spi::Async>,
    pub(crate) select_l: Output<'static>,
    pub(crate) reset_l: Output<'static>,
    pub(crate) clock_reset_l: Output<'static>,
    pub(crate) int_l: Input<'static>,
}

struct Held {
    /// Low is "open": the Touch Bar is on.
    _lid_open_l: Output<'static>,
    /// The write protection of the touch panel's memory, pulled up on the board: it stays on.
    _touch_rom_protect: Input<'static>,
}

/// Starts the chip.
///
/// The I/O bank runs at 1.8 V: its input thresholds must be set before any pin is read. The flash is at 3.3 V, so
/// its bank keeps the default.
///
/// # Panics
/// When called twice.
#[must_use]
pub fn start() -> Board {
    static RX: StaticCell<[u8; 256]> = StaticCell::new();
    static TX: StaticCell<[u8; 128]> = StaticCell::new();

    let p: Peripherals = embassy_rp::init(Config::default());
    pac::PADS_BANK0.voltage_select().write(|bank| bank.set_voltage_select(VoltageSelect::_1V8));
    let pins = take_pins!(p);

    let mut uart_config = uart::Config::default();
    uart_config.baudrate = BAUD;
    let link = BufferedUart::new(
        p.UART1,
        pins.link_tx,
        pins.link_rx,
        Irqs,
        TX.init([0; 128]),
        RX.init([0; 256]),
        uart_config,
    );
    let panel_bus = I2c::new_async(p.I2C0, pins.panel_scl, pins.panel_sda, Irqs, i2c::Config::default());

    // Each drives a resistor to the lane, both clock wires' on one pin: 20 mA.
    let lane = |mut pin: Output<'static>| {
        pin.set_drive_strength(Drive::_12mA);
        pin
    };
    let high_speed = |mut pin: Flex<'static>| {
        pin.set_drive_strength(Drive::_12mA);
        pin.set_slew_rate(SlewRate::Fast);
        pin
    };

    let mut pio = Pio::new(p.PIO0, Irqs);
    // Mode 0, as in Linux.
    let mut spi_config = spi::Config::default();
    spi_config.frequency = TOUCH_CLOCK;
    let touch_spi = Spi::new(
        &mut pio.common,
        pio.sm0,
        pins.touch_clock,
        pins.touch_mosi,
        pins.touch_miso,
        p.DMA_CH1,
        p.DMA_CH2,
        Irqs,
        spi_config,
    );
    Board {
        flash: p.FLASH,
        watchdog: p.WATCHDOG,
        link,
        panel_bus,
        display: DisplayPort {
            reset_l: Output::new(pins.display_reset_l, Level::Low),
            tearing: Input::new(pins.display_tearing, Pull::None),
            clock: lane(Output::new(pins.dsi_low_clock, Level::High)),
            positive: lane(Output::new(pins.dsi_low_positive, Level::High)),
            negative: lane(Output::new(pins.dsi_low_negative, Level::High)),
            high_speed: [
                high_speed(Flex::new(pins.dsi_high_clock_positive)),
                high_speed(Flex::new(pins.dsi_high_clock_negative)),
                high_speed(Flex::new(pins.dsi_high_positive)),
                high_speed(Flex::new(pins.dsi_high_negative)),
            ],
            channel: dma::Channel::new(p.DMA_CH0, Irqs),
        },
        touch: TouchPort {
            spi: touch_spi,
            select_l: Output::new(pins.touch_select_l, Level::High),
            reset_l: Output::new(pins.touch_reset_l, Level::Low),
            clock_reset_l: Output::new(pins.touch_clock_reset_l, Level::Low),
            int_l: Input::new(pins.touch_int_l, Pull::None),
        },
        touch_detect: pins.touch_detect,
        _held: Held {
            _lid_open_l: Output::new(pins.lid_open_l, Level::Low),
            _touch_rom_protect: Input::new(pins.touch_rom_protect, Pull::None),
        },
    }
}
