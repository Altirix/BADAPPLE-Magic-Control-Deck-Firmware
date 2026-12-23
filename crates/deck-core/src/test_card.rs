//! Pictures for trying the Touch Bar display.

use crate::panel::{Frame, WIDTH};

/// A colour: red, green, blue.
pub type Colour = [u8; 3];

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
    /// A white line every 100 pixels along the bar and a red one every 500, from the left end: counting them gives
    /// the length of the glass. The top edge is green and the bottom edge blue, which shows a flipped picture.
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

    /// The colour of a pixel: `x` from the left end of a bar `length` pixels long, `y` from the top.
    #[must_use]
    pub fn pixel(self, x: u16, y: u16, length: u16) -> Colour {
        match self {
            Self::Solid(colour) => colour,
            Self::Thirds => match x.checked_div(length.div_ceil(3)) {
                Some(0) => RED,
                Some(1) => GREEN,
                _ => BLUE,
            },
            Self::Gradient => {
                let last = u32::from(length.saturating_sub(1));
                let level = u32::from(x).saturating_mul(255).checked_div(last).unwrap_or(0);
                [u8::try_from(level).unwrap_or(u8::MAX); 3]
            }
            Self::Checks if (x / 10 % 2) == (y / 10 % 2) => WHITE,
            Self::Ruler if x.is_multiple_of(500) => RED,
            Self::Ruler if x.is_multiple_of(100) => WHITE,
            Self::Ruler if y == 0 => GREEN,
            Self::Ruler if y == WIDTH.saturating_sub(1) => BLUE,
            Self::Checks | Self::Ruler => BLACK,
        }
    }

    /// Fills the frame with the picture.
    pub fn draw(self, frame: &mut Frame) {
        let length = frame.length();
        for x in 0..length {
            for y in 0..WIDTH {
                frame.set(x, y, self.pixel(x, y, length));
            }
        }
    }
}
