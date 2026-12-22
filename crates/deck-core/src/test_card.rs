//! Pictures for trying the Touch Bar display, made one line of the short side at a time.

use crate::panel::{LENGTH, LINE_BYTES};

/// A colour: red, green, blue.
pub type Colour = [u8; 3];

const THIRD: u16 = LENGTH.div_ceil(3);
/// The last line of the bar, as wide as the gradient's sums need.
const LAST: u32 = 2_169;
const _: () = assert!(LENGTH == 2_170, "change `LAST` as well");

const BLACK: Colour = [0; 3];
const WHITE: Colour = [255; 3];
const RED: Colour = [255, 0, 0];
const GREEN: Colour = [0, 255, 0];
const BLUE: Colour = [0, 0, 255];

/// One picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Card {
    /// One colour everywhere: shows dead pixels and uneven light.
    Solid(Colour),
    /// Red, green and blue thirds along the bar: shows swapped colours.
    Thirds,
    /// Black to white along the bar: shows missing steps.
    Gradient,
    /// Black and white squares of 10 pixels: shows shifted or skipped lines.
    Checks,
    /// A white line every 100 pixels along the bar, a red one every 500, and green long edges: counting the lines
    /// gives the length of the glass.
    Ruler,
}

impl Card {
    /// Every picture, in the order `try-screen` shows them.
    pub const ALL: [Self; 9] = [
        Self::Thirds,
        Self::Solid(RED),
        Self::Solid(GREEN),
        Self::Solid(BLUE),
        Self::Solid(WHITE),
        Self::Solid(BLACK),
        Self::Gradient,
        Self::Checks,
        Self::Ruler,
    ];

    /// The colour of a pixel: `along` the bar from the first line sent, and `across` it.
    #[must_use]
    pub fn pixel(self, along: u16, across: u16) -> Colour {
        match self {
            Self::Solid(colour) => colour,
            Self::Thirds => match along / THIRD {
                0 => RED,
                1 => GREEN,
                _ => BLUE,
            },
            Self::Gradient => {
                let level = u32::from(along).saturating_mul(255) / LAST;
                [u8::try_from(level).unwrap_or(u8::MAX); 3]
            }
            Self::Checks if (along / 10 % 2) == (across / 10 % 2) => WHITE,
            Self::Ruler if along.is_multiple_of(500) => RED,
            Self::Ruler if along.is_multiple_of(100) => WHITE,
            Self::Ruler if across == 0 || across == crate::panel::WIDTH.saturating_sub(1) => GREEN,
            Self::Checks | Self::Ruler => BLACK,
        }
    }

    /// The command that adds line `along` below the last one, with its pixels.
    #[must_use]
    pub fn line(self, along: u16) -> [u8; LINE_BYTES + 1] {
        let mut line = [0; LINE_BYTES + 1];
        if let Some((command, pixels)) = line.split_first_mut() {
            *command = 0x3C;
            for (across, pixel) in (0..).zip(pixels.chunks_exact_mut(3)) {
                pixel.copy_from_slice(&self.pixel(along, across));
            }
        }
        line
    }
}
