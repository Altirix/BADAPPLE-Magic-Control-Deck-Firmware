//! The A2141 keyboard matrix, scanned through the input board's two PCAL6416A.
//!
//! Which line sits on which expander pin is the board's choice, not Apple's (hardware notes, `a2141-notes.md`,
//! "Keyboard scan"). Y0 to Y7 are driven low one at a time, X0 to X12 are read with pull-ups.

use embedded_hal_async::i2c::I2c;

use super::{Key, KeySet};
use crate::pcal6416a::Pcal6416a;

/// Drive lines, Y0 to Y7.
pub const ROWS: usize = 8;
/// Sense lines, X0 to X12.
pub const COLUMNS: usize = 13;

/// Address of U203 (ADDR low).
pub const EXPANDER_A: u8 = 0x20;
/// Address of U204 (ADDR high).
pub const EXPANDER_B: u8 = 0x21;

/// Which expander a line is on, and its bit there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    A(u16),
    B(u16),
}

/// Y0 to Y7.
const ROW_LINES: [Line; ROWS] = [
    Line::B(1 << 9),
    Line::A(1 << 1),
    Line::A(1 << 0),
    Line::A(1 << 2),
    Line::A(1 << 3),
    Line::B(1 << 6),
    Line::B(1 << 8),
    Line::B(1 << 7),
];

/// X0 to X12.
const COLUMN_LINES: [Line; COLUMNS] = [
    Line::A(1 << 4),
    Line::A(1 << 5),
    Line::A(1 << 6),
    Line::A(1 << 8),
    Line::A(1 << 11),
    Line::A(1 << 7),
    Line::B(1 << 3),
    Line::B(1 << 4),
    Line::B(1 << 5),
    Line::A(1 << 9),
    Line::A(1 << 13),
    Line::A(1 << 12),
    Line::A(1 << 10),
];

/// Right shift, left option and control: straight to U204, high when pressed.
const MODIFIER_BITS: [u16; 3] = [1 << 11, 1 << 12, 1 << 13];
const MODIFIER_KEYS: [Key; 3] = [Key::RIGHT_SHIFT, Key::LEFT_ALT, Key::LEFT_CTRL];
/// Gate of the caps-lock LED's transistor.
const CAPS_LED: u16 = 1 << 14;
/// The keyboard's ID strap, and the board's 1k to ground beside it.
const ID_STRAP: u16 = 1 << 0;
const ID_REFERENCE: u16 = 1 << 15;
/// Pins that go nowhere.
const UNUSED_A: u16 = (1 << 14) | (1 << 15);
const UNUSED_B: u16 = (1 << 1) | (1 << 2) | (1 << 10);

const PULL_UP_A: u16 = lines_a(&ROW_LINES) | lines_a(&COLUMN_LINES) | UNUSED_A;
const PULL_UP_B: u16 = lines_b(&ROW_LINES) | lines_b(&COLUMN_LINES) | UNUSED_B | ID_STRAP | ID_REFERENCE;
const PULL_DOWN_B: u16 = (1 << 11) | (1 << 12) | (1 << 13);
/// Everything is an input at rest but the LED's gate.
const REST_A: u16 = u16::MAX;
const REST_B: u16 = !CAPS_LED;

#[expect(clippy::indexing_slicing, clippy::arithmetic_side_effects, reason = "evaluated at compile time")]
const fn lines_a(lines: &[Line]) -> u16 {
    let mut mask = 0;
    let mut index = 0;
    while index < lines.len() {
        if let Line::A(bit) = lines[index] {
            mask |= bit;
        }
        index += 1;
    }
    mask
}

#[expect(clippy::indexing_slicing, clippy::arithmetic_side_effects, reason = "evaluated at compile time")]
const fn lines_b(lines: &[Line]) -> u16 {
    let mut mask = 0;
    let mut index = 0;
    while index < lines.len() {
        if let Line::B(bit) = lines[index] {
            mask |= bit;
        }
        index += 1;
    }
    mask
}

/// Which contacts are closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Contacts {
    /// For each drive line, a bit for each sense line.
    pub rows: [u16; ROWS],
    /// Bit 0 right shift, bit 1 left option, bit 2 control.
    pub modifiers: u8,
}

impl Contacts {
    /// Every key up.
    pub const OPEN: Self = Self { rows: [0; ROWS], modifiers: 0 };

    /// The closed contacts of the matrix, as (Y, X).
    pub fn closed(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.rows
            .iter()
            .enumerate()
            .flat_map(|(y, row)| (0..COLUMNS).filter(move |x| row & (1 << x) != 0).map(move |x| (y, x)))
    }

    /// Whether some closed contacts may be ghosts: the matrix has no diodes, so three corners of a rectangle
    /// close the fourth. Two rows sharing two columns can't be told from that.
    #[must_use]
    pub fn is_ambiguous(&self) -> bool {
        self.rows.iter().enumerate().any(|(index, row)| {
            self.rows.iter().skip(index.saturating_add(1)).any(|other| (row & other).count_ones() >= 2)
        })
    }

