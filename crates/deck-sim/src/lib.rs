//! Simulated chips for the host tests.
//!
//! Each one is modelled on its register map, not on the driver: a driver that writes the wrong register or byte
//! order fails its test. They also record or refuse what would hurt the real board.

#![expect(clippy::panic, reason = "only tests use this crate, and a chip used wrongly must fail them")]

mod charger;
mod flash;
mod matrix;
mod touch;
mod trackpad;

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

pub use charger::{Charger, FOREVER};
use embedded_hal_async::{
    delay::DelayNs,
    i2c::{ErrorKind, ErrorType, I2c, NoAcknowledgeSource, Operation, SevenBitAddress},
};
pub use flash::{Flash, PowerLost};
pub use matrix::{ExpanderPins, Keyboard};
pub use touch::{InterruptPin, Received, ResetPin, TouchChip, TouchSelectPin};
pub use trackpad::{SelectPin, TrackpadChip};

/// A chip on an I2C bus with byte-wide registers that auto-increment.
pub trait Registers {
    /// Reads `buffer.len()` bytes from `register` on.
    fn read(&mut self, register: u8, buffer: &mut [u8]);
    /// Writes `data` from `register` on.
    fn write(&mut self, register: u8, data: &[u8]);
}

/// Why a transfer failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusError {
    /// Nobody has this address.
    NoAnswer,
    /// The test asked for a failure.
    Injected,
}

impl embedded_hal_async::i2c::Error for BusError {
    fn kind(&self) -> ErrorKind {
        match self {
            Self::NoAnswer => ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address),
            Self::Injected => ErrorKind::ArbitrationLoss,
        }
    }
}

type Chips = BTreeMap<u8, Rc<RefCell<dyn Registers>>>;

/// An I2C bus. Clones are handles on the same bus.
#[derive(Clone, Default)]
pub struct Bus {
    chips: Rc<RefCell<Chips>>,
    fail_after: Rc<RefCell<Option<u32>>>,
}

impl Bus {
    /// An empty bus.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts a chip on the bus and returns a handle to look inside it.
    pub fn add<C: Registers + 'static>(&self, address: u8, chip: C) -> Rc<RefCell<C>> {
        let chip = Rc::new(RefCell::new(chip));
        self.chips.borrow_mut().insert(address, chip.clone());
        chip
    }

    /// Makes every transfer fail after `transfers` more good ones.
    pub fn fail_after(&self, transfers: u32) {
        *self.fail_after.borrow_mut() = Some(transfers);
    }

    /// Ends the failures.
    pub fn repair(&self) {
        *self.fail_after.borrow_mut() = None;
    }

    fn injected(&self) -> bool {
        match self.fail_after.borrow_mut().as_mut() {
            None => false,
            Some(0) => true,
            Some(left) => {
                *left = left.saturating_sub(1);
                false
            }
        }
    }
}

impl ErrorType for Bus {
    type Error = BusError;
}

impl I2c<SevenBitAddress> for Bus {
    async fn transaction(&mut self, address: u8, operations: &mut [Operation<'_>]) -> Result<(), BusError> {
        if self.injected() {
            return Err(BusError::Injected);
        }
        let chip = self.chips.borrow().get(&address).cloned().ok_or(BusError::NoAnswer)?;
        let mut chip = chip.borrow_mut();
        let mut register = 0;
        for operation in operations {
            match operation {
                Operation::Write(bytes) => {
                    if let Some((first, data)) = bytes.split_first() {
                        register = *first;
                        if !data.is_empty() {
                            chip.write(register, data);
                        }
                    }
                }
                Operation::Read(buffer) => chip.read(register, buffer),
            }
        }
        Ok(())
    }
}

/// A chip that is nothing but 256 bytes: the CH224Q and the gauge.
#[derive(Clone, Debug)]
pub struct Memory {
    bytes: BTreeMap<u8, u8>,
    /// Every write, as (register, data).
    pub writes: Vec<(u8, Vec<u8>)>,
}

impl Memory {
    /// Sets single bytes, the others read zero.
    #[must_use]
    pub fn of_bytes(bytes: &[(u8, u8)]) -> Self {
        Self { bytes: bytes.iter().copied().collect(), writes: Vec::new() }
    }

    /// An `SMBus` device's words: each command has two bytes of its own, low byte first.
    #[must_use]
    pub fn of_words(words: &[(u8, u16)]) -> SmbusWords {
        SmbusWords(words.iter().copied().collect())
    }
}

impl Registers for Memory {
    fn read(&mut self, register: u8, buffer: &mut [u8]) {
        for (address, byte) in (register..).zip(buffer) {
            *byte = self.bytes.get(&address).copied().unwrap_or(0);
        }
    }

    fn write(&mut self, register: u8, data: &[u8]) {
        self.writes.push((register, data.to_vec()));
        self.bytes.extend((register..).zip(data.iter().copied()));
    }
}

/// An `SMBus` device with word registers.
#[derive(Clone, Debug)]
pub struct SmbusWords(BTreeMap<u8, u16>);

impl Registers for SmbusWords {
    fn read(&mut self, register: u8, buffer: &mut [u8]) {
        let word = self.0.get(&register).copied().unwrap_or(0).to_le_bytes();
        for (to, from) in buffer.iter_mut().zip(word) {
            *to = from;
        }
    }

    fn write(&mut self, _register: u8, _data: &[u8]) {}
}

/// A delay that takes no time and adds up what was asked for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    /// Nanoseconds waited so far.
    pub waited_ns: u64,
}

impl DelayNs for Clock {
    async fn delay_ns(&mut self, ns: u32) {
        self.waited_ns = self.waited_ns.saturating_add(u64::from(ns));
    }
}
