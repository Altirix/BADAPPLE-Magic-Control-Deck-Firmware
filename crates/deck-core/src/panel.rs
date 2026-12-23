//! The Touch Bar display: MIPI DSI packets, the two ways of sending them, and the start-up commands.
//!
//! The panel takes commands only, one data lane. The commands and the way to send a picture are ported from
//! [`schlitzblende`](https://gitlab.com/yukidama/schlitzblende), which drives the 13-inch A1706 bar with an NXP
//! chip (MIT licence, see `THIRD_PARTY.md`).
//!
//! Commands go out in low-power mode: each bit is a pulse on one of the lane's two wires, so plain GPIO can send
//! them. Pictures go out in high-speed mode: a [`Frame`] holds the picture as finished packets, and a [`Burst`] is
//! the bit stream for a part of it.

use crc::{CRC_16_MCRF4XX, Crc, Table};
use heapless::Vec;

use crate::selftest::Model;

mod frame;

pub use frame::{Burst, Checksum, Frame, HEAD_WORDS, LINE_PACKET, MAX_TAIL_WORDS, Software};

/// Pixels across the bar's short side.
pub const WIDTH: u16 = 60;
/// Pixels along the longest bar: a frame has room for this many.
pub const MAX_LENGTH: u16 = 2_170;
/// Bytes in one line of the short side, 24-bit colour.
pub const LINE_BYTES: usize = 180;
/// Longest packet built here: a line of pixels, its command byte, the header and the checksum.
pub const MAX_PACKET: usize = LINE_BYTES + 1 + 4 + 2;

const CRC: Crc<u16, Table<1>> = Crc::<u16, Table<1>>::new(&CRC_16_MCRF4XX);
/// Generic short writes with one and two parameters, and the generic long write.
const SHORT_1: u8 = 0x13;
const SHORT_2: u8 = 0x23;
const LONG: u8 = 0x29;
/// The escape-mode entry for low-power data, sent high bit first.
const LOW_POWER_DATA: u8 = 0b1110_0001;

/// "Go on writing after the last pixel": the command in front of every line. The reference found it: the panel has
/// no video mode.
const WRITE_ON: u8 = 0x3C;

/// The size of a bar, and which way round it sits in the deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Shape {
    /// Pixels along the bar.
    pub length: u16,
    /// The panel's first line is at the right end.
    pub flip_x: bool,
    /// The first pixel of a line is at the bottom.
    pub flip_y: bool,
}

impl Shape {
    /// The bar of a model.
    ///
    /// The A1706's length is taken for the A1990's, whose bar also has the Esc key on it. For the A2141 it is the
    /// length Linux has for the bars beside an Esc key of its own. Neither length is measured, and which way
    /// round the panels sit is not known: `try-screen` shows both.
    #[must_use]
    pub const fn of(model: Model) -> Self {
        let length = match model {
            Model::A1990 => MAX_LENGTH,
            Model::A2141 => 2_008,
        };
        Self { length, flip_x: false, flip_y: false }
    }
}

/// One step of the display's start-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Step {
    /// Send a command and its parameters.
    Send(&'static [u8]),
    /// Wait this many milliseconds.
    Wait(u32),
}

/// The start-up, to run after the reset line has gone high.
pub const START_UP: &[Step] = &[
    Step::Send(&[0x11]), // Sleep out
    Step::Wait(200),
    Step::Send(&[0x2A, 0x00, 0x00, 0x00, 0x3B]), // Columns 0 to 59
    Step::Send(&[0x2B, 0x00, 0x00, 0x08, 0x79]), // Rows 0 to 2169
    Step::Send(&[0x51, 0xFF]),                   // Brightness
    Step::Send(&[0xB0, 0xAC]),                   // Vendor commands, from the reference
    Step::Wait(10),
    Step::Send(&[0xD4, 0x07, 0xC0, 0x80, 0x00, 0x80]),
    Step::Send(&[0xB0, 0xCA]),
    Step::Send(&[0x35, 0x00]), // Tearing signal on
    Step::Send(&[0x29]),       // Display on
    Step::Send(&[0x53, 0x20]), // Use the brightness setting
    Step::Wait(10),
];

