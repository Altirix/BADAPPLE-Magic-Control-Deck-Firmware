//! The BQ25792.

use std::collections::BTreeMap;

use crate::Registers;

/// For [`Charger::adc_polls`]: a converter that never finishes.
pub const FOREVER: u32 = u32::MAX;

/// A BQ25792 with its PROG resistor, a battery and an input.
///
/// It panics on the writes the hardware notes forbid, because on a real board they do damage.
#[derive(Clone, Debug)]
pub struct Charger {
    registers: BTreeMap<u8, u8>,
    /// Reads of the ADC control register before a conversion is finished.
    pub adc_polls: u32,
    polls_left: u32,
    /// Registers written, in order.
    pub written: Vec<u8>,
}

impl Charger {
    /// A charger strapped for `cells`, with these voltages at its pins.
    #[must_use]
    #[expect(clippy::missing_panics_doc, reason = "a test with an impossible cell count should stop")]
    pub fn new(cells: u8, vbat_mv: u16, vsys_mv: u16, vbus_mv: u16) -> Self {
        assert!((1..=4).contains(&cells), "the PROG resistor sets 1 to 4 cells");
        let mut chip = Self { registers: BTreeMap::new(), adc_polls: 2, polls_left: 0, written: Vec::new() };
        chip.set(0x0A, (cells.saturating_sub(1) << 6) | 0x23);
        chip.set(0x0F, 0xA2);
        chip.set(0x10, 0x05);
        chip.set(0x0E, 0x3D);
        chip.set(0x11, 0x40);
        chip.set(0x14, 0x16);
        chip.set_word(0x03, if cells < 3 { 200 } else { 100 });
        chip.set(0x1B, if vbus_mv > 3_600 { 0b1001 } else { 0 });
        chip.set(0x48, 0b0000_1000);
        chip.set_word(0x35, vbus_mv);
        chip.set_word(0x3B, vbat_mv);
        chip.set_word(0x3D, vsys_mv);
        chip
    }

    /// Reads a register from outside the bus.
    #[must_use]
    pub fn get(&self, register: u8) -> u8 {
        self.registers.get(&register).copied().unwrap_or(0)
    }

    /// Reads a 16-bit register from outside the bus.
    #[must_use]
    pub fn get_word(&self, register: u8) -> u16 {
        u16::from_be_bytes([self.get(register), self.get(register.saturating_add(1))])
    }

    /// Sets a register from outside the bus.
    pub fn set(&mut self, register: u8, value: u8) {
        self.registers.insert(register, value);
    }

    /// Sets a 16-bit register from outside the bus.
    pub fn set_word(&mut self, register: u8, value: u16) {
        let [high, low] = value.to_be_bytes();
        self.set(register, high);
        self.set(register.saturating_add(1), low);
    }

    /// Whether charging is on in the register.
    #[must_use]
    pub fn charging_enabled(&self) -> bool {
        self.get(0x0F) & 0x20 != 0
    }

    fn write_byte(&mut self, register: u8, value: u8) {
        match register {
            0x00 => panic!("wrote the minimum system voltage"),
            0x0A => assert_eq!(value >> 6, self.get(0x0A) >> 6, "wrote the cell count"),
            // Only the discharge current's sensing may change: the rest is the input clamp and the ship FET.
            0x14 => assert_eq!(value & !0x20, 0x16, "changed the input clamp or the ship transistor"),
            0x16 => assert_eq!(value & 0b1110, 0, "turned on an input pull-down"),
            0x1B..=0x27 | 0x31..=0x46 | 0x48 => panic!("wrote read-only register {register:#04x}"),
            0x2E if value & 0x80 != 0 => self.polls_left = self.adc_polls,
            _ => {}
        }
        // The watchdog's restart bit clears itself.
        self.set(register, if register == 0x10 { value & !0x08 } else { value });
    }
}

impl Registers for Charger {
    fn read(&mut self, register: u8, buffer: &mut [u8]) {
        if register == 0x2E {
            if self.polls_left == 0 {
                self.set(0x2E, self.get(0x2E) & 0x7F);
            } else if self.polls_left != FOREVER {
                self.polls_left = self.polls_left.saturating_sub(1);
            }
        }
        for (address, byte) in (register..).zip(buffer.iter_mut()) {
            *byte = self.get(address);
        }
        // Without its sensing on, a current out of the battery reads zero.
        if register == 0x33 && self.get(0x14) & 0x20 == 0 && self.get(0x33) & 0x80 != 0 {
            buffer.fill(0);
        }
    }

    fn write(&mut self, register: u8, data: &[u8]) {
        self.written.push(register);
        for (address, value) in (register..).zip(data) {
            self.write_byte(address, *value);
        }
    }
}
