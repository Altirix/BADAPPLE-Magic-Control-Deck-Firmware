//! Driver for the BQ25792 battery charger (core board U201).
//!
//! The setters refuse anything the board can't take, and three things have no setter on purpose
//! (hardware notes, `power.md`): the cell count, the minimum system voltage, and the VAC pull-downs.

use embedded_hal_async::{delay::DelayNs, i2c::I2c};

/// The charger's fixed I2C address.
pub const ADDRESS: u8 = 0x6B;

/// Register addresses.
mod reg {
    pub(super) const CHARGE_VOLTAGE: u8 = 0x01;
    pub(super) const CHARGE_CURRENT: u8 = 0x03;
    pub(super) const INPUT_VOLTAGE: u8 = 0x05;
    pub(super) const INPUT_CURRENT: u8 = 0x06;
    pub(super) const RECHARGE: u8 = 0x0A;
    pub(super) const TIMERS: u8 = 0x0E;
    pub(super) const CONTROL_0: u8 = 0x0F;
    pub(super) const CONTROL_1: u8 = 0x10;
    pub(super) const CONTROL_2: u8 = 0x11;
    pub(super) const CONTROL_5: u8 = 0x14;
    pub(super) const STATUS_0: u8 = 0x1B;
    pub(super) const STATUS_1: u8 = 0x1C;
    pub(super) const STATUS_3: u8 = 0x1E;
    pub(super) const FAULT_0: u8 = 0x20;
    pub(super) const FAULT_1: u8 = 0x21;
    pub(super) const ADC_CONTROL: u8 = 0x2E;
    pub(super) const IBAT_ADC: u8 = 0x33;
    pub(super) const VBUS_ADC: u8 = 0x35;
    pub(super) const VBAT_ADC: u8 = 0x3B;
    pub(super) const VSYS_ADC: u8 = 0x3D;
    pub(super) const PART: u8 = 0x48;
}

const EN_CHG: u8 = 1 << 5;
const WD_RST: u8 = 1 << 3;
const WATCHDOG_MASK: u8 = 0b111;
const FORCE_INDET: u8 = 1 << 7;
const AUTO_INDET: u8 = 1 << 6;
const CHARGE_TIMER_MASK: u8 = 0b110;
const EN_IBAT: u8 = 1 << 5;
const ADC_EN: u8 = 1 << 7;
/// One conversion of every channel at 12 bits, then the converter turns itself off.
const ADC_ONE_SHOT: u8 = ADC_EN | (1 << 6) | (0b11 << 4);
/// Polls of `ADC_EN`, 5 ms apart, before a conversion counts as hung.
const ADC_POLLS: u8 = 60;

/// What can go wrong talking to the charger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error<E> {
    /// The I2C transfer failed.
    Bus(E),
    /// The part number register held something other than a BQ25792 or BQ25798.
    WrongPart(u8),
    /// The value asked for is outside what this board allows.
    OutOfRange,
    /// The ADC did not finish a conversion in time.
    AdcTimeout,
}

impl<E> From<E> for Error<E> {
    fn from(error: E) -> Self {
        Self::Bus(error)
    }
}

/// Cells in series, as the charger read them from the PROG resistor at power-on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Cells {
    /// One cell.
    One,
    /// Two cells.
    Two,
    /// Three cells.
    Three,
    /// Four cells. No build of the board has this: a wrong PROG resistor.
    Four,
}

impl Cells {
    const fn from_register(value: u8) -> Self {
        match value >> 6 {
            0 => Self::One,
            1 => Self::Two,
            2 => Self::Three,
            _ => Self::Four,
        }
    }

    /// The number of cells.
    #[must_use]
    pub const fn count(self) -> u16 {
        match self {
            Self::One => 1,
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
        }
    }
}

/// The part fitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Part {
    /// BQ25792, the part on the order.
    Bq25792,
    /// BQ25798, its pin-compatible sibling.
    Bq25798,
}

/// Where the charge cycle is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ChargeState {
    /// Not charging.
    Idle,
    /// Trickle, pre-charge or fast charge.
    Charging,
    /// Constant voltage or top-off: nearly full.
    Finishing,
    /// Charge terminated, the pack is full.
    Done,
    /// A code the datasheet reserves.
    Reserved,
}

/// The status and fault registers, decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[expect(clippy::struct_excessive_bools, reason = "each is a bit of its own in the charger")]
pub struct Status {
    /// A source is present on `VCHG_IN`.
    pub vbus_present: bool,
    /// The source passed the charger's qualification.
    pub power_good: bool,
    /// The I2C watchdog ran out: the settings are back at their defaults.
    pub watchdog_expired: bool,
    /// The charge cycle.
    pub charge: ChargeState,
    /// A charge safety timer ran out: the pack should have been full long ago.
    pub timer_expired: bool,
    /// `FAULT_Status_0` without `IBAT_REG_STAT`, which is no fault.
    pub faults_0: u8,
    /// `FAULT_Status_1`.
    pub faults_1: u8,
}

