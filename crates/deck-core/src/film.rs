//! A film in four greys, packed small enough for the Touch Bar's flash.
//!
//! A picture is two layers of bits: which pixels are bright, then which of the two darker or lighter greys they are.
//! Each bit is guessed from those around it and from the picture before, and only what the guess got wrong costs
//! room: a [`Model`] learns the chances as it goes, and a range coder, the one of LZMA, turns them into bytes. The
//! player reads one picture after the other. `cargo make-film` packs a video.

use crc::{CRC_32_ISO_HDLC, Crc, Table};

/// Pixels in a row of a picture.
pub const WIDTH: u8 = 80;
/// Rows in a picture.
pub const HEIGHT: u8 = 60;
/// Where a film is in the RP2354A's flash, in bytes from its start: behind both places for programs.
pub const PLACE: u32 = 0x10_A000;
/// Room for it, up to the end of the flash.
pub const ROOM: u32 = 0x20_0000 - PLACE;
/// Bytes in front of the packed pictures: [`MAGIC`], the number of pictures, how many bytes follow, their CRC, and
/// the pictures per second.
pub const HEADER: usize = 20;
/// What a film starts with. The last character is the format's version.
pub const MAGIC: [u8; 4] = *b"FLM2";
/// Finds damage to a film.
pub const CRC: Crc<u32, Table<16>> = Crc::<u32, Table<16>>::new(&CRC_32_ISO_HDLC);

/// How many surroundings a bit can have in the first layer and in the second, as their [`Look`]s count them.
const FIRST: usize = 1 << 13;
const SECOND: usize = 1 << 12;
/// An even chance.
const EVEN: u16 = 1 << 15;
/// How fast the chances follow what is seen.
const RATE: u32 = 5;
/// The coder takes the next byte when its range is below this.
pub const LOW_RANGE: u32 = 1 << 24;

/// [`HEIGHT`] and the bytes in a row, as lengths.
const ROWS: usize = 60;
const ROW: usize = 10;

/// One bit for each pixel. The first pixel of a row is bit 0 of its first byte.
type Layer = [[u8; ROW]; ROWS];

/// A picture in four greys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    first: Layer,
    second: Layer,
}

impl Picture {
    /// All black.
    pub const BLACK: Self = Self { first: [[0; ROW]; ROWS], second: [[0; ROW]; ROWS] };

    /// A pixel's grey, from 0 for black to 3 for white. Outside the picture everything is black.
    #[must_use]
    pub fn grey(&self, x: u8, y: u8) -> u8 {
        bit(&self.first, x, y) << 1 | bit(&self.second, x, y)
    }

    /// Sets a pixel's grey, 0 to 3.
    pub fn set(&mut self, x: u8, y: u8, grey: u8) {
        for (layer, value) in [(&mut self.first, grey >> 1), (&mut self.second, grey)] {
            if let Some(byte) = layer.get_mut(usize::from(y)).and_then(|row| row.get_mut(usize::from(x / 8)))
            {
                *byte = *byte & !(1 << (x % 8)) | (value & 1) << (x % 8);
            }
        }
    }

    /// The greys of a column, from the top down. Outside the picture they are all black.
    pub fn column(&self, x: u8) -> impl Iterator<Item = u8> {
        let bits = |layer| bytes_of_column(layer, x).map(move |byte| byte >> (x % 8) & 1);
        bits(&self.first).zip(bits(&self.second)).map(|(first, second)| first << 1 | second)
    }
}

/// The bytes that hold a column. Looking for the first one is enough, for the rest are always a row apart.
fn bytes_of_column(layer: &Layer, x: u8) -> impl Iterator<Item = u8> {
    let start = if x < WIDTH { usize::from(x / 8) } else { usize::MAX };
    layer.as_flattened().get(start..).unwrap_or_default().iter().step_by(ROW).copied()
}

fn bit(layer: &Layer, x: u8, y: u8) -> u8 {
    let byte = layer.get(usize::from(y)).and_then(|row| row.get(usize::from(x / 8)));
    byte.map_or(0, |byte| byte >> (x % 8) & 1)
}

/// Which pixels of a row count for the guess, and where.
#[derive(Clone, Copy, Debug)]
struct Look {
    /// The first of them, from two columns to the left on.
    from: u8,
    mask: u16,
    /// The bit of the number that they go to.
    at: u8,
}

/// A row to look at. Outside the picture there is none.
type Seen<'a> = (Option<&'a [u8; ROW]>, Look);

