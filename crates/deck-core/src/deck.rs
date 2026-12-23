//! The middle of the deck: everything that happens goes in as an [`Input`], everything to be done comes out as an
//! [`Effect`].
//!
//! It touches no hardware and never waits, so the host tests can play any story through it. A new feature is a new
//! input, a new effect, or both; the tasks in `firmware/core` only carry them to and from the parts.

use serde::{Deserialize, Serialize};

use crate::{
    applespi::Touches,
    battery::Load,
    capacity::Capacity,
    keyboard::{
        Key, KeySet,
        hid::{KeyboardReport, PointerReport},
        keymap::{Command, Output},
        layers::Layers,
    },
    link::{DeckState, Press, ToTouchBar},
    outbox::Report,
    selftest::Model,
    settings::Settings,
    trackpad::{
        self, Engine,
        haptics::{self, Pulse},
    },
};

/// How the trackpad moves things, and what its gestures do.
const TRACKPAD: trackpad::settings::Settings = trackpad::settings::Settings::DEFAULT;

/// Steps of the keyboard light, dark to full.
const LIGHT_STEPS: [u8; 7] = [0, 32, 56, 96, 144, 200, 255];

/// The Touch Bar's brightness when the battery allows the least: its keys must stay readable.
const LEAST_BRIGHTNESS: u8 = 24;

/// How long a key that steps the light is held before it repeats, and then how often, in milliseconds.
const REPEAT_AFTER: u64 = 500;
const REPEAT_EVERY: u64 = 200;

/// A way to a computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Host {
    /// The cable on right port A.
    Usb,
    /// The receiver dongle.
    Dongle,
    /// A computer's own Bluetooth.
    Bluetooth,
}

impl Host {
    /// Every way, best first: the order they are tried in.
    pub const ALL: [Self; 3] = [Self::Usb, Self::Dongle, Self::Bluetooth];

    const fn slot(self) -> u8 {
        match self {
            Self::Usb => 1,
            Self::Dongle => 1 << 1,
            Self::Bluetooth => 1 << 2,
        }
    }
}

/// A set of [`Host`]s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Hosts(u8);

impl Hosts {
    /// None of them.
    pub const NONE: Self = Self(0);

    /// Whether one is among them.
    #[must_use]
    pub const fn contains(self, host: Host) -> bool {
        self.0 & host.slot() != 0
    }

    const fn set(&mut self, host: Host, on: bool) {
        self.0 = if on { self.0 | host.slot() } else { self.0 & !host.slot() };
    }
}

/// Where the power comes from and goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Charge {
    /// Running from the battery.
    Discharging,
    /// The battery is being charged.
    Charging,
    /// The same, for the last few percent.
    NearlyFull,
    /// On a charger, and full.
    Full,
    /// On a charger, but not charging.
    Paused,
    /// Not charging because something is wrong.
    Fault,
}

/// How full the battery is, and how charging goes. The voltages and the current are rounded, so that noise does not
/// look like news.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Battery {
    /// 0 to 100, if known.
    pub percent: Option<u8>,
    /// Whether it is being charged.
    pub charge: Charge,
    /// Battery voltage, to 100 mV.
    pub voltage_mv: u16,
    /// Current into the battery, to 50 mA. Negative while it runs down.
    pub current_ma: i16,
    /// Voltage of the charger plugged in, to 100 mV. 0 without one.
    pub input_mv: u16,
    /// Minutes until it is full, or empty while it runs down, if known.
    pub minutes: Option<u16>,
}

