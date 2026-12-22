//! The I2C buses. Every transfer has a time limit, and a bus left stuck by a reset is freed.

use embassy_nrf::{
    Peri,
    gpio::{AnyPin, Input, Level, Output, OutputDrive, Pull},
    interrupt::typelevel::Binding,
    peripherals,
    twim::{self, Error, Frequency, Instance, Twim},
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use embassy_time::{Duration, Timer, with_timeout};
use embedded_hal_async::i2c::{ErrorType, I2c, Operation};

use crate::board::Irqs;

/// The power bus, shared by the tasks.
pub type SharedBus = Mutex<CriticalSectionRawMutex, Bus<'static, peripherals::TWISPI0>>;
/// One user of the power bus.
pub type Device = embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice<
    'static,
    CriticalSectionRawMutex,
    Bus<'static, peripherals::TWISPI0>,
>;

/// Longer than any transfer here takes, at 100 kHz.
const TIME_LIMIT: Duration = Duration::from_millis(10);
/// More than any driver writes at once. The chip can't send from flash, so writes go through a buffer.
const LONGEST_WRITE: usize = 16;

/// The USB-C ports, in the order [`PdBuses`] has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub enum Port {
    /// Left port A, the Touch Bar controller's USB.
    LeftA,
    /// Left port B.
    LeftB,
    /// Right port A, this chip's USB.
    RightA,
    /// Right port B.
    RightB,
}

impl Port {
    /// Every port.
    pub const ALL: [Self; 4] = [Self::LeftA, Self::LeftB, Self::RightA, Self::RightB];
}

/// An I2C bus. The controller only holds the pins during a transfer.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct Bus<'d, T: Instance> {
    controller: Peri<'d, T>,
    sda: Peri<'d, AnyPin>,
    scl: Peri<'d, AnyPin>,
    frequency: Frequency,
    /// The four PD buses have no pull-ups on the board. The power bus has strong ones.
    pull_ups: bool,
}

impl Bus<'static, peripherals::TWISPI0> {
    pub(crate) const fn power(
        controller: Peri<'static, peripherals::TWISPI0>,
        sda: Peri<'static, AnyPin>,
        scl: Peri<'static, AnyPin>,
    ) -> Self {
        Self { controller, sda, scl, frequency: Frequency::K100, pull_ups: false }
    }

    /// Runs the bus at 400 kHz. Only without an Apple pack: its gauge takes 100 kHz at most.
    pub const fn go_fast(&mut self) {
        self.frequency = Frequency::K400;
    }
}

impl<T: Instance> Bus<'_, T> {
    /// Whether both lines are high, as they are when nobody talks.
    pub async fn is_idle(&mut self) -> bool {
        let pull = if self.pull_ups { Pull::Up } else { Pull::None };
        let (sda, scl) = (Input::new(self.sda.reborrow(), pull), Input::new(self.scl.reborrow(), pull));
        Timer::after_micros(20).await;
        sda.is_high() && scl.is_high()
    }

    /// Clocks out the rest of a byte a device was sending when this chip was reset, then sends a stop.
    pub async fn free(&mut self) {
        let open_drain = OutputDrive::Standard0Disconnect1;
        let mut scl = Output::new(self.scl.reborrow(), Level::High, open_drain);
        for _ in 0..9 {
            scl.set_low();
            Timer::after_micros(10).await;
            scl.set_high();
            Timer::after_micros(10).await;
        }
        scl.set_low();
        let mut sda = Output::new(self.sda.reborrow(), Level::Low, open_drain);
        Timer::after_micros(10).await;
        scl.set_high();
        Timer::after_micros(10).await;
        sda.set_high();
        Timer::after_micros(10).await;
    }

    async fn transfer(&mut self, address: u8, operations: &mut [Operation<'_>]) -> Result<(), Error>
    where
        Irqs: Binding<T::Interrupt, twim::InterruptHandler<T>>,
    {
        let mut config = twim::Config::default();
        config.frequency = self.frequency;
        config.sda_pullup = self.pull_ups;
        config.scl_pullup = self.pull_ups;
        config.sda_high_drive = !self.pull_ups;
        config.scl_high_drive = !self.pull_ups;
        let mut buffer = [0; LONGEST_WRITE];
        // Built anew for every transfer: when the time runs out, dropping it is what stops the controller.
        let mut twim = Twim::new(
            self.controller.reborrow(),
            Irqs,
            self.sda.reborrow(),
            self.scl.reborrow(),
            config,
            &mut buffer,
        );
        with_timeout(TIME_LIMIT, twim.transaction(address, operations)).await.unwrap_or(Err(Error::Timeout))
    }
}

impl<T: Instance> ErrorType for Bus<'_, T> {
    type Error = Error;
}

impl<T: Instance> I2c for Bus<'_, T>
where
    Irqs: Binding<T::Interrupt, twim::InterruptHandler<T>>,
{
    async fn transaction(&mut self, address: u8, operations: &mut [Operation<'_>]) -> Result<(), Error> {
        let result = self.transfer(address, operations).await;
        if result == Err(Error::Timeout) {
            self.free().await;
        }
        result
    }
}

/// The buses of the four USB-PD controllers, which share one I2C controller.
///
/// They all have the same address. A CH224Q only has power while its port has.
#[expect(missing_debug_implementations, reason = "holds peripherals, which have no state to print")]
pub struct PdBuses {
    controller: Peri<'static, peripherals::TWISPI1>,
    pins: [(Peri<'static, AnyPin>, Peri<'static, AnyPin>); 4],
}

impl PdBuses {
    pub(crate) const fn new(
        controller: Peri<'static, peripherals::TWISPI1>,
        pins: [(Peri<'static, AnyPin>, Peri<'static, AnyPin>); 4],
    ) -> Self {
        Self { controller, pins }
    }

    /// The bus of one port. Use it only while there is power on the input: its pull-ups would otherwise feed a
    /// controller that is off.
    pub const fn port(&mut self, port: Port) -> Bus<'_, peripherals::TWISPI1> {
        let [left_a, left_b, right_a, right_b] = &mut self.pins;
        let (sda, scl) = match port {
            Port::LeftA => left_a,
            Port::LeftB => left_b,
            Port::RightA => right_a,
            Port::RightB => right_b,
        };
        Bus {
            controller: self.controller.reborrow(),
            sda: sda.reborrow(),
            scl: scl.reborrow(),
            frequency: Frequency::K100,
            pull_ups: true,
        }
    }
}
