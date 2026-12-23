//! A film in black and white, packed small enough for the Touch Bar's flash.
//!
//! Each pixel is guessed from those around it and from the picture before, and only what the guess got wrong costs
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
pub const MAGIC: [u8; 4] = *b"FLM1";
/// Finds damage to a film.
pub const CRC: Crc<u32, Table<16>> = Crc::<u32, Table<16>>::new(&CRC_32_ISO_HDLC);

/// How many surroundings a pixel can have, as [`surroundings`] counts them.
const CONTEXTS: usize = 1 << 13;
/// An even chance.
const EVEN: u16 = 1 << 15;
/// How fast the chances follow what is seen.
const RATE: u32 = 5;
/// The coder takes the next byte when its range is below this.
pub const LOW_RANGE: u32 = 1 << 24;

/// A picture. The first pixel of a row is its bit 0, and a white one is 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture(pub [u128; ROWS]);

/// [`HEIGHT`] as a length.
const ROWS: usize = 60;

impl Picture {
    /// All black.
    pub const BLACK: Self = Self([0; ROWS]);

    /// Whether a pixel is white. Outside the picture none is.
    #[must_use]
    pub fn is_white(&self, x: u8, y: u8) -> bool {
        self.0.get(usize::from(y)).is_some_and(|row| row.checked_shr(u32::from(x)).unwrap_or(0) & 1 == 1)
    }
}

/// Goes through a picture pixel by pixel. `code` is given each one's chance and says whether it is white: a decoder
/// reads that from the film, and an encoder knows it and writes it down.
///
/// # Errors
/// Those of `code`, with the picture unfinished.
pub fn walk<E>(
    model: &mut Model,
    before: &Picture,
    mut code: impl FnMut(&mut u16, u8, u8) -> Result<bool, E>,
) -> Result<Picture, E> {
    let mut picture = Picture::BLACK;
    // The two rows above, and the picture before from the row above on. Two columns are to the left of the first.
    let (mut above, mut second) = (0, 0);
    let mut old_above = 0;
    let mut old_rows = before.0.iter().map(|row| row << 2);
    let mut old = old_rows.next().unwrap_or(0);
    for (y, row) in (0..HEIGHT).zip(&mut picture.0) {
        let old_below = old_rows.next().unwrap_or(0);
        let mut left = 0;
        for x in 0..WIDTH {
            let near = Surroundings { left, above, second, old_above, old, old_below };
            let is_white = match model.0.get_mut(near.number(x)) {
                Some(chance) => code(chance, x, y)?,
                None => false,
            };
            left = (left << 1 | u16::from(is_white)) & 0b111;
            *row |= u128::from(is_white) << x;
        }
        (second, above) = (above, *row << 2);
        (old_above, old) = (old, old_below);
    }
    Ok(picture)
}

/// The rows around a pixel, each with two columns more on the left.
struct Surroundings {
    /// The three pixels in front of it.
    left: u16,
    above: u128,
    second: u128,
    old_above: u128,
    old: u128,
    old_below: u128,
}

impl Surroundings {
    /// These surroundings as a number: what is white of the three pixels in front, four of the row above, one of
    /// that above it, and five of the picture before.
    fn number(&self, x: u8) -> usize {
        let part = |row: u128, first: u32, mask: u8| {
            let [low, ..] = row.unbounded_shr(u32::from(x).saturating_add(first)).to_le_bytes();
            usize::from(low & mask)
        };
        usize::from(self.left)
            | part(self.above, 1, 0b1111) << 3
            | part(self.second, 2, 1) << 7
            | part(self.old, 1, 0b111) << 8
            | part(self.old_above, 2, 1) << 11
            | part(self.old_below, 2, 1) << 12
    }
}

/// The chance of a black pixel for all surroundings, in parts of 65,536.
#[derive(Clone, Debug)]
pub struct Model([u16; CONTEXTS]);

impl Model {
    /// Knows nothing yet.
    #[must_use]
    pub const fn new() -> Self {
        Self([EVEN; CONTEXTS])
    }
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

/// The part of the range that stands for black.
#[must_use]
pub const fn split(range: u32, chance: u16) -> u32 {
    // Both chances are above 0, and the range is at least `LOW_RANGE`, so neither part is empty.
    (range >> 16).saturating_mul(u32_from(chance))
}

/// Learns from a pixel.
pub const fn learn(chance: &mut u16, is_white: bool) {
    // This never gets to 0 or 65,536: the last steps are rounded to nothing.
    *chance = if is_white {
        chance.saturating_sub(*chance >> RATE)
    } else {
        chance.saturating_add(!*chance >> RATE)
    };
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
    film: Film<'a>,
    rest: &'a [u8],
    left: u32,
    range: u32,
    code: u32,
    model: Model,
    last: Picture,
}

impl<'a> Player<'a> {
    /// Before the first picture.
    #[must_use]
    pub const fn new(film: Film<'a>) -> Self {
        // `next_picture` starts the film when no picture is left.
        Self { film, rest: &[], left: 0, range: u32::MAX, code: 0, model: Model::new(), last: Picture::BLACK }
    }

    /// Unpacks the next picture. The first follows the last.
    pub fn next_picture(&mut self) -> &Picture {
        if self.left == 0 {
            self.left = self.film.pictures;
            self.rest = self.film.packed;
            self.range = u32::MAX;
            self.code = 0;
            for _ in 0..4 {
                self.code = self.code << 8 | u32::from(next(&mut self.rest));
            }
            self.model.0.fill(EVEN);
            self.last = Picture::BLACK;
        }
        self.left = self.left.saturating_sub(1);
        let Self { rest, range, code, model, last, .. } = self;
        let picture = walk(model, last, |chance, _, _| {
            let black = split(*range, *chance);
            let is_white = *code >= black;
            if is_white {
                *code = code.saturating_sub(black);
                *range = range.saturating_sub(black);
            } else {
                *range = black;
            }
            learn(chance, is_white);
            while *range < LOW_RANGE {
                *range <<= 8;
                *code = *code << 8 | u32::from(next(rest));
            }
            Ok::<_, core::convert::Infallible>(is_white)
        });
        let Ok(picture) = picture;
        self.last = picture;
        &self.last
    }
}

/// The next byte. A film's last bytes can be left out if they are 0.
fn next(rest: &mut &[u8]) -> u8 {
    rest.split_off_first().copied().unwrap_or(0)
}