/// In the first layer.
///
/// Beside the three pixels in front, four of the row above, one of that above it, and five of the
/// picture before.
const ABOVE: Look = Look { from: 1, mask: 0b1111, at: 3 };
const SECOND_ABOVE: Look = Look { from: 2, mask: 1, at: 7 };
const OLD: Look = Look { from: 1, mask: 0b111, at: 8 };
const OLD_ABOVE: Look = Look { from: 2, mask: 1, at: 11 };
const OLD_BELOW: Look = Look { from: 2, mask: 1, at: 12 };
/// In the second layer.
///
/// Beside the pixel in front, five of the first layer, two of the row above, and four of the
/// picture before.
const FIRST_HERE: Look = Look { from: 1, mask: 0b111, at: 1 };
const FIRST_ABOVE: Look = Look { from: 2, mask: 1, at: 4 };
const FIRST_BELOW: Look = Look { from: 2, mask: 1, at: 5 };
const ABOVE_TWO: Look = Look { from: 2, mask: 0b11, at: 6 };
const OLD_TWO: Look = Look { from: 2, mask: 0b11, at: 8 };
const OLD_UNDER: Look = Look { from: 2, mask: 1, at: 10 };
const OLD_FIRST: Look = Look { from: 2, mask: 1, at: 11 };

/// Goes through a picture bit by bit.
///
/// `code` is given each bit's chance and says what it is: a decoder reads that from the film, and an encoder knows it
/// and writes it down. It is told the bit's place in the grey, 1 or 0, and the pixel.
pub fn walk(
    model: &mut Model,
    before: &Picture,
    mut code: impl FnMut(&mut u16, u8, u8, u8) -> bool,
) -> Picture {
    let mut picture = Picture::BLACK;
    let Picture { first, second } = &mut picture;
    let row = |layer: &'_ Layer, y: usize| layer.get(y).copied();
    for (y, line) in (0..HEIGHT).zip(0_usize..) {
        let (up, down) = (line.wrapping_sub(1), line.wrapping_add(1));
        let (above, higher) = (row(first, up), row(first, line.wrapping_sub(2)));
        let seen = [
            (above.as_ref(), ABOVE),
            (higher.as_ref(), SECOND_ABOVE),
            (before.first.get(line), OLD),
            (before.first.get(up), OLD_ABOVE),
            (before.first.get(down), OLD_BELOW),
        ];
        if let Some(to) = first.get_mut(line) {
            *to = walk_row(&mut model.first, seen, 0b111, |chance, x| code(chance, 1, x, y));
        }
    }
    for (y, line) in (0..HEIGHT).zip(0_usize..) {
        let (up, down) = (line.wrapping_sub(1), line.wrapping_add(1));
        let above = row(second, up);
        let seen = [
            (first.get(line), FIRST_HERE),
            (first.get(up), FIRST_ABOVE),
            (first.get(down), FIRST_BELOW),
            (above.as_ref(), ABOVE_TWO),
            (before.second.get(line), OLD_TWO),
            (before.second.get(down), OLD_UNDER),
            (before.first.get(line), OLD_FIRST),
        ];
        if let Some(to) = second.get_mut(line) {
            *to = walk_row(&mut model.second, seen, 1, |chance, x| code(chance, 0, x, y));
        }
    }
    picture
}

