//! Which layer is on, and what the keys held mean.
//!
//! A key keeps the meaning it had when it was pressed. Letting go of the layer key first therefore never turns a
//! held arrow into a letter.

use super::{
    Key, KeySet,
    keymap::{Action, Command, Layer, Options, Output, action, secret},
};

/// Longest press of caps lock that still counts as caps lock, in milliseconds.
pub const TAP_WITHIN: u64 = 200;
/// How long the computer then sees caps lock held, in milliseconds. A Mac ignores a shorter press.
pub const TAP_LENGTH: u64 = 100;

const CODES: usize = 256;

/// Turns the keys held into what the computer is told.
#[derive(Clone, Debug)]
pub struct Layers {
    held: KeySet,
    /// The layer each held key was pressed on, by key code.
    pressed_on: [Layer; CODES],
    /// The keys held that were pressed for a secret screen. The computer hears nothing of them.
    secret: KeySet,
    active: Layer,
    numbers: bool,
    /// Caps lock is held and nothing else was pressed since. Letting go by this time makes it a tap.
    tap_by: Option<u64>,
    /// The computer sees caps lock held until then.
    tapped_until: Option<u64>,
}

impl Default for Layers {
    fn default() -> Self {
        Self::new()
    }
}

impl Layers {
    /// Starts on the base layer with nothing held.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            held: KeySet::EMPTY,
            pressed_on: [Layer::Base; CODES],
            secret: KeySet::EMPTY,
            active: Layer::Base,
            numbers: false,
            tap_by: None,
            tapped_until: None,
        }
    }

    /// The layer the next key press lands on.
    #[must_use]
    pub const fn active(&self) -> Layer {
        self.active
    }

    /// When [`Layers::update`] must be called again, even if no key moves by then.
    #[must_use]
    pub const fn next_update(&self) -> Option<u64> {
        self.tapped_until
    }

    /// Forgets a tap of caps lock that is under way: the computer it was meant for is gone.
    pub const fn forget_tap(&mut self) {
        self.tap_by = None;
        self.tapped_until = None;
    }

    /// Takes the keys held now, and the time in milliseconds. Calling it more often than needed does no harm.
    pub fn update(&mut self, held: &KeySet, options: Options, now: u64) -> Output {
        let before = core::mem::replace(&mut self.held, *held);
        if self.tapped_until.is_some_and(|end| now >= end) {
            self.tapped_until = None;
        }
        let layer_key = options.caps_lock_layer.then_some(Key::CAPS_LOCK);
        if layer_key.is_some() {
            self.caps_lock(&before, now);
        }
        self.active = self.choose(options);

        let shift = held.contains(Key::LEFT_SHIFT) || held.contains(Key::RIGHT_SHIFT);
        self.secret = self.secret.iter().filter(|key| held.contains(*key)).collect();
        for key in held.iter().filter(|key| !before.contains(*key) && Some(*key) != layer_key) {
            self.tap_by = None;
            if let Some(layer) = self.pressed_on.get_mut(usize::from(key.0)) {
                *layer = self.active;
            }
            if self.active == Layer::Fn && shift && secret(key).is_some() {
                self.secret.insert(key);
            }
            if action(self.active, key, options) == Action::ToggleNumbers {
                self.numbers = !self.numbers;
            }
        }
        self.output(layer_key, options)
    }

    fn caps_lock(&mut self, before: &KeySet, now: u64) {
        match (before.contains(Key::CAPS_LOCK), self.held.contains(Key::CAPS_LOCK)) {
            (false, true) => {
                self.tap_by = Some(now.saturating_add(TAP_WITHIN));
                self.tapped_until = None;
            }
            (true, false) if self.tap_by.take().is_some_and(|end| now <= end) => {
                // With the numbers on, a tap is the way out of them.
                if self.numbers {
                    self.numbers = false;
                } else {
                    self.tapped_until = Some(now.saturating_add(TAP_LENGTH));
                }
            }
            _ => {}
        }
    }

    const fn choose(&self, options: Options) -> Layer {
        if self.held.fn_held {
            Layer::Fn
        } else if options.caps_lock_layer && self.held.contains(Key::CAPS_LOCK) {
            Layer::Navigation
        } else if self.numbers {
            Layer::Numbers
        } else {
            Layer::Base
        }
    }

    fn output(&self, layer_key: Option<Key>, options: Options) -> Output {
        let mut output = Output::default();
        for key in self.held.iter().filter(|key| Some(*key) != layer_key) {
            if self.secret.contains(key) {
                output.command = secret(key).map(Command::Secret);
                continue;
            }
            let layer = self.pressed_on.get(usize::from(key.0)).copied().unwrap_or_default();
            match action(layer, key, options) {
                Action::Key(key) => output.keys.insert(key),
                Action::Media(media) => output.media = Some(media),
                Action::Command(command) => output.command = Some(command),
                Action::ToggleNumbers => {}
            }
        }
        if self.tapped_until.is_some() {
            output.keys.insert(Key::CAPS_LOCK);
        }
        output
    }
}
