//! What the Touch Bar shows, and what a touch on it does.
//!
//! [`Bar`] holds the whole of it, with no display and no touch panel in it. The program tells it what the deck is
//! doing and hands it the touches. Every few milliseconds it passes on what [`Bar::next_action`] gives, and lets
//! [`Bar::draw`] bring a [`Canvas`] up to date. The screens themselves are in [`screens`], which is the file to
//! edit to change them.
//!
//! Positions are pixels as a person sees the bar: `x` from its left end, `y` down from its top edge.

mod art;
mod draw;
mod motion;
mod reel;
pub mod screens;
pub mod state;

use core::ops::Range;

use heapless::Deque;

pub use art::Icon;
pub use draw::{Colour, Column};
pub use reel::Reel;

pub use crate::touch::{Contact, Phase};

use crate::{
    keyboard::keymap::{Command, Secret},
    link::{DeckState, Press},
    panel::Frame,
};
use motion::{Motion, Scene, Touched};
use screens::{Item, Note, Role, Screen, View, level_at};
use state::State;

/// Pixels across the bar's short side.
pub const HEIGHT: u16 = 60;
/// Without a touch or a key for this long, the bar dims.
pub const DIM_AFTER_MS: u64 = 60_000;
/// And after this long, it turns off.
pub const OFF_AFTER_MS: u64 = 180_000;
/// A secret screen keeps the bar on for this long after the last touch or key.
pub const SECRET_ON_MS: u64 = 600_000;
/// How long the bar tells that a charger was plugged in.
pub const CHARGER_NOTE_MS: u64 = 4_000;
/// At this charge and below, the bar asks for a charger.
pub const LOW_PERCENT: u8 = 10;
/// How far a finger slides for one step of volume or brightness.
const STEP: u16 = 24;

/// How long a press lasts at least, and the pause after it: the computer could miss anything shorter.
const PRESS_MS: u64 = 20;
/// How many actions can wait, and with how many waiting a slider makes no more steps.
const WAITING: usize = 16;
const BUSY: usize = 8;

/// Where the picture goes.
pub trait Canvas {
    /// Sets one column of pixels. The bar only gives those inside its length.
    fn column(&mut self, x: u16, column: &Column);
}

impl Canvas for Frame {
    fn column(&mut self, x: u16, column: &Column) {
        Self::column(self, x, column);
    }
}

/// What the rest of the deck has to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Action {
    /// This is held on the bar now.
    Held(Option<Press>),
    /// The user asks this of the deck.
    Command(Command),
    /// Set the bar's brightness, 0 to 255.
    Brightness(u8),
}

/// How bright the bar should be now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Light {
    /// This bright, 1 to 255.
    On(u8),
    /// Off, to save the battery and the display.
    Off,
}

/// The finger that has the bar's attention.
#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u8,
    /// What it came down on.
    role: Role,
    place: (u16, u16),
    /// Where it is now.
    x: u16,
    /// Where a slider last made a step.
    anchor: u16,
}

/// The timer.
#[derive(Clone, Copy, Debug)]
struct Timer {
    minutes: u8,
    /// What is left while it stands.
    left_ms: u64,
    /// When it is over, while it runs.
    ends: Option<u64>,
}

impl Timer {
    fn new(minutes: u8) -> Self {
        Self { minutes, left_ms: u64::from(minutes).saturating_mul(60_000), ends: None }
    }

    fn left_ms(&self, now: u64) -> u64 {
        self.ends.map_or(self.left_ms, |ends| ends.saturating_sub(now))
    }
}

/// The Touch Bar.
#[derive(Clone, Debug)]
pub struct Bar {
    length: u16,
    state: State,
    screen: Screen,
    finger: Option<Finger>,
    timer: Timer,
    time_up: bool,
    low_dismissed: bool,
    charger_note_until: u64,
    /// The last touch or key.
    used: u64,
    motion: Motion,
    drawn: Option<Scene>,
    waiting: Deque<Action, WAITING>,
    /// When the last change of what is held went out.
    sent: Option<u64>,
}

