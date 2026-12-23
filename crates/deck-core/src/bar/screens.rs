//! The screens. This is the file to edit to change what the bar shows.
//!
//! The left end is Escape, on the model that needs it. The right end is the way to the other screens and the
//! battery. Between them are 1656 pixels, the same on both models, which is where the screens differ.

use core::fmt::{Arguments, Write};

use heapless::{String, Vec};

use super::{
    Colour, Icon,
    draw::TO_KNOB,
    state::{self, State},
};
use crate::{
    deck::{Battery, Charge, Host, PASSKEY_DIGITS, Pairing},
    keyboard::{Key, hid::MediaKey, keymap::Layer},
    link::Press,
    selftest::Model,
};

/// The lowest brightness the slider gives: dark, but not lost.
pub const MIN_BRIGHTNESS: u8 = 12;
/// What the timer starts with, in minutes.
pub const TIMER_MINUTES: u8 = 25;
/// How much its buttons change it by.
pub const TIMER_STEP: u8 = 5;
/// The longest it goes.
pub const TIMER_MAX: u8 = 95;

/// The menu, in its order. A screen that is not in it can't be reached.
const MENU: &[(Screen, &str, Icon)] = &[
    (Screen::Media, "Media", Icon::Note),
    (Screen::Shortcuts, "Shortcuts", Icon::Menu),
    (Screen::Timer, "Timer", Icon::Clock),
    (Screen::Deck, "Deck", Icon::Deck),
    (Screen::Battery, "Battery", Icon::Battery),
];

const CTRL: u8 = 0x01;
const SHIFT: u8 = 0x02;
const ALT: u8 = 0x04;
const WIN: u8 = 0x08;

/// The shortcuts, for Windows: name, icon, modifiers and HID key code.
const SHORTCUTS: &[(&str, Icon, u8, u8)] = &[
    ("Snip", Icon::Snip, WIN | SHIFT, 0x16),    // S
    ("Clipboard", Icon::Clipboard, WIN, 0x19),  // V
    ("Emoji", Icon::Emoji, WIN, 0x37),          // Full stop
    ("Desktop", Icon::Desktop, WIN, 0x07),      // D
    ("Windows", Icon::Windows, WIN, 0x2B),      // Tab
    ("Mic", Icon::Microphone, WIN | ALT, 0x0E), // K
    ("Tasks", Icon::Tasks, CTRL | SHIFT, 0x29), // Escape
    ("Lock", Icon::Lock, WIN, 0x0F),            // L
];

/// The function row as media keys: what is drawn, and what is sent if that is not the F-key. The core turns F-keys
/// into media keys itself, but has none for F3 and F4.
const MEDIA_ROW: [(Icon, Option<Press>); 12] = [
    (Icon::ScreenDarker, None),
    (Icon::ScreenBrighter, None),
    (Icon::Windows, Some(Press::Shortcut { modifiers: WIN, key: Key(0x2B) })), // Tab
    (Icon::Search, Some(Press::Shortcut { modifiers: WIN, key: Key(0x16) })),  // S
    (Icon::KeysDarker, None),
    (Icon::KeysBrighter, None),
    (Icon::Previous, None),
    (Icon::PlayPause, None),
    (Icon::Next, None),
    (Icon::Mute, None),
    (Icon::Quieter, None),
    (Icon::Louder, None),
];

/// The computers, with the width of their keys and the gap after them.
const HOSTS: [(Host, &str, u16, u16); 3] = [
    (Host::Usb, "Cable", 237, GAP),
    (Host::Dongle, "Dongle", 237, GAP),
    (Host::Bluetooth, "Bluetooth", 238, GROUP_GAP),
];

/// The highest level of a slider.
const LEVELS: u16 = 255;
/// Width of the part that changes with the screen.
const MIDDLE: u16 = 1_656;
/// Between two keys, and between two groups of them.
pub(super) const GAP: u16 = 8;
const GROUP_GAP: u16 = 24;
const KEY: u16 = 128;
const ESCAPE: u16 = 132;
const MENU_KEY: u16 = 120;

pub(super) const INK: Colour = [255; 3];
/// For what can't be used now.
const PALE_INK: Colour = [140, 140, 148];
const DARK_INK: Colour = [17, 17, 19];
// Colour only where it says something: how full, that it charges, and that something needs the user.
const LEVEL: Colour = [92, 92, 98];
const GREEN: Colour = [36, 138, 61];
pub(super) const AMBER: Colour = [255, 176, 32];