    /// The keys held, by the layout table.
    #[must_use]
    pub fn keys(&self, layout: &Layout) -> KeySet {
        let mut keys = KeySet::EMPTY;
        for (y, x) in self.closed() {
            match layout.get(y).and_then(|row| row.get(x)) {
                Some(Position::Key(key)) => keys.insert(*key),
                Some(Position::Fn) => keys.fn_held = true,
                Some(Position::Unknown) | None => {}
            }
        }
        for (bit, key) in MODIFIER_KEYS.into_iter().enumerate() {
            if self.modifiers & (1 << bit) != 0 {
                keys.insert(key);
            }
        }
        keys
    }
}

/// What sits at one crossing of the matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Position {
    /// Not mapped yet, or no key there.
    Unknown,
    /// A key.
    Key(Key),
    /// The Fn key.
    Fn,
}

/// The matrix table: `layout[y][x]`.
pub type Layout = [[Position; COLUMNS]; ROWS];

/// The A2141's keys.
///
/// The hardware notes name the lines but not which key sits at which crossing. The core `selftest` prints the
/// crossing of every key pressed: fill this in from that.
pub const A2141_LAYOUT: Layout = [[Position::Unknown; COLUMNS]; ROWS];

/// What the ID strap test found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Straps {
    /// The keyboard's ID pin, high when the keyboard leaves it open or is not plugged in.
    pub id: bool,
    /// The 1k to ground on the board. It must read low.
    pub reference: bool,
}

/// The two expanders and the matrix behind them.
#[derive(Debug)]
pub struct Matrix<I> {
    a: Pcal6416a<I>,
    b: Pcal6416a<I>,
    caps_led: bool,
}

impl<I: I2c> Matrix<I> {
    /// Takes two handles on the same bus.
    pub const fn new(bus_a: I, bus_b: I) -> Self {
        Self { a: Pcal6416a::new(bus_a, EXPANDER_A), b: Pcal6416a::new(bus_b, EXPANDER_B), caps_led: false }
    }

    /// Sets the pulls and directions. The output latches go low first, so that a line turned into an output
    /// drives low at once.
    ///
    /// # Errors
    /// When an expander does not answer: an A1990 has none.
    pub async fn init(&mut self) -> Result<(), I::Error> {
        self.caps_led = false;
        self.a.set_outputs(0).await?;
        self.b.set_outputs(0).await?;
        self.a.set_pulls(PULL_UP_A, 0).await?;
        self.b.set_pulls(PULL_UP_B, PULL_DOWN_B).await?;
        self.a.set_inputs(REST_A).await?;
        self.b.set_inputs(REST_B).await
    }

    /// Whether both expanders hold the directions [`Matrix::init`] wrote.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn verify(&mut self) -> Result<bool, I::Error> {
        Ok(self.a.input_mask().await? == REST_A && self.b.input_mask().await? == REST_B)
    }

    /// Reads the ID strap and its reference.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn straps(&mut self) -> Result<Straps, I::Error> {
        let inputs = self.b.inputs().await?;
        Ok(Straps { id: inputs & ID_STRAP != 0, reference: inputs & ID_REFERENCE != 0 })
    }

    /// Turns the caps-lock LED on or off.
    ///
    /// # Errors
    /// When the bus fails.
    pub async fn set_caps_led(&mut self, on: bool) -> Result<(), I::Error> {
        self.b.set_outputs(if on { CAPS_LED } else { 0 }).await?;
        self.caps_led = on;
        Ok(())
    }

    /// Whether the caps-lock LED was last turned on.
    #[must_use]
    pub const fn caps_led(&self) -> bool {
        self.caps_led
    }

    /// Scans the whole matrix once.
    ///
    /// # Errors
    /// When the bus fails. Run [`Matrix::init`] again then: a row may still be driven.
    pub async fn scan(&mut self) -> Result<Contacts, I::Error> {
        let mut contacts = Contacts::OPEN;
        let mut last_b = 0;
        for (row, line) in contacts.rows.iter_mut().zip(ROW_LINES) {
            let (drive_a, drive_b) = match line {
                Line::A(bit) => (bit, 0),
                Line::B(bit) => (0, bit),
            };
            self.a.set_inputs(REST_A & !drive_a).await?;
            self.b.set_inputs(REST_B & !drive_b).await?;
            let inputs_a = self.a.inputs().await?;
            last_b = self.b.inputs().await?;
            for (column, line) in COLUMN_LINES.into_iter().enumerate() {
                let low = match line {
                    Line::A(bit) => inputs_a & bit == 0,
                    Line::B(bit) => last_b & bit == 0,
                };
                if low {
                    *row |= 1 << column;
                }
            }
        }
        self.a.set_inputs(REST_A).await?;
        self.b.set_inputs(REST_B).await?;
        for (index, bit) in MODIFIER_BITS.into_iter().enumerate() {
            if last_b & bit != 0 {
                contacts.modifiers |= 1 << index;
            }
        }
        Ok(contacts)
    }
}