/// One row of a layer. `front` is how many of the pixels in front count, as a mask.
#[inline(always)]
#[expect(clippy::inline_always, reason = "the display chip has a few milliseconds for each picture")]
fn walk_row<const CONTEXTS: usize, const LOOKS: usize>(
    chances: &mut [u16; CONTEXTS],
    seen: [Seen<'_>; LOOKS],
    front: u16,
    mut code: impl FnMut(&mut u16, u8) -> bool,
) -> [u8; ROW] {
    let mut row = [0; ROW];
    let mut left = 0_u16;
    // Each row as it passes by: bit 2 is the column being coded.
    let mut passing = seen.map(|(row, _)| u32::from(byte_of(row, 0)) << 2);
    for (column, to) in row.iter_mut().enumerate() {
        for (bits, (row, _)) in passing.iter_mut().zip(&seen) {
            *bits |= u32::from(byte_of(*row, column.wrapping_add(1))) << 10;
        }
        for x in 0..8_u8 {
            let mut number = left & front;
            for (bits, (_, look)) in passing.iter_mut().zip(&seen) {
                let [low, high, ..] = (*bits >> look.from).to_le_bytes();
                number |= (u16::from_le_bytes([low, high]) & look.mask) << look.at;
                *bits >>= 1;
            }
            let place = u8::try_from(column).unwrap_or(0).wrapping_mul(8).wrapping_add(x);
            let is_set = chances.get_mut(usize::from(number)).is_some_and(|chance| code(chance, place));
            left = left << 1 | u16::from(is_set);
            *to |= u8::from(is_set) << x;
        }
    }
    row
}

fn byte_of(row: Option<&[u8; ROW]>, at: usize) -> u8 {
    row.and_then(|row| row.get(at)).copied().unwrap_or(0)
}

/// The chance of a 0 in all surroundings, in parts of 65,536.
#[derive(Clone, Debug)]
pub struct Model {
    first: [u16; FIRST],
    second: [u16; SECOND],
}

impl Model {
    /// Not ready for use before [`Model::reset`]. It is all zeros, so that a static takes no room in the flash.
    const EMPTY: Self = Self { first: [0; FIRST], second: [0; SECOND] };

    /// Knows nothing yet.
    #[must_use]
    pub const fn new() -> Self {
        Self { first: [EVEN; FIRST], second: [EVEN; SECOND] }
    }

    fn reset(&mut self) {
        self.first.fill(EVEN);
        self.second.fill(EVEN);
    }
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

/// The part of the range that stands for a 0.
#[must_use]
pub const fn split(range: u32, chance: u16) -> u32 {
    // Both chances are above 0, and the range is at least `LOW_RANGE`, so neither part is empty.
    (range >> 16).saturating_mul(u32_from(chance))
}

/// Learns from a bit.
pub const fn learn(chance: &mut u16, is_set: bool) {
    // This never gets to 0 or 65,536: the last steps are rounded to nothing.
    *chance =
        if is_set { chance.saturating_sub(*chance >> RATE) } else { chance.saturating_add(!*chance >> RATE) };
}

const fn u32_from(value: u16) -> u32 {
    let [low, high] = value.to_le_bytes();
    u32::from_le_bytes([low, high, 0, 0])
}

/// Not a film, or a damaged one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct NoFilm;

/// A film in memory, looked over and found good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Film<'a> {
    packed: &'a [u8],
    pictures: u32,
    rate: u32,
}

impl<'a> Film<'a> {
    /// Finds the film that `bytes` start with. More may follow it.
    ///
    /// # Errors
    /// [`NoFilm`].
    pub fn open(bytes: &'a [u8]) -> Result<Self, NoFilm> {
        let (header, rest) = bytes.split_first_chunk::<HEADER>().ok_or(NoFilm)?;
        let mut words = header.as_chunks::<4>().0.iter();
        let mut word = || words.next().copied().ok_or(NoFilm);
        if word()? != MAGIC {
            return Err(NoFilm);
        }
        let pictures = u32::from_le_bytes(word()?);
        let length = usize::try_from(u32::from_le_bytes(word()?)).map_err(|_| NoFilm)?;
        let crc = u32::from_le_bytes(word()?);
        let rate = u32::from_le_bytes(word()?);
        let packed = rest.get(..length).ok_or(NoFilm)?;
        if pictures == 0 || rate == 0 || CRC.checksum(packed) != crc {
            return Err(NoFilm);
        }
        Ok(Self { packed, pictures, rate })
    }

    /// How many pictures it has, at least one.
    #[must_use]
    pub const fn pictures(&self) -> u32 {
        self.pictures
    }

    /// Pictures per second.
    #[must_use]
    pub const fn rate(&self) -> u32 {
        self.rate
    }
}

/// Plays a film, over and over.
#[derive(Clone, Debug)]
pub struct Player<'a> {
    film: Option<Film<'a>>,
    /// What is still packed. None is all zeros in a static, which an empty slice is not.
    rest: Option<&'a [u8]>,
    left: u32,
    range: u32,
    code: u32,
    model: Model,
    last: Picture,
}

impl Default for Player<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> Player<'a> {
    /// A player without a film.
    #[must_use]
    pub const fn new() -> Self {
        // `next_picture` starts the film when no picture is left.
        Self { film: None, rest: None, left: 0, range: 0, code: 0, model: Model::EMPTY, last: Picture::BLACK }
    }

    /// Puts a film in, or takes it out.
    pub const fn load(&mut self, film: Option<Film<'a>>) {
        self.film = film;
        self.rewind();
    }

    /// The film.
    #[must_use]
    pub const fn film(&self) -> Option<Film<'a>> {
        self.film
    }

    /// Goes back to the start.
    pub const fn rewind(&mut self) {
        self.left = 0;
    }

    /// Unpacks the next picture. The first follows the last. Without a film it is black.
    pub fn next_picture(&mut self) -> &Picture {
        if self.left == 0 {
            self.last = Picture::BLACK;
            let Some(film) = self.film else { return &self.last };
            self.left = film.pictures;
            let mut rest = film.packed;
            self.range = u32::MAX;
            self.code = 0;
            for _ in 0..4 {
                self.code = self.code << 8 | u32::from(next(&mut rest));
            }
            self.rest = Some(rest);
            self.model.reset();
        }
        self.left = self.left.saturating_sub(1);
        let Self { model, last, .. } = self;
        let mut rest = self.rest.unwrap_or_default();
        let (mut range, mut code) = (self.range, self.code);
        *last = walk(model, last, |chance, _, _, _| {
            let zero = split(range, *chance);
            let is_set = code >= zero;
            if is_set {
                code = code.saturating_sub(zero);
                range = range.saturating_sub(zero);
            } else {
                range = zero;
            }
            learn(chance, is_set);
            while range < LOW_RANGE {
                range <<= 8;
                code = code << 8 | u32::from(next(&mut rest));
            }
            is_set
        });
        (self.range, self.code, self.rest) = (range, code, Some(rest));
        &self.last
    }
}

/// The next byte. A film's last bytes can be left out if they are 0.
fn next(rest: &mut &[u8]) -> u8 {
    rest.split_off_first().copied().unwrap_or(0)
}
