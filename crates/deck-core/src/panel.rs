//! The Touch Bar display: MIPI DSI packets, the low-power way of sending them, and the start-up commands.
//!
//! The panel takes commands only, one data lane. The commands are those of the `schlitzblende` project, which
//! drives the 13-inch A1706 bar: 60 by 2170 pixels. The A2141's bar is shorter, its size is still to be measured.
//!
//! Low-power mode needs no high-speed serialiser: each bit is a pulse on one of the lane's two wires, so plain
//! GPIO can send it. That is enough to prove the display works. Pictures at a useful rate need high-speed mode.

use crc::{CRC_16_MCRF4XX, Crc, Table};
use heapless::Vec;

/// Pixels across the bar's short side.
pub const WIDTH: u16 = 60;
/// Pixels along the bar.
pub const LENGTH: u16 = 2_170;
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
    Step::Send(&[0x2C, 0xFF]),                   // Start writing at the first pixel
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

/// A line of one colour, with the command that adds it below the last line.
#[must_use]
pub fn solid_line([red, green, blue]: [u8; 3]) -> [u8; LINE_BYTES + 1] {
    let mut line = [0; LINE_BYTES + 1];
    if let Some((command, pixels)) = line.split_first_mut() {
        *command = 0x3C;
        for pixel in pixels.chunks_exact_mut(3) {
            pixel.copy_from_slice(&[red, green, blue]);
        }
    }
    line
}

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