impl Bar {
    /// A bar of this many pixels, showing the function keys.
    #[must_use]
    pub fn new(length: u16) -> Self {
        Self {
            length,
            state: State::START,
            screen: Screen::HOME,
            finger: None,
            timer: Timer::new(screens::TIMER_MINUTES),
            time_up: false,
            low_dismissed: false,
            charger_note_until: 0,
            used: 0,
            motion: Motion::default(),
            drawn: None,
            waiting: Deque::new(),
            sent: None,
        }
    }

    /// Takes the state the core sent. `now` is in milliseconds, here and everywhere else.
    pub fn deck(&mut self, deck: DeckState, now: u64) {
        let before = self.state.deck;
        self.state.deck = deck;
        let plugged_in = state::plugged_in(deck.battery);
        if plugged_in && before.battery.is_some() && !state::plugged_in(before.battery) {
            self.charger_note_until = now.saturating_add(CHARGER_NOTE_MS);
            self.used = now;
        }
        let low = state::is_low(deck.battery);
        self.low_dismissed &= low;
        if (low && !state::is_low(before.battery))
            || deck.layer != before.layer
            || deck.modifiers != before.modifiers
            || deck.pairing != before.pairing
            || deck.secret != before.secret
        {
            self.used = now;
        }
        if deck.secret != before.secret {
            self.let_go();
        }
    }

    /// The secret screen that has the whole bar now, unless there is something more important to show.
    #[must_use]
    pub fn secret(&self, now: u64) -> Option<Secret> {
        let is_busy = self.state.updating.is_some() || self.state.deck.pairing.is_some();
        self.state.deck.secret.filter(|_| !is_busy && matches!(self.note(now), None | Some(Note::NoFilm)))
    }

    /// Takes the brightness the user set, 0 to 255.
    pub const fn brightness(&mut self, level: u8) {
        self.state.brightness = level;
    }

    /// Shows how far a firmware update is, in percent, or that there is none.
    pub const fn updating(&mut self, percent: Option<u8>, now: u64) {
        self.state.updating = percent;
        self.used = now;
    }

    /// Notes that the keyboard or the trackpad is in use, which keeps the bar on.
    pub const fn keep_awake(&mut self, now: u64) {
        self.used = now;
    }

    /// Goes to a screen.
    pub const fn show(&mut self, screen: Screen) {
        self.screen = screen;
    }

    /// How bright the bar should be.
    #[must_use]
    pub fn light(&self, now: u64) -> Light {
        let level = self.state.brightness.max(screens::MIN_BRIGHTNESS);
        let busy = self.state.updating.is_some() || self.state.deck.pairing.is_some() || self.time_up;
        match now.saturating_sub(self.used) {
            _ if busy => Light::On(level),
            0..SECRET_ON_MS if self.secret(now).is_some() => Light::On(level),
            0..DIM_AFTER_MS => Light::On(level),
            DIM_AFTER_MS..OFF_AFTER_MS => Light::On((level / 4).max(1)),
            // A running timer is there to be looked at.
            _ if self.timer.ends.is_some() && self.screen == Screen::Timer => Light::On((level / 4).max(1)),
            _ => Light::Off,
        }
    }

    /// Takes one finger's change. The newest finger counts: a hand resting on the bar does not block it.
    pub fn touch(&mut self, contact: Contact, now: u64) {
        match contact.phase {
            Phase::Down => {
                // Nobody aims at a dark bar: the first touch only turns it on.
                let was_off = self.light(now) == Light::Off;
                self.used = now;
                self.let_go();
                if !was_off {
                    self.down(contact, now);
                }
            }
            Phase::Move => {
                self.used = now;
                self.slide(contact);
            }
            Phase::Up => {
                if let Some(finger) = self.finger.filter(|finger| finger.id == contact.id) {
                    let (start, end) = finger.place;
                    self.let_go();
                    if (start..end).contains(&contact.x) {
                        self.tap(finger.role, now);
                    }
                }
            }
            Phase::Cancel => {
                if self.finger.is_some_and(|finger| finger.id == contact.id) {
                    self.let_go();
                }
            }
        }
    }