/// What fills the middle of the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Screen {
    /// The function keys.
    Keys,
    /// The list of screens.
    Menu,
    /// Playback, volume and the computer's screen brightness.
    Media,
    /// Key combinations.
    Shortcuts,
    /// A timer.
    Timer,
    /// Which computer the keys go to, and the deck's lights.
    Deck,
    /// Charge, time, power and charger.
    Battery,
}

impl Screen {
    /// The screen the bar starts with and the "F-keys" button goes back to.
    pub const HOME: Self = Self::Keys;
}

/// What a touch on an item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// Nothing: it only shows something.
    Nothing,
    /// A key, down for as long as the finger is.
    Hold(Press),
    /// A slider for the keyboard light.
    KeyLight,
    /// A slider for the bar's brightness.
    Brightness,
    /// A slider whose level only the computer knows: it sends steps.
    Steps {
        down: MediaKey,
        up: MediaKey,
    },
    // The rest happens when the finger leaves the item it came down on.
    Once(Press),
    Go(Screen),
    Use(Host),
    Dismiss,
    TimerStartStop,
    TimerLonger,
    TimerShorter,
    TimerReset,
}

const fn media(key: MediaKey) -> Role {
    Role::Hold(Press::Media(key))
}

/// Where an item's text and icon sit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Middle,
    Left,
    /// A slider: one icon at each end.
    Slider {
        last: Icon,
        /// Without a level it has marks, and its knob rests in the middle.
        has_level: bool,
        /// Where the middle of its knob is, from its start.
        knob: u16,
        /// How far a finger's lens has taken the knob's place, 0 to 255.
        grip: u8,
    },
    /// A dot for each of the six digits, this many of them typed.
    Dots {
        filled: u8,
    },
}

/// What sets an item apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    None,
    /// Its glass is white.
    White,
    /// Its icon asks for the user.
    Alarming,
    /// It is the one in use.
    Selected,
}

/// Whose glass an item is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Share {
    /// Its own.
    Own,
    /// That of the item before it, without and with a line between them.
    Joined,
    Divided,
}

pub(super) type Text = String<56>;

/// One key, slider or note on the bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Item {
    pub(super) x: u16,
    pub(super) width: u16,
    pub(super) role: Role,
    pub(super) icon: Option<Icon>,
    pub(super) text: Text,
    pub(super) place: Place,
    pub(super) ink: Colour,
    /// How far its glass is filled from the left, and in which colour.
    pub(super) fill: (u16, Colour),
    pub(super) mark: Mark,
    pub(super) glass: Share,
    /// It is not part of the screen, and stays when that changes.
    pub(super) stays: bool,
}

impl Item {
    fn new(role: Role, icon: Option<Icon>, text: &str) -> Self {
        Self {
            x: 0,
            width: 0,
            role,
            icon,
            text: written(format_args!("{text}")),
            place: Place::Middle,
            ink: INK,
            fill: (0, LEVEL),
            mark: Mark::None,
            glass: Share::Own,
            stays: false,
        }
    }

    fn note(icon: Icon, text: Arguments<'_>) -> Self {
        Self { text: written(text), ..Self::new(Role::Nothing, Some(icon), "") }
    }

    fn slider(role: Role, first: Icon, last: Icon, level: Option<u8>) -> Self {
        let item = Self::new(role, Some(first), "");
        // The knob's place is worked out when the item gets its own.
        let knob = level.map_or(LEVELS / 2, u16::from);
        Self { place: Place::Slider { last, has_level: level.is_some(), knob, grip: 0 }, ..item }
    }

    /// Fills this many percent from the left. The width is worked out when the item gets its place.
    fn filled(mut self, percent: u8, colour: Colour) -> Self {
        self.fill = (u16::from(percent.min(100)), colour);
        self
    }

    const fn left(mut self) -> Self {
        self.place = Place::Left;
        self
    }

    const fn white(mut self) -> Self {
        self.mark = Mark::White;
        self.ink = DARK_INK;
        self
    }

    const fn alarming(mut self, is_alarming: bool) -> Self {
        if is_alarming {
            self.mark = Mark::Alarming;
        }
        self
    }

    pub(super) const fn is_slider(&self) -> bool {
        matches!(self.place, Place::Slider { .. })
    }

    /// Where it starts, and where the next pixel after it is.
    pub(super) const fn place(&self) -> (u16, u16) {
        (self.x, self.x.saturating_add(self.width))
    }

