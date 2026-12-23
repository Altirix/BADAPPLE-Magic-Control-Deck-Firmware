//! A film on the bar: its pictures side by side, each one behind the one nearer to the finger.

use core::ops::Range;

use super::{Canvas, Column};
use crate::film::{Film, HEIGHT, Picture, Player, WIDTH};

const _: () = assert!(HEIGHT == 60 && WIDTH == 80, "a picture is as high as the bar");
/// Places for a picture on the longest bar, those cut off at its ends included.
const PLACES: u16 = 28;
/// The same as a length: the last pictures, which is as far back as a place can be.
const KEPT: usize = 28;
/// [`WIDTH`] in the bar's numbers.
const WIDE: u16 = 80;
/// From one grey to the next.
const GREY: u8 = 85;

/// Plays a film along the bar. It is too big to be moved about: keep it in a static.
#[derive(Debug)]
pub struct Reel<'a> {
    player: Player<'a>,
    /// The last pictures. The newest is at `newest`, and the older ones are in front of it, around the end.
    pictures: [Picture; KEPT],
    newest: usize,
    /// When it started, and how many pictures there have been.
    started: Option<u64>,
    played: u64,
    /// The place with the newest picture.
    middle: u16,
}

impl Default for Reel<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> Reel<'a> {
    /// Without a film.
    #[must_use]
    #[expect(clippy::large_stack_arrays, reason = "the firmware calls it for a static, at compile time")]
    pub const fn new() -> Self {
        Self {
            player: Player::new(),
            pictures: [Picture::BLACK; KEPT],
            newest: 0,
            started: None,
            played: 0,
            middle: 0,
        }
    }

    /// Puts a film in, or takes it out.
    pub const fn load(&mut self, film: Option<Film<'a>>) {
        self.player.load(film);
        self.started = None;
    }

    /// Whether there is something to play.
    #[must_use]
    pub const fn has_film(&self) -> bool {
        self.player.film().is_some()
    }

    /// Stops. It starts from the beginning the next time.
    pub(super) const fn stop(&mut self) {
        self.started = None;
    }

    /// Draws the bar if it is time for another picture, and returns what changed.
    pub(super) fn draw(
        &mut self,
        canvas: &mut impl Canvas,
        length: u16,
        finger: Option<u16>,
        now: u64,
    ) -> Option<Range<u16>> {
        let rate = u64::from(self.player.film()?.rate());
        // The pictures at both ends are cut off by as much.
        let cut = (WIDE / 2).saturating_sub(length % WIDE / 2);
        let goal = finger.unwrap_or(length / 2).saturating_add(cut) / WIDE;
        let started = if let Some(started) = self.started {
            started
        } else {
            self.player.rewind();
            self.pictures.fill(Picture::BLACK);
            self.played = 0;
            self.middle = goal;
            self.started = Some(now);
            now
        };
        let due = now.saturating_sub(started).saturating_mul(rate) / 1_000;
        let mut late = due.saturating_add(1).saturating_sub(self.played);
        if late == 0 {
            return None;
        }
        if late > u64::from(PLACES) {
            // Something held it up. Go on from here, not in fast motion.
            self.started =
                Some(now.saturating_sub(self.played.saturating_mul(1_000).checked_div(rate).unwrap_or(0)));
            late = 1;
        }
        for _ in 0..late {
            self.newest = self.newest.wrapping_add(1) % KEPT;
            let picture = *self.player.next_picture();
            if let Some(newest) = self.pictures.get_mut(self.newest) {
                *newest = picture;
            }
            self.played = self.played.saturating_add(1);
            // One place at a time, so that the pictures run on without a jump.
            self.middle = match self.middle.cmp(&goal) {
                core::cmp::Ordering::Less => self.middle.saturating_add(1),
                core::cmp::Ordering::Equal => goal,
                core::cmp::Ordering::Greater => self.middle.saturating_sub(1),
            };
        }
        for x in 0..length {
            let at = x.saturating_add(cut);
            let age = usize::from((at / WIDE).abs_diff(self.middle));
            let place = self.newest.saturating_add(KEPT).saturating_sub(age) % KEPT;
            let mut column: Column = [[0; 3]; 60];
            if let Some(picture) = self.pictures.get(place) {
                let greys = picture.column(u8::try_from(at % WIDE).unwrap_or(0));
                for (pixel, grey) in column.iter_mut().zip(greys) {
                    *pixel = [grey.wrapping_mul(GREY); 3];
                }
            }
            canvas.column(x, &column);
        }
        Some(0..length)
    }
}