    /// Draws what changed since the last call, and returns the part of the bar it is in. `None` if nothing did.
    pub fn draw(&mut self, canvas: &mut impl Canvas, now: u64) -> Option<Range<u16>> {
        self.tick(now);
        let view = self.view(now);
        let touched =
            self.finger.map(|finger| Touched { role: finger.role, place: finger.place, x: finger.x });
        let scene = self.motion.scene(view, touched, now);
        let changed = match &self.drawn {
            Some(drawn) => scene.difference(drawn, self.length)?,
            None => 0..self.length,
        };
        draw::paint(canvas, &scene, changed.clone(), self.length);
        self.drawn = Some(scene);
        Some(changed)
    }

    /// The same as [`Bar::draw`], with a film for the secret screen.
    pub fn draw_with(
        &mut self,
        reel: &mut Reel<'_>,
        canvas: &mut impl Canvas,
        now: u64,
    ) -> Option<Range<u16>> {
        self.tick(now);
        match self.secret(now) {
            Some(Secret::BadApple) if reel.has_film() => {
                // The bar has to draw all of itself again after this.
                self.drawn = None;
                reel.draw(canvas, self.length, self.finger.map(|finger| finger.x), now)
            }
            _ => {
                reel.stop();
                self.draw(canvas, now)
            }
        }
    }

    /// Draws everything with the next [`Bar::draw`]: the display lost its picture.
    pub fn redraw(&mut self) {
        self.drawn = None;
    }

    fn tick(&mut self, now: u64) {
        if self.timer.ends.is_some_and(|ends| ends <= now) {
            self.timer = Timer::new(self.timer.minutes);
            self.time_up = true;
            self.used = now;
        }
    }

    fn note(&self, now: u64) -> Option<Note> {
        if self.time_up {
            Some(Note::TimeUp)
        } else if state::is_low(self.state.deck.battery) && !self.low_dismissed {
            Some(Note::LowBattery)
        } else if self.state.deck.secret.is_some() {
            Some(Note::NoFilm)
        } else if now < self.charger_note_until && state::plugged_in(self.state.deck.battery) {
            Some(Note::PluggedIn)
        } else {
            None
        }
    }

    fn view(&self, now: u64) -> View {
        screens::view(&screens::Shown {
            length: self.length,
            state: &self.state,
            screen: self.screen,
            note: self.note(now),
            timer_minutes: self.timer.minutes,
            timer_left_ms: self.timer.left_ms(now),
            timer_runs: self.timer.ends.is_some(),
        })
    }

    fn down(&mut self, contact: Contact, now: u64) {
        self.tick(now);
        let (x, anchor) = (contact.x, contact.x);
        if self.secret(now).is_some() {
            self.finger = Some(Finger { id: contact.id, role: Role::Nothing, place: (0, 0), x, anchor });
            return;
        }
        let view = self.view(now);
        let Some(item) = nearest(&view, contact.x) else { return };
        self.finger = Some(Finger { id: contact.id, role: item.role, place: item.place(), x, anchor });
        if let Role::Hold(press) = item.role {
            self.send(Action::Held(Some(press)));
        }
        self.slide(contact);
    }