    /// The same with the line before it.
    pub(super) const fn reach(&self) -> (u16, u16) {
        let (start, end) = self.place();
        (if matches!(self.glass, Share::Own) { start } else { start.saturating_sub(GAP) }, end)
    }
}

/// Everything on the bar, from left to right.
pub(super) type View = Vec<Item, 20>;

/// What the bar tells by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Note {
    TimeUp,
    LowBattery,
    PluggedIn,
    /// A secret screen was asked for, and its film is not in the flash.
    NoFilm,
}

/// What decides how the bar looks.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shown<'a> {
    pub(super) length: u16,
    pub(super) state: &'a State,
    pub(super) screen: Screen,
    /// What the bar itself has to say. The deck's own questions go before it.
    pub(super) note: Option<Note>,
    pub(super) timer_minutes: u8,
    pub(super) timer_left_ms: u64,
    pub(super) timer_runs: bool,
}

/// Puts items next to each other.
struct Row {
    view: View,
    x: u16,
}

impl Row {
    /// Adds an item of this width, and leaves this much room behind it.
    fn add(&mut self, width: u16, gap: u16, mut item: Item) {
        item.x = self.x;
        item.width = width;
        let (percent, colour) = item.fill;
        let fill = u32::from(width).saturating_mul(u32::from(percent)) / 100;
        item.fill = (u16::try_from(fill).unwrap_or(width), colour);
        if let Place::Slider { knob, .. } = &mut item.place {
            *knob = knob_at(width, *knob);
        }
        self.x = self.x.saturating_add(width).saturating_add(gap);
        let added = self.view.push(item);
        debug_assert!(added.is_ok(), "the longest screen fits a view");
    }

    /// Adds an item on the same piece of glass as the one before it.
    fn join(&mut self, width: u16, gap: u16, mut item: Item) {
        let is_selected = |item: &Item| item.mark == Mark::Selected;
        let has_line = !is_selected(&item) && !self.view.last().is_some_and(is_selected);
        item.glass = if has_line { Share::Divided } else { Share::Joined };
        self.add(width, gap, item);
    }
}

/// Where the middle of a slider's knob is, from the slider's start.
fn knob_at(width: u16, level: u16) -> u16 {
    let way = u32::from(width.saturating_sub(TO_KNOB.saturating_mul(2)));
    let along = way.saturating_mul(u32::from(level)).saturating_add(127) / 255;
    TO_KNOB.saturating_add(u16::try_from(along).unwrap_or(0))
}

/// A slider's level, 0 to 255, for a finger at `x`.
pub(super) fn level_at((start, end): (u16, u16), x: u16) -> u8 {
    let way = u32::from(end.saturating_sub(start).saturating_sub(TO_KNOB.saturating_mul(2))).max(1);
    let along = u32::from(x.saturating_sub(start).saturating_sub(TO_KNOB));
    let level = along.saturating_mul(255).saturating_add(way / 2).checked_div(way).unwrap_or(0);
    u8::try_from(level).unwrap_or(u8::MAX)
}

/// Works out what is on the bar.
pub(super) fn view(shown: &Shown<'_>) -> View {
    let deck = &shown.state.deck;
    let mut row = Row { view: View::new(), x: 0 };
    if deck.model == Model::A1990 {
        row.add(
            ESCAPE,
            GROUP_GAP,
            Item { stays: true, ..Item::new(Role::Hold(Press::Key(Key(0x29))), None, "esc") },
        );
    }
    let end = row.x.saturating_add(MIDDLE).saturating_add(GROUP_GAP);

    // Fn brings up the function row from every screen, and the notes can wait until it is let go.
    let with_fn = deck.layer == Layer::Fn;
    let screen = if with_fn { Screen::Keys } else { shown.screen };
    if !question(&mut row, shown.state) && (with_fn || !note(&mut row, shown)) {
        match screen {
            Screen::Keys => function_row(&mut row, deck.media_row),
            Screen::Menu => {
                for &(screen, name, icon) in MENU {
                    row.add(324, GAP, Item::new(Role::Go(screen), Some(icon), name));
                }
            }
            Screen::Media => media_screen(&mut row),
            Screen::Shortcuts => {
                for &(name, icon, modifiers, key) in SHORTCUTS {
                    let press = Press::Shortcut { modifiers, key: Key(key) };
                    row.add(200, GAP, Item::new(Role::Once(press), Some(icon), name));
                }
            }
            Screen::Timer => timer_screen(&mut row, shown),
            Screen::Deck => deck_screen(&mut row, shown.state),
            Screen::Battery => battery_screen(&mut row, deck.battery),
        }
    }

    row.x = end;
    let menu = if screen == Screen::HOME {
        Item::new(Role::Go(Screen::Menu), Some(Icon::Menu), "")
    } else {
        Item::new(Role::Go(Screen::HOME), None, "Keys")
    };
    row.add(MENU_KEY, GAP, Item { stays: true, ..menu });
    let rest = shown.length.saturating_sub(row.x);
    row.add(rest, 0, Item { stays: true, ..status(shown.state) });
    row.view
}

