//! From finger movement to pointer and wheel movement: acceleration, and the glide after a scroll.

use super::settings::MM;

/// Wheel units in one notch, for computers that scroll finer than notch by notch.
pub const NOTCH: i32 = 120;

/// Reports closer together or further apart than this say little about speed.
const INTERVAL_MS: core::ops::RangeInclusive<i32> = 4..=50;
/// A glide slower than this has ended, in units a second.
const GLIDE_END: i32 = 8 * MM;
/// Fingers slower than this when they lift do not throw the page.
const GLIDE_START: i32 = 40 * MM;

/// How the gain grows with speed, straight from one point to the next and level outside them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Curve(pub [CurvePoint; 4]);

/// One point of a [`Curve`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CurvePoint {
    /// Finger speed in millimetres a second.
    pub speed: u16,
    /// Gain in per cent.
    pub gain: u16,
}

const fn point(speed: u16, gain: u16) -> CurvePoint {
    CurvePoint { speed, gain }
}

impl Curve {
    /// Precise when slow, across the screen in one stroke when fast.
    pub const POINTER: Self = Self([point(10, 45), point(50, 80), point(200, 200), point(500, 320)]);
    /// One to one when slow.
    pub const SCROLL: Self = Self([point(30, 100), point(100, 150), point(300, 300), point(600, 450)]);
    /// The same gain at every speed.
    pub const FLAT: Self = Self([point(0, 100), point(1, 100), point(2, 100), point(3, 100)]);

    /// The gain in per cent at a speed in millimetres a second.
    #[must_use]
    pub fn gain(&self, speed: i32) -> i32 {
        let mut low = (0, self.0.first().map_or(100, |first| i32::from(first.gain)));
        for point in &self.0 {
            let high = (i32::from(point.speed), i32::from(point.gain));
            if speed < high.0 {
                let rise = high.1.saturating_sub(low.1).saturating_mul(speed.saturating_sub(low.0));
                return low.1.saturating_add(rise.checked_div(high.0.saturating_sub(low.0)).unwrap_or(0));
            }
            low = high;
        }
        low.1
    }
}

/// Follows a movement: its speed, and what was too little to report yet.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Motion {
    /// Units a second, averaged.
    velocity: (i32, i32),
    rest: (i32, i32),
}

impl Motion {
    /// Takes a movement over some milliseconds. `unit` is how far the finger moves for one count at a gain of
    /// 100 %.
    pub(super) fn update(
        &mut self,
        delta: (i32, i32),
        interval_ms: i32,
        curve: &Curve,
        percent: u16,
        unit: i32,
    ) -> (i32, i32) {
        let interval = interval_ms.clamp(*INTERVAL_MS.start(), *INTERVAL_MS.end());
        let average = |old: i32, moved: i32| {
            let new = moved.saturating_mul(1_000).checked_div(interval).unwrap_or(0);
            old.saturating_add(new).div_euclid(2)
        };
        self.velocity = (average(self.velocity.0, delta.0), average(self.velocity.1, delta.1));
        let gain = curve.gain(length(self.velocity).div_euclid(MM));
        self.emit(delta, gain, percent, unit)
    }

    fn emit(&mut self, delta: (i32, i32), gain: i32, percent: u16, unit: i32) -> (i32, i32) {
        // Tenths of a per cent hold any gain and any movement of the pad in 32 bits.
        let gain = gain.saturating_mul(i32::from(percent)).div_euclid(10);
        let unit = unit.saturating_mul(1_000);
        (
            take(&mut self.rest.0, delta.0.saturating_mul(gain), unit),
            take(&mut self.rest.1, delta.1.saturating_mul(gain), unit),
        )
    }
}

/// A page still moving after the fingers have left.
#[derive(Clone, Copy, Debug)]
pub(super) struct Glide {
    motion: Motion,
    gain: i32,
}

impl Glide {
    /// Lets go of a scroll, if it was fast enough.
    pub(super) fn start(motion: Motion, curve: &Curve, half_life_ms: u16) -> Option<Self> {
        let speed = length(motion.velocity);
        // The gain stays that of the moment of letting go, or the page would slow down twice.
        (half_life_ms > 0 && speed >= GLIDE_START)
            .then(|| Self { motion, gain: curve.gain(speed.div_euclid(MM)) })
    }

    /// Moves on. Returns the movement, and whether there is more to come.
    pub(super) fn step(
        &mut self,
        interval_ms: i32,
        half_life_ms: u16,
        percent: u16,
        unit: i32,
    ) -> ((i32, i32), bool) {
        let interval = interval_ms.clamp(1, *INTERVAL_MS.end());
        let velocity = self.motion.velocity;
        let moved = |speed: i32| speed.saturating_mul(interval).div_euclid(1_000);
        let counts = self.motion.emit((moved(velocity.0), moved(velocity.1)), self.gain, percent, unit);
        // ln 2 is 0.693.
        let decay = i32::from(half_life_ms).saturating_mul(1_000);
        let slower = |speed: i32| {
            let loss = speed.saturating_mul(interval.saturating_mul(693)).checked_div(decay);
            speed.saturating_sub(loss.unwrap_or(speed))
        };
        self.motion.velocity = (slower(velocity.0), slower(velocity.1));
        (counts, length(self.motion.velocity) > GLIDE_END)
    }
}

/// The length of a movement.
pub(super) fn length((x, y): (i32, i32)) -> i32 {
    let square = |value: i32| u64::from(value.unsigned_abs()).saturating_mul(u64::from(value.unsigned_abs()));
    i32::try_from(square(x).saturating_add(square(y)).isqrt()).unwrap_or(i32::MAX)
}

/// Adds a movement to what was left over and takes out the whole counts.
pub(crate) fn take(rest: &mut i32, moved: i32, unit: i32) -> i32 {
    let total = rest.saturating_add(moved);
    let counts = total.checked_div(unit).unwrap_or(0);
    *rest = total.saturating_sub(counts.saturating_mul(unit));
    counts
}