    fn slide(&mut self, contact: Contact) {
        let Some(mut finger) = self.finger.filter(|finger| finger.id == contact.id) else { return };
        finger.x = contact.x;
        self.finger = Some(finger);
        match finger.role {
            Role::KeyLight => {
                let level = level_at(finger.place, contact.x);
                if level != self.state.deck.key_light {
                    self.state.deck.key_light = level;
                    self.send(Action::Command(Command::Light(level)));
                }
            }
            Role::Brightness => {
                let level = level_at(finger.place, contact.x).max(screens::MIN_BRIGHTNESS);
                if level != self.state.brightness {
                    self.state.brightness = level;
                    self.send(Action::Brightness(level));
                }
            }
            Role::Steps { down, up } => {
                while finger.anchor.abs_diff(contact.x) >= STEP && self.waiting.len() < BUSY {
                    let forward = contact.x > finger.anchor;
                    finger.anchor = if forward {
                        finger.anchor.saturating_add(STEP)
                    } else {
                        finger.anchor.saturating_sub(STEP)
                    };
                    self.press_once(Press::Media(if forward { up } else { down }));
                }
                self.finger = Some(finger);
            }
            Role::Nothing
            | Role::Hold(_)
            | Role::Once(_)
            | Role::Go(_)
            | Role::Use(_)
            | Role::Dismiss
            | Role::TimerStartStop
            | Role::TimerLonger
            | Role::TimerShorter
            | Role::TimerReset => {}
        }
    }

    /// Ends the finger's hold on the bar.
    fn let_go(&mut self) {
        if let Some(Finger { role: Role::Hold(_), .. }) = self.finger.take() {
            self.send(Action::Held(None));
        }
    }

    /// What happens when the finger leaves the place it came down on.
    fn tap(&mut self, role: Role, now: u64) {
        match role {
            Role::Nothing | Role::Hold(_) | Role::KeyLight | Role::Brightness | Role::Steps { .. } => {}
            Role::Once(press) => self.press_once(press),
            Role::Go(screen) => self.screen = screen,
            Role::Use(host) => self.send(Action::Command(Command::Use(host))),
            Role::Dismiss if self.time_up => self.time_up = false,
            Role::Dismiss => self.low_dismissed = true,
            Role::TimerStartStop => {
                let left_ms = self.timer.left_ms(now);
                self.timer.ends = match self.timer.ends {
                    Some(_) => None,
                    None => Some(now.saturating_add(left_ms)),
                };
                self.timer.left_ms = left_ms;
            }
            Role::TimerLonger => {
                let minutes = self.timer.minutes.saturating_add(screens::TIMER_STEP);
                self.timer = Timer::new(minutes.min(screens::TIMER_MAX));
            }
            Role::TimerShorter => {
                let minutes = self.timer.minutes.saturating_sub(screens::TIMER_STEP);
                self.timer = Timer::new(minutes.max(screens::TIMER_STEP));
            }
            Role::TimerReset => self.timer = Timer::new(self.timer.minutes),
        }
    }

    fn press_once(&mut self, press: Press) {
        self.send(Action::Held(Some(press)));
        self.send(Action::Held(None));
    }

    /// Lines up an action. A newer level replaces one that still waits.
    fn send(&mut self, action: Action) {
        let is_level =
            |action: &Action| matches!(action, Action::Command(Command::Light(_)) | Action::Brightness(_));
        if let Some(last) = self.waiting.back_mut()
            && is_level(last)
            && is_level(&action)
            && core::mem::discriminant(last) == core::mem::discriminant(&action)
        {
            *last = action;
        } else if let Err(action) = self.waiting.push_back(action) {
            // More taps than the computer can be told of. Start again, with nothing held.
            self.waiting.clear();
            self.waiting.extend([Action::Held(None), action]);
        }
    }

    /// What to do next, if there is anything and it is time for it. Ask again until there is not.
    pub fn next_action(&mut self, now: u64) -> Option<Action> {
        if let Action::Held(_) = self.waiting.front()? {
            if self.sent.is_some_and(|sent| now.saturating_sub(sent) < PRESS_MS) {
                return None;
            }
            self.sent = Some(now);
        }
        self.waiting.pop_front()
    }
}

/// The item under a finger. In the gap between two, the nearer one.
fn nearest(view: &View, x: u16) -> Option<&Item> {
    view.iter().min_by_key(|item| {
        let (start, end) = item.place();
        start.saturating_sub(x).max(x.saturating_add(1).saturating_sub(end))
    })
}