fn function_row(row: &mut Row, as_media: bool) {
    for (number, (icon, press)) in (0_u8..).zip(MEDIA_ROW) {
        let key = Press::Key(Key(Key::F1.0.saturating_add(number)));
        let item = if as_media {
            Item::new(Role::Hold(press.unwrap_or(key)), Some(icon), "")
        } else {
            let text = written(format_args!("F{}", number.saturating_add(1)));
            Item::new(Role::Hold(key), None, &text)
        };
        // Groups of four, as on a full keyboard, to find a key without looking.
        match number % 4 {
            0 => row.add(KEY, GAP, item),
            3 => row.join(KEY, GROUP_GAP, item),
            _ => row.join(KEY, GAP, item),
        }
    }
}

fn media_screen(row: &mut Row) {
    row.add(150, GAP, Item::new(media(MediaKey::PreviousTrack), Some(Icon::Previous), ""));
    row.join(200, GAP, Item::new(media(MediaKey::PlayPause), Some(Icon::PlayPause), ""));
    row.join(150, GROUP_GAP, Item::new(media(MediaKey::NextTrack), Some(Icon::Next), ""));
    row.add(140, GAP, Item::new(media(MediaKey::Mute), Some(Icon::Mute), ""));
    let volume = Role::Steps { down: MediaKey::VolumeDown, up: MediaKey::VolumeUp };
    row.add(460, GROUP_GAP, Item::slider(volume, Icon::Quieter, Icon::Louder, None));
    let screen = Role::Steps { down: MediaKey::BrightnessDown, up: MediaKey::BrightnessUp };
    row.add(484, GAP, Item::slider(screen, Icon::ScreenDarker, Icon::ScreenBrighter, None));
}

fn timer_screen(row: &mut Row, shown: &Shown<'_>) {
    let start = if shown.timer_runs {
        Item::new(Role::TimerStartStop, Some(Icon::Pause), "")
    } else {
        Item::new(Role::TimerStartStop, Some(Icon::Start), "")
    };
    row.add(160, GAP, start);
    let seconds = shown.timer_left_ms.div_ceil(1_000);
    let whole = u64::from(shown.timer_minutes).saturating_mul(60).max(1);
    let percent = seconds.saturating_mul(100).checked_div(whole).unwrap_or(0);
    let time = Item {
        text: written(format_args!("{}:{:02}", seconds / 60, seconds % 60)),
        ..Item::new(Role::Nothing, None, "")
    };
    row.add(1_096, GAP, time.filled(u8::try_from(percent).unwrap_or(100), LEVEL));
    row.add(122, GAP, Item::new(Role::TimerShorter, None, "-5"));
    row.join(122, GAP, Item::new(Role::TimerLonger, None, "+5"));
    row.add(124, GAP, Item::new(Role::TimerReset, Some(Icon::Reset), ""));
}

fn deck_screen(row: &mut Row, state: &State) {
    for (number, (host, name, width, gap)) in HOSTS.into_iter().enumerate() {
        let item = Item::new(Role::Use(host), Some(host_icon(host)), name);
        let item = if state.deck.host == Some(host) {
            Item { mark: Mark::Selected, ..item }
        } else if state.deck.connected.contains(host) {
            item
        } else {
            Item { ink: PALE_INK, ..item }
        };
        if number == 0 {
            row.add(width, gap, item);
        } else {
            row.join(width, gap, item);
        }
    }
    let light = Some(state.deck.key_light);
    row.add(440, GROUP_GAP, Item::slider(Role::KeyLight, Icon::KeysDarker, Icon::KeysBrighter, light));
    let light = Some(state.brightness);
    row.add(440, GAP, Item::slider(Role::Brightness, Icon::ScreenDarker, Icon::ScreenBrighter, light));
}