impl Status {
    /// Whether any fault bit is set.
    #[must_use]
    pub const fn has_fault(self) -> bool {
        self.faults_0 != 0 || self.faults_1 != 0
    }

    /// Whether a fault should stop charging until it is gone.
    ///
    /// Battery over-voltage is left out: the charger pauses by itself, and a full Apple pack causes it until the
    /// charge voltage is written.
    #[must_use]
    pub const fn stops_charging(self) -> bool {
        self.faults_0 & !VBAT_OVP != 0 || self.faults_1 != 0
    }
}

/// The bit of `FAULT_Status_0` for battery over-voltage.
const VBAT_OVP: u8 = 1 << 5;

/// How long a charge may take before the charger gives up. It counts at half speed while the input is the limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ChargeTimer {
    /// 5 h.
    Hours5,
    /// 8 h.
    Hours8,
    /// 12 h, the power-on default.
    Hours12,
    /// 24 h.
    Hours24,
}

impl ChargeTimer {
    const fn bits(self) -> u8 {
        match self {
            Self::Hours5 => 0,
            Self::Hours8 => 1 << 1,
            Self::Hours12 => 2 << 1,
            Self::Hours24 => 3 << 1,
        }
    }
}

/// One set of ADC readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Measurements {
    /// Input voltage, `VCHG_IN`.
    pub vbus_mv: u16,
    /// Battery voltage.
    pub vbat_mv: u16,
    /// System rail voltage, `VSYS`.
    pub vsys_mv: u16,
    /// Battery current, positive into the battery.
    pub ibat_ma: i16,
}

/// The I2C watchdog's period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Watchdog {
    /// Off.
    Disabled,
    /// 40 s, the power-on default.
    Seconds40,
    /// 80 s.
    Seconds80,
    /// 160 s.
    Seconds160,
}

impl Watchdog {
    const fn bits(self) -> u8 {
        match self {
            Self::Disabled => 0,
            Self::Seconds40 => 5,
            Self::Seconds80 => 6,
            Self::Seconds160 => 7,
        }
    }
}

/// The charger on an I2C bus.
#[derive(Debug)]
pub struct Bq25792<I> {
    i2c: I,
}

impl<I: I2c> Bq25792<I> {
    /// Wraps the bus. Nothing is sent until a method is called.
    pub const fn new(i2c: I) -> Self {
        Self { i2c }
    }

    /// Reads which part is fitted.
    ///
    /// # Errors
    /// [`Error::WrongPart`] when the part number is neither the BQ25792's nor the BQ25798's.
    pub async fn part(&mut self) -> Result<Part, Error<I::Error>> {
        match (self.read(reg::PART).await? >> 3) & 0b111 {
            1 => Ok(Part::Bq25792),
            3 => Ok(Part::Bq25798),
            other => Err(Error::WrongPart(other)),
        }
    }

