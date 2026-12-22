//! Driver for the PCAL6416A 16-bit I/O expanders that scan the A2141 keyboard (input board U203, U204).
//!
//! In every 16-bit value bits 0 to 7 are port 0 and bits 8 to 15 are port 1.

use embedded_hal_async::i2c::I2c;

const INPUT: u8 = 0x00;
const OUTPUT: u8 = 0x02;
const DIRECTION: u8 = 0x06;
const PULL_ENABLE: u8 = 0x46;
const PULL_UP: u8 = 0x48;

/// An expander on an I2C bus.
#[derive(Debug)]
pub struct Pcal6416a<I> {
    i2c: I,
    address: u8,
}

impl<I: I2c> Pcal6416a<I> {
    /// Wraps the bus for the expander at `address`.
    pub const fn new(i2c: I, address: u8) -> Self {
        Self { i2c, address }
    }

    /// Reads all 16 pins.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn inputs(&mut self) -> Result<u16, I::Error> {
        self.read(INPUT).await
    }

    /// Sets the output latches. They drive only the pins that are outputs.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn set_outputs(&mut self, levels: u16) -> Result<(), I::Error> {
        self.write(OUTPUT, levels).await
    }

    /// Sets the direction of every pin: a 1 is an input.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn set_inputs(&mut self, mask: u16) -> Result<(), I::Error> {
        self.write(DIRECTION, mask).await
    }

    /// Reads the directions back.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn input_mask(&mut self) -> Result<u16, I::Error> {
        self.read(DIRECTION).await
    }

    /// Turns on the internal 100k pulls of the pins in `up` and `down`, and turns the others off.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn set_pulls(&mut self, up: u16, down: u16) -> Result<(), I::Error> {
        self.write(PULL_UP, up).await?;
        self.write(PULL_ENABLE, up | down).await
    }

    async fn read(&mut self, register: u8) -> Result<u16, I::Error> {
        let mut value = [0; 2];
        self.i2c.write_read(self.address, &[register], &mut value).await?;
        Ok(u16::from_le_bytes(value))
    }

    async fn write(&mut self, register: u8, value: u16) -> Result<(), I::Error> {
        let [port_0, port_1] = value.to_le_bytes();
        self.i2c.write(self.address, &[register, port_0, port_1]).await
    }
}