/// Something that happened.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Input {
    /// The model is known, and its keyboard has power.
    Ready(Model),
    /// The keys now held on the keyboard.
    Keys(KeySet),
    /// The fingers now on the trackpad.
    Touches(Touches),
    /// What is now held on the Touch Bar.
    TouchBar(Option<Press>),
    /// Something asked of the deck itself.
    Command(Command),
    /// The Touch Bar's controller started, and knows nothing.
    TouchBarStarted,
    /// A computer can be reached, or no longer.
    Connected(Host, bool),
    /// A computer switched its caps lock.
    CapsLock(Host, bool),
    /// The battery was measured. `None` without one.
    Battery(Option<Battery>),
    /// How much the battery lets the deck draw.
    Load(Load),
    /// A battery test ended with this.
    Tested(Capacity),
    /// The time [`Deck::next_tick`] asked for has come.
    Tick,
}

/// Something to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Effect {
    /// Tell a computer.
    Tell(Host, Report),
    /// Tap against the fingers on the trackpad.
    Tap(Pulse),
    /// Switch the caps-lock light.
    CapsLight(bool),
    /// Set the keyboard light.
    KeyLight(u8),
    /// Tell the Touch Bar.
    TouchBar(ToTouchBar),
    /// Keep the settings.
    Save(Settings),
}

/// Everything the deck knows.
#[derive(Clone, Debug)]
pub struct Deck {
    settings: Settings,
    model: Option<Model>,
    keyboard: KeySet,
    layers: Layers,
    touch_bar: Option<Press>,
    trackpad: Engine,
    /// What the trackpad's gestures hold, and when its engine wants to go on.
    gesture: trackpad::Response,
    battery: Option<Battery>,
    load: Load,
    connected: Hosts,
    caps_lock: Hosts,
    host: Option<Host>,
    /// What the computer in use was last told.
    told: Output,
    buttons: u8,
    /// The computer changed while keys were held: they must not type on the new one.
    waiting_for_release: bool,
    /// When the command held runs again.
    repeat_at: Option<u64>,
    shown: Option<DeckState>,
    caps_light: bool,
}

