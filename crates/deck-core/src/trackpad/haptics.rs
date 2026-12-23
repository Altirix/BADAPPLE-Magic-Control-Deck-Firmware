//! What a click feels like.
//!
//! The pad does not move. A magnet behind it taps against the finger when it is pressed, and that is the click.

use heapless::Vec;
use serde::{Deserialize, Serialize};

use super::settings::MM;
use crate::applespi::{Command, Event};

/// Something to feel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Effect {
    /// The pad is pressed.
    Press,
    /// The pad is let go.
    Release,
    /// The pad is pressed through to its second click.
    DeepPress,
    /// Back from the second click to the first.
    DeepRelease,
    /// A gesture was understood, or a dial moved on by a step.
    Tick,
}

/// One tap of the magnet, as the actuator takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Pulse {
    /// 0 to 255.
    pub strength: u8,
    /// 0 to 255. Higher is duller.
    pub softness: u8,
    /// The full click. False plays the shorter tick.
    pub full: bool,
}

/// How the clicks feel. The other effects are set in per cent of the press.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Haptics {
    /// Strength of the press, 0 to 255. Zero switches every effect off.
    pub strength: u8,
    /// Softness of all effects, 0 to 255. Low is crisp, high is dull.
    pub softness: u8,
    /// Strength of letting go.
    pub release_percent: u8,
    /// Strength of the second click.
    pub deep_percent: u8,
    /// Strength of the ticks of gestures and dials.
    pub tick_percent: u8,
}

impl Haptics {
    /// The press is what the authors of `applespi-haptic` settled on, on a 12-inch `MacBook`.
    pub const DEFAULT: Self =
        Self { strength: 150, softness: 32, release_percent: 100, deep_percent: 130, tick_percent: 40 };

    /// The tap to play for an effect, if it is not switched off. `gentle` halves it, for a battery that a full
    /// click would pull down.
    #[must_use]
    pub fn pulse(self, effect: Effect, gentle: bool) -> Option<Pulse> {
        let (percent, full) = match effect {
            Effect::Press => (100, true),
            Effect::Release => (self.release_percent, false),
            Effect::DeepPress => (self.deep_percent, true),
            Effect::DeepRelease => (self.deep_percent, false),
            Effect::Tick => (self.tick_percent, false),
        };
        let percent = if gentle { percent.div_euclid(2) } else { percent };
        let strength = u16::from(self.strength).saturating_mul(u16::from(percent)).div_euclid(100);
        let strength = u8::try_from(strength).unwrap_or(u8::MAX);
        (strength > 0).then_some(Pulse { strength, softness: self.softness, full })
    }
}

impl Default for Haptics {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Looks after the actuator: finds it, takes it over, and plays a click again when it had forgotten that.
#[derive(Clone, Copy, Debug, Default)]
pub struct Actuator {
    found: bool,
    /// The click under way, until it has been tried twice.
    playing: Option<Pulse>,
}

impl Actuator {
    /// The command for a tap, if there is an actuator.
    pub const fn play(&mut self, pulse: Pulse) -> Option<Command> {
        if !self.found {
            return None;
        }
        self.playing = Some(pulse);
        Some(Command::Play(pulse))
    }

    /// Takes what the trackpad's controller sent. Returns what to send back.
    pub fn event(&mut self, event: &Event) -> Vec<Command, 2> {
        let again = match event {
            Event::Actuator(found) => {
                self.found = *found;
                if !found {
                    return Vec::new();
                }
                None
            }
            Event::NotPlayed => match self.playing.take() {
                Some(pulse) => Some(Command::Play(pulse)),
                None => return Vec::new(),
            },
            Event::Keys(_)
            | Event::RollOver
            | Event::Touches(_)
            | Event::Identity { .. }
            | Event::Done
            | Event::Partial
            | Event::Other { .. } => return Vec::new(),
        };
        core::iter::once(Command::TakeActuator).chain(again).collect()
    }
}

/// Finger movement for one step.
const STEP: i32 = 4 * MM;
/// What one step changes, of 255.
const STEP_SIZE: i16 = 15;

/// Sets the click by feel: up is stronger, right is softer, and every step plays the click it leads to.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tuner {
    moved: (i32, i32),
}

impl Tuner {
    /// Takes a movement to the right and up. Returns whether anything changed.
    pub fn moved(&mut self, (dx, dy): (i32, i32), haptics: &mut Haptics) -> bool {
        let before = *haptics;
        self.moved = (self.moved.0.saturating_add(dx), self.moved.1.saturating_add(dy));
        haptics.softness = step(&mut self.moved.0, haptics.softness);
        haptics.strength = step(&mut self.moved.1, haptics.strength);
        *haptics != before
    }
}

fn step(moved: &mut i32, value: u8) -> u8 {
    let steps = super::motion::take(moved, 0, STEP);
    let change = i16::try_from(steps).unwrap_or(0).saturating_mul(STEP_SIZE);
    u8::try_from(i16::from(value).saturating_add(change).clamp(0, 255)).unwrap_or(value)
}
