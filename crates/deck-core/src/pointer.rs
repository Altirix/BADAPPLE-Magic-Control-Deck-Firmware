//! From fingers to a mouse: one finger moves, two scroll, and a click counts the fingers.

use serde::{Deserialize, Serialize};

use crate::{applespi::Touches, keyboard::hid::PointerReport};

const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const MIDDLE: u8 = 4;

/// How trackpad units become mouse counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Speed {
    /// Trackpad units for one count of movement.
    pub units_per_count: i32,
    /// Trackpad units for one notch of the wheel.
    pub units_per_notch: i32,
    /// Fingers up scroll the page up, as a wheel does. False scrolls the page with the fingers.
    pub wheel_direction: bool,
}

impl Default for Speed {
    fn default() -> Self {
        Self { units_per_count: 8, units_per_notch: 400, wheel_direction: false }
    }
}

/// Follows the fingers from one report to the next.
#[derive(Clone, Debug, Default)]
pub struct Pointer {
    speed: Speed,
    fingers: usize,
    centre: (i32, i32),
    /// Movement not reported yet because it was less than one count.
    rest: (i32, i32),
    buttons: u8,
}

impl Pointer {
    /// Starts with no finger down.
    #[must_use]
    pub fn new(speed: Speed) -> Self {
        Self { speed, ..Self::default() }
    }

    /// Takes one trackpad report. Returns a mouse report if there is something to tell.
    pub fn update(&mut self, touches: &Touches) -> Option<PointerReport> {
        let count = touches.fingers.len();
        let centre = centre(touches);
        // A finger landing or lifting moves the centre without any movement: start afresh.
        let (dx, dy) = if count == self.fingers {
            (centre.0.saturating_sub(self.centre.0), centre.1.saturating_sub(self.centre.1))
        } else {
            self.rest = (0, 0);
            (0, 0)
        };
        self.fingers = count;
        self.centre = centre;

        let buttons = self.buttons(touches.clicked, count);
        let mut report = PointerReport { buttons, ..PointerReport::default() };
        match count {
            1 => {
                report.x = clamp_i16(take(&mut self.rest.0, dx, self.speed.units_per_count));
                // The trackpad counts upwards, a mouse downwards.
                report.y = clamp_i16(take(&mut self.rest.1, dy.saturating_neg(), self.speed.units_per_count));
            }
            2 => {
                let dy = if self.speed.wheel_direction { dy } else { dy.saturating_neg() };
                report.pan =
                    clamp_i8(take(&mut self.rest.0, dx.saturating_neg(), self.speed.units_per_notch));
                report.wheel = clamp_i8(take(&mut self.rest.1, dy, self.speed.units_per_notch));
            }
            _ => {}
        }
        let changed = buttons != self.buttons;
        self.buttons = buttons;
        (changed || report != PointerReport { buttons, ..PointerReport::default() }).then_some(report)
    }

    /// A button stays what it was when it went down, whatever the fingers do until it is released.
    const fn buttons(&self, clicked: bool, fingers: usize) -> u8 {
        match (clicked, self.buttons) {
            (false, _) => 0,
            (true, 0) => match fingers {
                0 | 1 => LEFT,
                2 => RIGHT,
                _ => MIDDLE,
            },
            (true, held) => held,
        }
    }
}

fn centre(touches: &Touches) -> (i32, i32) {
    let count = i32::try_from(touches.fingers.len()).unwrap_or(i32::MAX);
    let sum = touches.fingers.iter().fold((0_i32, 0_i32), |(x, y), finger| {
        (x.saturating_add(i32::from(finger.x)), y.saturating_add(i32::from(finger.y)))
    });
    (sum.0.checked_div(count).unwrap_or(0), sum.1.checked_div(count).unwrap_or(0))
}

/// Adds a movement to what was left over and takes out the whole counts.
fn take(rest: &mut i32, moved: i32, unit: i32) -> i32 {
    let total = rest.saturating_add(moved);
    let counts = total.checked_div(unit).unwrap_or(0);
    *rest = total.saturating_sub(counts.saturating_mul(unit));
    counts
}

fn clamp_i16(value: i32) -> i16 {
    i16::try_from(value.clamp(-32_767, 32_767)).unwrap_or(0)
}

fn clamp_i8(value: i32) -> i8 {
    i8::try_from(value.clamp(-127, 127)).unwrap_or(0)
}