    /// Reads the cell count the PROG resistor set.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn cells(&mut self) -> Result<Cells, Error<I::Error>> {
        Ok(Cells::from_register(self.read(reg::RECHARGE).await?))
    }

    /// Reads the status and fault registers.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn status(&mut self) -> Result<Status, Error<I::Error>> {
        let status_0 = self.read(reg::STATUS_0).await?;
        let status_1 = self.read(reg::STATUS_1).await?;
        let status_3 = self.read(reg::STATUS_3).await?;
        let faults_0 = self.read(reg::FAULT_0).await? & 0x7F;
        let faults_1 = self.read(reg::FAULT_1).await?;
        Ok(Status {
            vbus_present: status_0 & 1 != 0,
            power_good: status_0 & (1 << 3) != 0,
            watchdog_expired: status_0 & (1 << 5) != 0,
            charge: match status_1 >> 5 {
                0 => ChargeState::Idle,
                1..=3 => ChargeState::Charging,
                4 | 6 => ChargeState::Finishing,
                7 => ChargeState::Done,
                _ => ChargeState::Reserved,
            },
            timer_expired: status_3 & 0b1110 != 0,
            faults_0,
            faults_1,
        })
    }

    /// Runs one ADC conversion and reads the results. The converter is off again afterwards: left on, it draws
    /// 540 µA from the battery instead of 17 µA. The same goes for the discharge current's sensing, which is off by
    /// default: without it the current out of the battery reads zero.
    ///
    /// # Errors
    /// [`Error::AdcTimeout`] when the conversion does not finish within 300 ms.
    pub async fn measure(&mut self, delay: &mut impl DelayNs) -> Result<Measurements, Error<I::Error>> {
        self.update(reg::CONTROL_5, 0, EN_IBAT).await?;
        self.write(reg::ADC_CONTROL, ADC_ONE_SHOT).await?;
        let mut done = false;
        for _ in 0..ADC_POLLS {
            delay.delay_ms(5).await;
            if self.read(reg::ADC_CONTROL).await? & ADC_EN == 0 {
                done = true;
                break;
            }
        }
        if !done {
            self.write(reg::ADC_CONTROL, 0).await?;
            return Err(Error::AdcTimeout);
        }
        let measurements = Measurements {
            vbus_mv: self.read_word(reg::VBUS_ADC).await?,
            vbat_mv: self.read_word(reg::VBAT_ADC).await?,
            vsys_mv: self.read_word(reg::VSYS_ADC).await?,
            ibat_ma: self.read_word(reg::IBAT_ADC).await?.cast_signed(),
        };
        self.update(reg::CONTROL_5, EN_IBAT, 0).await?;
        Ok(measurements)
    }

    /// Sets the charge voltage.
    ///
    /// # Errors
    /// [`Error::OutOfRange`] above 4.35 V or below 3.6 V a cell, or for four cells.
    pub async fn set_charge_voltage(&mut self, cells: Cells, mv: u16) -> Result<(), Error<I::Error>> {
        let count = cells.count();
        let range = count.saturating_mul(3_600)..=count.saturating_mul(4_350);
        if cells == Cells::Four || !range.contains(&mv) {
            return Err(Error::OutOfRange);
        }
        self.write_word(reg::CHARGE_VOLTAGE, mv / 10).await
    }

    /// Sets the fast-charge current, 50 mA to 3 A.
    ///
    /// # Errors
    /// [`Error::OutOfRange`] outside that range.
    pub async fn set_charge_current(&mut self, ma: u16) -> Result<(), Error<I::Error>> {
        if !(50..=3_000).contains(&ma) {
            return Err(Error::OutOfRange);
        }
        self.write_word(reg::CHARGE_CURRENT, ma / 10).await
    }

    /// Sets how long a charge may take.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn set_charge_timer(&mut self, timer: ChargeTimer) -> Result<(), Error<I::Error>> {
        self.update(reg::TIMERS, CHARGE_TIMER_MASK, timer.bits()).await
    }

    /// Sets the input voltage at which the charger backs off (VINDPM), 4.6 to 20 V.
    ///
    /// # Errors
    /// [`Error::OutOfRange`] outside that range: lower, and a computer's port that sags collapses.
    pub async fn set_input_voltage_limit(&mut self, mv: u16) -> Result<(), Error<I::Error>> {
        if !(4_600..=20_000).contains(&mv) {
            return Err(Error::OutOfRange);
        }
        let steps = u8::try_from(mv / 100).map_err(|_| Error::OutOfRange)?;
        self.write(reg::INPUT_VOLTAGE, steps).await
    }

    /// Sets the input current limit (IINDPM), 100 mA to 3.3 A. The board's own clamp holds it to 2.36 A.
    ///
    /// # Errors
    /// [`Error::OutOfRange`] outside that range.
    pub async fn set_input_current_limit(&mut self, ma: u16) -> Result<(), Error<I::Error>> {
        if !(100..=3_300).contains(&ma) {
            return Err(Error::OutOfRange);
        }
        self.write_word(reg::INPUT_CURRENT, ma / 10).await
    }

    /// Sets the watchdog's period and restarts it.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn set_watchdog(&mut self, period: Watchdog) -> Result<(), Error<I::Error>> {
        self.update(reg::CONTROL_1, WATCHDOG_MASK, period.bits() | WD_RST).await
    }

    /// Restarts the watchdog.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn feed_watchdog(&mut self) -> Result<(), Error<I::Error>> {
        self.update(reg::CONTROL_1, 0, WD_RST).await
    }

    /// Turns charging on or off in the register. The CE pin must be low as well.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn set_charging(&mut self, enabled: bool) -> Result<(), Error<I::Error>> {
        self.update(reg::CONTROL_0, EN_CHG, if enabled { EN_CHG } else { 0 }).await
    }

    /// Stops the charger from running BC1.2 detection by itself. A watchdog reset turns it back on.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn disable_auto_detection(&mut self) -> Result<(), Error<I::Error>> {
        self.update(reg::CONTROL_2, AUTO_INDET | FORCE_INDET, 0).await
    }

    async fn read(&mut self, register: u8) -> Result<u8, Error<I::Error>> {
        let mut value = [0];
        self.i2c.write_read(ADDRESS, &[register], &mut value).await?;
        Ok(u8::from_be_bytes(value))
    }

    /// The charger sends 16-bit registers high byte first.
    async fn read_word(&mut self, register: u8) -> Result<u16, Error<I::Error>> {
        let mut value = [0; 2];
        self.i2c.write_read(ADDRESS, &[register], &mut value).await?;
        Ok(u16::from_be_bytes(value))
    }

    async fn write(&mut self, register: u8, value: u8) -> Result<(), Error<I::Error>> {
        Ok(self.i2c.write(ADDRESS, &[register, value]).await?)
    }

    async fn write_word(&mut self, register: u8, value: u16) -> Result<(), Error<I::Error>> {
        let [high, low] = value.to_be_bytes();
        Ok(self.i2c.write(ADDRESS, &[register, high, low]).await?)
    }

    async fn update(&mut self, register: u8, clear: u8, set: u8) -> Result<(), Error<I::Error>> {
        let value = self.read(register).await?;
        self.write(register, (value & !clear) | set).await
    }
}