/// The command and parameters for a brightness.
#[must_use]
pub const fn brightness(level: u8) -> [u8; 2] {
    [0x51, level]
}

/// The command that limits writing to some lines, first and last. The first pixel written after [`WRITE`] goes to
/// the start of the first line.
#[must_use]
pub const fn window(first: u16, last: u16) -> [u8; 5] {
    let ([a, b], [c, d]) = (first.to_be_bytes(), last.to_be_bytes());
    [0x2B, a, b, c, d]
}

/// Goes to the start of the window.
///
/// The reference sends a byte 0xFF with it, and then its pictures from their
/// second byte on: that byte is the first pixel's red. Without it a line starts with a whole pixel.
pub const WRITE: [u8; 1] = [0x2C];

/// Builds the DSI packet for a command and its parameters. `None` if it is empty or longer than a line.
#[must_use]
pub fn packet(command: &[u8]) -> Option<Vec<u8, MAX_PACKET>> {
    let mut packet = Vec::new();
    match *command {
        [] => return None,
        [only] => packet.extend_from_slice(&header(SHORT_1, only, 0)).ok()?,
        [first, second] => packet.extend_from_slice(&header(SHORT_2, first, second)).ok()?,
        _ => {
            let [low, high] = u16::try_from(command.len()).ok()?.to_le_bytes();
            packet.extend_from_slice(&header(LONG, low, high)).ok()?;
            packet.extend_from_slice(command).ok()?;
            packet.extend_from_slice(&CRC.checksum(command).to_le_bytes()).ok()?;
        }
    }
    Some(packet)
}

const fn header(kind: u8, first: u8, second: u8) -> [u8; 4] {
    [kind, first, second, ecc(kind, first, second)]
}

/// The error-correcting code over a packet header: bit `n` is the parity of the header bits in `MASKS[n]`.
const fn ecc(kind: u8, first: u8, second: u8) -> u8 {
    let bits = u32::from_le_bytes([kind, first, second, 0]);
    parity(bits & 0x00F1_2CB7, 0)
        | parity(bits & 0x00F2_555B, 1)
        | parity(bits & 0x0074_9A6D, 2)
        | parity(bits & 0x00B8_E38E, 3)
        | parity(bits & 0x00DF_03F0, 4)
        | parity(bits & 0x00EF_FC00, 5)
}

const fn parity(bits: u32, position: u8) -> u8 {
    if bits.count_ones() & 1 == 1 { 1 << position } else { 0 }
}

/// The data lane's two wires.
pub trait Lane {
    /// Sets both wires and holds them for at least 50 ns.
    fn set(&mut self, positive: bool, negative: bool);
}

/// Sends a packet in low-power mode. The lane must be at rest, both wires high, and is again afterwards.
pub fn send_low_power(lane: &mut impl Lane, packet: &[u8]) {
    lane.set(true, false);
    lane.set(false, false);
    lane.set(false, true);
    lane.set(false, false);
    for bit in (0..8).rev() {
        pulse(lane, LOW_POWER_DATA & (1 << bit) != 0);
    }
    for byte in packet {
        for bit in 0..8 {
            pulse(lane, byte & (1 << bit) != 0);
        }
    }
    lane.set(true, false);
    lane.set(true, true);
}

/// One bit: a pulse on the positive wire for a one, on the negative wire for a zero.
fn pulse(lane: &mut impl Lane, one: bool) {
    lane.set(one, !one);
    lane.set(false, false);
}

#[cfg(test)]
mod tests {
    use super::ecc;

    /// The codes every DSI host sends with the standard "sleep out" and "display on" commands.
    #[test]
    fn header_codes_match_known_packets() {
        assert_eq!(ecc(0x05, 0x11, 0x00), 0x36);
        assert_eq!(ecc(0x05, 0x29, 0x00), 0x1C);
    }
}