fn battery_screen(row: &mut Row, battery: Option<Battery>) {
    let Some(battery) = battery else {
        row.add(MIDDLE, GAP, Item::note(Icon::Battery, format_args!("No battery")));
        return;
    };
    let on_battery = battery.charge == Charge::Discharging;
    let state = match battery.charge {
        Charge::Discharging => "",
        Charge::Charging => ", charging",
        Charge::NearlyFull => ", nearly full",
        Charge::Full => ", full",
        Charge::Paused => ", charging paused",
        Charge::Fault => ", can't charge",
    };
    let icon = if on_battery { Icon::Battery } else { Icon::Charging };
    let charge = Item::note(icon, format_args!("{}{state}", Percent(battery.percent)));
    let charge = charge.left().filled(battery.percent.unwrap_or(0), battery_colour(&battery));
    row.add(760, GROUP_GAP, charge.alarming(needs_user(&battery)));

    let plain = |text: Arguments<'_>| Item { text: written(text), ..Item::new(Role::Nothing, None, "") };
    let time = match (battery.charge, battery.minutes) {
        (Charge::Discharging, Some(minutes)) => plain(format_args!("About {} left", Duration(minutes))),
        (Charge::Charging | Charge::NearlyFull, Some(minutes)) => {
            plain(format_args!("Full in {}", Duration(minutes)))
        }
        (Charge::Discharging | Charge::Charging | Charge::NearlyFull, None) => {
            plain(format_args!("Time not known"))
        }
        (Charge::Full | Charge::Paused | Charge::Fault, _) => plain(format_args!("Not charging")),
    };
    row.add(350, GAP, time);
    let direction = match battery.current_ma {
        1.. => " in",
        0 => "",
        ..0 => " out",
    };
    row.join(230, GAP, plain(format_args!("{} W{direction}", state::watts(&battery))));
    let supply = if on_battery {
        plain(format_args!("{} V battery", Volts(battery.voltage_mv)))
    } else {
        plain(format_args!("{} V charger", Volts(battery.input_mv)))
    };
    row.join(276, GAP, supply);
}

/// Fills the middle with what the deck needs the user for, if there is anything.
fn question(row: &mut Row, state: &State) -> bool {
    match state.deck.pairing {
        Some(Pairing::Passkey { typed }) => {
            passkey(row, typed);
            return true;
        }
        Some(Pairing::Open(host)) => {
            let text = match host {
                Host::Dongle => "Waiting for a new dongle. Plug it into the computer",
                Host::Usb | Host::Bluetooth => "Ready to pair. Add the deck in the computer's settings",
            };
            row.add(MIDDLE, GAP, Item::note(host_icon(host), format_args!("{text}")));
            return true;
        }
        None => {}
    }
    if let Some(percent) = state.updating {
        let text = format_args!("Updating, {percent}%. Keep the deck switched on");
        row.add(MIDDLE, GAP, Item::note(Icon::Download, text).left().filled(percent, LEVEL));
        return true;
    }
    false
}

/// Asks for the number the computer shows. The digits themselves stay in the core: the bar only knows how many
/// there are.
fn passkey(row: &mut Row, typed: u8) {
    let text = if typed < PASSKEY_DIGITS {
        "Type the number the computer shows"
    } else {
        "Press Enter to pair, or delete to correct"
    };
    row.add(960, GAP, Item::note(Icon::Bluetooth, format_args!("{text}")).left());
    let dots = Place::Dots { filled: typed.min(PASSKEY_DIGITS) };
    row.add(480, GAP, Item { place: dots, ..Item::new(Role::Nothing, None, "") });
    row.add(200, GAP, Item::new(Role::Hold(Press::Key(Key::ESCAPE)), None, "Cancel"));
}

/// Fills the middle with the bar's own note, if there is one.
fn note(row: &mut Row, shown: &Shown<'_>) -> bool {
    let battery = shown.state.deck.battery;
    let percent = battery.and_then(|battery| battery.percent);
    let item = match (shown.note, battery) {
        (Some(Note::TimeUp), _) => {
            Item::new(Role::Dismiss, Some(Icon::Clock), "Time is up. Tap to close").alarming(true)
        }
        (Some(Note::LowBattery), _) => {
            let text = format_args!("Battery at {}. Plug in any of the four ports", Percent(percent));
            Item { role: Role::Dismiss, ..Item::note(Icon::Battery, text).alarming(true) }
        }
        (Some(Note::NoFilm), _) => {
            Item::new(Role::Nothing, None, "No film loaded yet. The firmware's readme says how")
        }
        (Some(Note::PluggedIn), Some(battery)) => plugged_in(&battery),
        (Some(Note::PluggedIn), None) | (None, _) => return false,
    };
    row.add(MIDDLE, GAP, item);
    true
}

