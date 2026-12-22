//! The fuel gauge in Apple's battery pack, a Smart Battery (SBS) device on the power I2C bus.
//! It is an `SMBus` part: keep the bus at 100 kHz while it answers.

use embedded_hal_async::i2c::I2c;

/// The Smart Battery address.
pub const ADDRESS: u8 = 0x0B;

const VOLTAGE: u8 = 0x09;
const CURRENT: u8 = 0x0A;
const STATE_OF_CHARGE: u8 = 0x0D;
const CHARGING_CURRENT: u8 = 0x14;
const CHARGING_VOLTAGE: u8 = 0x15;

/// The gauge's readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Readings {
    /// Pack voltage.
    pub voltage_mv: u16,
    /// Pack current, positive while charging.
    pub current_ma: i16,
    /// Charge left, 0 to 100 %.
    pub percent: u8,
    /// The charge current the pack asks for.
    pub wanted_current_ma: u16,
    /// The charge voltage the pack asks for.
    pub wanted_voltage_mv: u16,
}

/// The gauge on an I2C bus.
#[derive(Debug)]
pub struct Gauge<I> {
    i2c: I,
}

impl<I: I2c> Gauge<I> {
    /// Wraps the bus.
    pub const fn new(i2c: I) -> Self {
        Self { i2c }
    }

    /// Reads the pack.
    ///
    /// # Errors
    /// When the gauge does not answer: another pack, or none.
    pub async fn read(&mut self) -> Result<Readings, I::Error> {
        Ok(Readings {
            voltage_mv: self.word(VOLTAGE).await?,
            current_ma: self.word(CURRENT).await?.cast_signed(),
            percent: u8::try_from(self.word(STATE_OF_CHARGE).await?).unwrap_or(u8::MAX).min(100),
            wanted_current_ma: self.word(CHARGING_CURRENT).await?,
            wanted_voltage_mv: self.word(CHARGING_VOLTAGE).await?,
        })
    }

    /// `SMBus` words come low byte first.
    async fn word(&mut self, command: u8) -> Result<u16, I::Error> {
        let mut value = [0; 2];
        self.i2c.write_read(ADDRESS, &[command], &mut value).await?;
        Ok(u16::from_le_bytes(value))
    }
}
