//! The fuel gauge in Apple's battery pack, a Smart Battery (SBS) device on the power I2C bus.
//! It is an `SMBus` part: keep the bus at 100 kHz while it answers.

use embedded_hal_async::i2c::I2c;

/// The Smart Battery address.
pub const ADDRESS: u8 = 0x0B;

const TEMPERATURE: u8 = 0x08;
const VOLTAGE: u8 = 0x09;
const CURRENT: u8 = 0x0A;
const STATE_OF_CHARGE: u8 = 0x0D;
const FULL_CAPACITY: u8 = 0x10;
const MINUTES_TO_EMPTY: u8 = 0x12;
const MINUTES_TO_FULL: u8 = 0x13;
const CHARGING_CURRENT: u8 = 0x14;
const CHARGING_VOLTAGE: u8 = 0x15;
const STATUS: u8 = 0x16;

/// The gauge's alarms, from its status word. Default: none, also when the gauge doesn't say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Alarms(u16);

impl Alarms {
    /// Over-charged, terminate charge, over-temperature.
    const STOP_CHARGING: u16 = (1 << 15) | (1 << 14) | (1 << 12);
    const STOP_DISCHARGING: u16 = 1 << 11;

    /// Takes the alarms from the status word.
    #[must_use]
    pub const fn from_status(status: u16) -> Self {
        Self(status & (Self::STOP_CHARGING | Self::STOP_DISCHARGING))
    }

    /// Whether the pack wants no more charge. Also set when it is full.
    #[must_use]
    pub const fn stop_charging(self) -> bool {
        self.0 & Self::STOP_CHARGING != 0
    }

    /// Whether the pack is about to run empty.
    #[must_use]
    pub const fn stop_discharging(self) -> bool {
        self.0 & Self::STOP_DISCHARGING != 0
    }
}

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
    /// Temperature in tenths of a degree Celsius, if the gauge gives a likely one.
    pub temperature_dc: Option<i16>,
    /// What the pack holds when full, if the gauge says.
    pub full_mah: Option<u16>,
    /// Minutes until empty at the present load, if the gauge can tell.
    pub minutes_to_empty: Option<u16>,
    /// Minutes until full, if the gauge can tell.
    pub minutes_to_full: Option<u16>,
    /// The pack's alarms.
    pub alarms: Alarms,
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
            // Only these may be missing: without them the limits are stricter, and the pack still counts as Apple's.
            temperature_dc: self.word(TEMPERATURE).await.ok().and_then(celsius),
            full_mah: self.word(FULL_CAPACITY).await.ok().filter(|&mah| mah != 0),
            minutes_to_empty: self.word(MINUTES_TO_EMPTY).await.ok().filter(|&time| time != u16::MAX),
            minutes_to_full: self.word(MINUTES_TO_FULL).await.ok().filter(|&time| time != u16::MAX),
            alarms: self.word(STATUS).await.map(Alarms::from_status).unwrap_or_default(),
        })
    }

    /// `SMBus` words come low byte first.
    async fn word(&mut self, command: u8) -> Result<u16, I::Error> {
        let mut value = [0; 2];
        self.i2c.write_read(ADDRESS, &[command], &mut value).await?;
        Ok(u16::from_le_bytes(value))
    }
}

/// Tenths of a kelvin to tenths of a degree Celsius. `None` for what no pack in use can have.
fn celsius(tenths_kelvin: u16) -> Option<i16> {
    let tenths = i16::try_from(tenths_kelvin).ok()?.checked_sub(2_731)?;
    (-400..=1_200).contains(&tenths).then_some(tenths)
}