impl Deck {
    /// Starts with nothing held and no computer.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            model: None,
            keyboard: KeySet::EMPTY,
            layers: Layers::new(),
            touch_bar: None,
            trackpad: Engine::new(),
            gesture: trackpad::Response::default(),
            battery: None,
            load: Load::Normal,
            connected: Hosts::default(),
            caps_lock: Hosts::default(),
            host: None,
            told: Output::default(),
            buttons: 0,
            waiting_for_release: false,
            repeat_at: None,
            shown: None,
            caps_light: false,
        }
    }

    /// The computer in use.
    #[must_use]
    pub const fn host(&self) -> Option<Host> {
        self.host
    }

    /// The computers that can be reached.
    #[must_use]
    pub const fn connected(&self) -> Hosts {
        self.connected
    }

    /// The settings now.
    #[must_use]
    pub const fn settings(&self) -> Settings {
        self.settings
    }

    /// How much the battery lets the deck draw.
    #[must_use]
    pub const fn load(&self) -> Load {
        self.load
    }

    /// When to come back with [`Input::Tick`] if nothing else happens before. It may change with every input.
    #[must_use]
    pub fn next_tick(&self) -> Option<u64> {
        self.repeat_at.into_iter().chain(self.layers.next_update()).chain(self.gesture.wake_at).min()
    }

    /// Takes one input, and hands every effect to `out` in order. `now` is in milliseconds and never goes back.
    pub fn handle(&mut self, now: u64, input: Input, out: &mut impl FnMut(Effect)) {
        match input {
            Input::Ready(model) => {
                self.model = Some(model);
                out(self.key_light());
            }
            Input::Keys(held) => {
                self.keyboard = held;
                self.trackpad.keys(&held, now);
                self.keys_changed(now, out);
            }
            Input::TouchBar(held) => {
                self.touch_bar = held;
                self.keys_changed(now, out);
            }
            Input::Touches(touches) => {
                let haptics = &mut self.settings.haptics;
                let response = self.trackpad.touched(&touches, now, &TRACKPAD, haptics);
                self.fingers_did(now, response, out);
            }
            Input::TouchBarStarted => {
                // It may have stopped with a key held.
                self.touch_bar = None;
                self.keys_changed(now, out);
                self.shown = None;
                out(self.touch_bar_brightness());
            }
            Input::Connected(host, connected) => {
                self.connected.set(host, connected);
                if !connected {
                    self.caps_lock.set(host, false);
                }
                self.choose_host(out);
            }
            Input::CapsLock(host, on) => self.caps_lock.set(host, on),
            Input::Battery(battery) => self.battery = battery,
            Input::Load(load) => {
                if load != self.load {
                    self.load = load;
                    out(self.key_light());
                    out(self.touch_bar_brightness());
                }
            }
            Input::Tested(capacity) => {
                self.settings.battery_test = Some(capacity);
                out(Effect::Save(self.settings));
            }
            Input::Command(command) => self.command(command, out),
            Input::Tick => {
                if self.gesture.wake_at.is_some_and(|at| at <= now) {
                    let response = self.trackpad.tick(now, &TRACKPAD);
                    self.fingers_did(now, response, out);
                }
                if self.layers.next_update().is_some_and(|at| at <= now) {
                    self.keys_changed(now, out);
                }
                if self.repeat_at.is_some_and(|at| at <= now)
                    && let Some(command) = self.told.command
                {
                    self.repeat_at = Some(now.saturating_add(REPEAT_EVERY));
                    self.command(command, out);
                }
            }
        }
        self.show(out);
    }

    /// The keyboard light as set, or less to spare the battery.
    const fn key_light(&self) -> Effect {
        let level = self.settings.key_light;
        Effect::KeyLight(match self.load {
            Load::Normal => level,
            Load::Reduced => level / 3,
            Load::Minimal | Load::Off => 0,
        })
    }

    /// The same for the Touch Bar.
    fn touch_bar_brightness(&self) -> Effect {
        let level = self.settings.touch_bar_brightness;
        Effect::TouchBar(ToTouchBar::Brightness(match self.load {
            Load::Normal => level,
            Load::Reduced => level / 2,
            Load::Minimal | Load::Off => level.min(LEAST_BRIGHTNESS),
        }))
    }

    fn fingers_did(&mut self, now: u64, response: trackpad::Response, out: &mut impl FnMut(Effect)) {
        let pulse = |effect: haptics::Effect| match self.load {
            Load::Normal => self.settings.haptics.pulse(effect, false),
            Load::Reduced => self.settings.haptics.pulse(effect, true),
            Load::Minimal | Load::Off => None,
        };
        if let Some(pulse) = response.haptic.and_then(pulse) {
            out(Effect::Tap(pulse));
        }
        let before = core::mem::replace(&mut self.gesture, response);
        // The keys go first: they are what the wheel is to be turned with.
        if (before.keys, before.media) != (response.keys, response.media) {
            self.keys_changed(now, out);
        }
        if let Some(report) = response.pointer {
            self.buttons = report.buttons;
            if let Some(host) = self.host {
                out(Effect::Tell(host, Report::Pointer(report)));
            }
        }
        if response.tuned {
            out(Effect::Save(self.settings));
        }
    }

    fn keys_changed(&mut self, time: u64, out: &mut impl FnMut(Effect)) {
        let mut held = self.keyboard;
        if let Some(Press::Key(key)) = self.touch_bar {
            held.insert(key);
        }
        self.waiting_for_release &= !held.is_empty() || self.touch_bar.is_some();
        // The layers see every change, so that they know what is still held once this wait is over.
        let resolved = self.layers.update(&held, self.settings.keyboard, time);
        let mut now = if self.waiting_for_release { Output::default() } else { resolved };
        if !self.waiting_for_release {
            for key in self.gesture.keys.iter() {
                now.keys.insert(key);
            }
            now.media = now.media.or(self.gesture.media);
            match self.touch_bar {
                Some(Press::Media(media)) => now.media = Some(media),
                Some(Press::Shortcut { modifiers, key }) => {
                    now.keys.insert(key);
                    for key in modifier_keys(modifiers) {
                        now.keys.insert(key);
                    }
                }
                Some(Press::Key(_)) | None => {}
            }
        }
        let before = core::mem::replace(&mut self.told, now);
        if let Some(host) = self.host {
            if before.keys != now.keys {
                out(Effect::Tell(host, Report::Keyboard(KeyboardReport::new(&now.keys))));
            }
            if before.media != now.media {
                out(Effect::Tell(host, Report::Media(now.media)));
            }
        }
        if before.command != now.command {
            self.repeat_at = match now.command {
                Some(Command::LightUp | Command::LightDown) => Some(time.saturating_add(REPEAT_AFTER)),
                _ => None,
            };
            if let Some(command) = now.command {
                self.command(command, out);
            }
        }
    }

    fn command(&mut self, command: Command, out: &mut impl FnMut(Effect)) {
        let before = self.settings;
        match command {
            Command::LightUp => {
                let up = LIGHT_STEPS.into_iter().find(|step| *step > before.key_light);
                self.settings.key_light = up.unwrap_or(u8::MAX);
            }
            Command::LightDown => {
                let down = LIGHT_STEPS.into_iter().rev().find(|step| *step < before.key_light);
                self.settings.key_light = down.unwrap_or(0);
            }
            Command::Light(level) => self.settings.key_light = level,
            Command::Use(host) => {
                self.settings.preferred_host = Some(host);
                self.choose_host(out);
            }
            Command::UseBest => {
                self.settings.preferred_host = None;
                self.choose_host(out);
            }
        }
        if self.settings.key_light != before.key_light {
            out(self.key_light());
        }
        if self.settings != before {
            out(Effect::Save(self.settings));
        }
    }

    /// The computer asked for if it can be reached, or else the best one that can.
    fn choose_host(&mut self, out: &mut impl FnMut(Effect)) {
        let choice = self
            .settings
            .preferred_host
            .into_iter()
            .chain(Host::ALL)
            .find(|host| self.connected.contains(*host));
        if choice == self.host {
            return;
        }
        if let Some(old) = self.host
            && self.connected.contains(old)
        {
            out(Effect::Tell(old, Report::Keyboard(KeyboardReport::default())));
            out(Effect::Tell(old, Report::Media(None)));
            if self.buttons != 0 {
                out(Effect::Tell(old, Report::Pointer(PointerReport::default())));
            }
        }
        self.host = choice;
        self.layers.forget_tap();
        self.waiting_for_release = !self.keyboard.is_empty() || self.touch_bar.is_some();
        // Keep the command that is held, or it would run again.
        self.told = Output { command: self.told.command, ..Output::default() };
    }

    /// Brings the lights and the Touch Bar up to date.
    fn show(&mut self, out: &mut impl FnMut(Effect)) {
        let caps_lock = self.host.is_some_and(|host| self.caps_lock.contains(host));
        if caps_lock != self.caps_light {
            self.caps_light = caps_lock;
            out(Effect::CapsLight(caps_lock));
        }
        let Some(model) = self.model else { return };
        let state = DeckState {
            model,
            layer: self.layers.active(),
            media_row: self.keyboard.fn_held != self.settings.keyboard.media_first,
            caps_lock,
            modifiers: KeyboardReport::new(&self.told.keys).modifiers,
            key_light: self.settings.key_light,
            battery: self.battery,
            host: self.host,
            connected: self.connected,
        };
        if self.shown != Some(state) {
            self.shown = Some(state);
            out(Effect::TouchBar(ToTouchBar::State(state)));
        }
    }
}

/// The keys of a modifier byte.
fn modifier_keys(modifiers: u8) -> impl Iterator<Item = Key> {
    (0xE0..=0xE7_u8).enumerate().filter(move |(bit, _)| modifiers >> bit & 1 != 0).map(|(_, code)| Key(code))
}