/// The note for a charger that was just plugged in.
fn plugged_in(battery: &Battery) -> Item {
    let percent = Percent(battery.percent);
    let note = |text: Arguments<'_>| Item::note(Icon::Charging, text);
    let item = match (battery.charge, battery.minutes) {
        (Charge::Charging | Charge::NearlyFull, Some(minutes)) => {
            note(format_args!("Charging, {percent}. Full in {}", Duration(minutes)))
        }
        (Charge::Charging | Charge::NearlyFull, None) => note(format_args!("Charging, {percent}")),
        (Charge::Fault, _) => note(format_args!("Charger found, but the battery can't be charged")),
        (Charge::Full, _) => note(format_args!("Plugged in, battery full")),
        (Charge::Paused | Charge::Discharging, _) => {
            note(format_args!("Plugged in, {percent}, not charging"))
        }
    };
    item.left().filled(battery.percent.unwrap_or(0), battery_colour(battery)).alarming(needs_user(battery))
}

/// The right end: the battery, or the layer or lock that changes what the keys do.
fn status(state: &State) -> Item {
    let battery = state.deck.battery;
    let icon = if state::plugged_in(battery) {
        Some(Icon::Charging)
    } else if state::is_low(battery) {
        Some(Icon::Battery)
    } else {
        state.deck.host.map(host_icon)
    };
    let role = Role::Go(Screen::Battery);
    let sign = match state.deck.layer {
        Layer::Numbers => "NUM",
        Layer::Navigation => "NAV",
        Layer::Base | Layer::Fn if state.deck.caps_lock => "CAPS",
        Layer::Base | Layer::Fn => {
            let percent = battery.and_then(|battery| battery.percent);
            let text = written(format_args!("{}", Percent(percent)));
            let colour = battery.as_ref().map_or(LEVEL, battery_colour);
            let item = Item::new(role, icon, &text).filled(percent.unwrap_or(0), colour);
            return item.alarming(battery.as_ref().is_some_and(needs_user));
        }
    };
    Item::new(role, icon, sign).white()
}

fn battery_colour(battery: &Battery) -> Colour {
    match battery.charge {
        Charge::Discharging if state::is_low(Some(*battery)) => AMBER,
        Charge::Discharging | Charge::Paused | Charge::Fault => LEVEL,
        Charge::Charging | Charge::NearlyFull | Charge::Full => GREEN,
    }
}

/// Whether the battery is something to look after.
fn needs_user(battery: &Battery) -> bool {
    battery.charge == Charge::Fault || state::is_low(Some(*battery))
}

const fn host_icon(host: Host) -> Icon {
    match host {
        Host::Usb => Icon::Cable,
        Host::Dongle => Icon::Radio,
        Host::Bluetooth => Icon::Bluetooth,
    }
}

/// Writes a text. What does not fit is left out.
fn written(text: Arguments<'_>) -> Text {
    let mut result = Text::new();
    let written = result.write_fmt(text);
    debug_assert!(written.is_ok(), "every text of the bar fits");
    result
}

/// A charge that may not be known.
struct Percent(Option<u8>);

impl core::fmt::Display for Percent {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.0 {
            Some(percent) => write!(f, "{percent}%"),
            None => f.write_str("--%"),
        }
    }
}

/// Minutes, for reading. Many hours are never exact, so those go without minutes.
struct Duration(u16);

impl core::fmt::Display for Duration {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match (self.0 / 60, self.0 % 60) {
            (0, minutes) => write!(f, "{minutes} min"),
            (hours @ 10.., _) | (hours, 0) => write!(f, "{hours} h"),
            (hours, minutes) => write!(f, "{hours} h {minutes} min"),
        }
    }
}

/// Millivolts as volts with one decimal, or none if that is a zero.
struct Volts(u16);

impl core::fmt::Display for Volts {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let tenths = self.0.saturating_add(50) / 100;
        match tenths % 10 {
            0 => write!(f, "{}", tenths / 10),
            rest => write!(f, "{}.{rest}", tenths / 10),
        }
    }
}
