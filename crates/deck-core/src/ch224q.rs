//! Driver for the CH224Q USB-PD sink controllers, one per USB-C port, each on its own I2C bus.
//!
//! A CH224Q is powered by its port: with nothing plugged in it does not answer.

use embedded_hal_async::i2c::I2c;

/// The I2C address set by the CFG1 resistor.
pub const ADDRESS: u8 = 0x22;

const STATUS: u8 = 0x09;
const VOLTAGE: u8 = 0x0A;
const CURRENT: u8 = 0x50;

/// The voltages this board may ask for. The chip also offers 28 V, PPS and AVS: the board's input path is rated
/// for 20 V, so they can't be written from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Voltage {
    /// 5 V.
    V5,
    /// 9 V.
    V9,
    /// 12 V.
    V12,
    /// 15 V.
    V15,
    /// 20 V, what the chip asks for by itself.
    V20,
}

impl Voltage {
    const fn code(self) -> u8 {
        match self {
            Self::V5 => 0,
            Self::V9 => 1,
            Self::V12 => 2,
            Self::V15 => 3,
            Self::V20 => 4,
        }
    }
}

/// How the source on a port identified itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Source {
    /// A USB-PD contract, with the most current the source gives at its voltage.
    PowerDelivery {
        /// The contract's current.
        max_ma: u16,
    },
    /// A BC1.2 or Quick Charge brick.
    Brick,
    /// Power, but no protocol answered.
    Unknown,
}

/// A CH224Q on its own I2C bus.
#[derive(Debug)]
pub struct Ch224q<I> {
    i2c: I,
}

impl<I: I2c> Ch224q<I> {
    /// Wraps the bus.
    pub const fn new(i2c: I) -> Self {
        Self { i2c }
    }

    /// Reads what is plugged into the port.
    ///
    /// # Errors
    /// When the chip does not answer, which is what an empty port looks like.
    pub async fn source(&mut self) -> Result<Source, I::Error> {
        let status = self.read(STATUS).await?;
        if status & (1 << 3) != 0 {
            let max_ma = u16::from(self.read(CURRENT).await?).saturating_mul(50);
            Ok(Source::PowerDelivery { max_ma })
        } else if status & 0b111 != 0 {
            Ok(Source::Brick)
        } else {
            Ok(Source::Unknown)
        }
    }

    /// Asks the source for another voltage.
    ///
    /// # Errors
    /// When the chip does not answer.
    pub async fn request(&mut self, voltage: Voltage) -> Result<(), I::Error> {
        self.i2c.write(ADDRESS, &[VOLTAGE, voltage.code()]).await
    }

    async fn read(&mut self, register: u8) -> Result<u8, I::Error> {
        let mut value = [0];
        self.i2c.write_read(ADDRESS, &[register], &mut value).await?;
        Ok(u8::from_be_bytes(value))
    }
}
