//! From fingers on the trackpad to a mouse, shortcuts and clicks that can be felt.
//!
//! One finger moves the pointer, two scroll and pinch, three and more make gestures. [`Engine`] decides what the
//! fingers are doing, [`motion`] how far things move, [`gesture`] what the gestures do, [`haptics`] what it feels
//! like, and [`settings`] has all of it to choose.

mod contacts;
pub mod gesture;
pub mod haptics;
pub mod motion;
pub mod settings;

use self::{
    contacts::Contacts,
    gesture::{Action, Player},
    haptics::{Effect, Haptics, Tuner},
    motion::{Glide, Motion, NOTCH, length, take},
    settings::{MM, Settings},
};
use crate::{
    applespi::Touches,
    keyboard::{
        Key, KeySet,
        hid::{MediaKey, PointerReport},
    },
};

const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const MIDDLE: u8 = 4;

/// Finger movement for one count of the pointer at a gain of 100 %.
const UNITS_PER_COUNT: i32 = 8;
/// Finger movement for one part of a notch of the wheel at a gain of 100 %: 9 mm a notch.
const UNITS_PER_WHEEL: i32 = 7;
/// A finger that has moved less than this may be about to tap.
const POINT_SLOP: i32 = MM / 2;
/// Pressing the pad down rolls the finger this far.
const CLICK_SLOP: i32 = MM;
/// Two fingers scroll after this.
const SCROLL_SLOP: i32 = MM;
/// Two fingers have pinched after this change of their distance from the middle.
const ZOOM_SLOP: i32 = 2 * MM;
/// Change of that distance for one notch of zoom.
const ZOOM_NOTCH: i32 = 4 * MM;
/// Three fingers and more have swiped after this.
const SWIPE: i32 = 12 * MM;
/// Four fingers and more have pinched after this.
const PINCH: i32 = 8 * MM;
/// How wide the dial on the right edge is.
const DIAL_WIDTH: i32 = 5 * MM;
/// The pad's right edge, from Linux's table for the 15-inch trackpad.
const RIGHT_EDGE: i32 = 7_976;
/// Movement along the edge for one step of the dial.
const DIAL_STEP: i32 = 5 * MM;
/// A tap is over in this time.
const TAP_MS: u64 = 200;
/// Fingers that tap move less than this.
const TAP_TRAVEL: i32 = 2 * MM;
/// After fingers lift, the rest wait this long: they are probably lifting too.
const LIFT_MS: u64 = 100;
/// Fingers landing this soon after a key are doubtful.
const TYPING_MS: u64 = 300;
/// Until they have moved this far.
const TYPING_TRAVEL: i32 = 5 * MM;
/// Time between two steps of a glide.
const GLIDE_STEP_MS: u64 = 8;
/// Ctrl stays down this long after a zoom, until the last of the wheel has reached the computer.
const ZOOM_TAIL_MS: u64 = 40;

/// What to do about the fingers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Response {
    /// Tell the computer, if there is something new.
    pub pointer: Option<PointerReport>,
    /// Play this on the actuator.
    pub haptic: Option<Effect>,
    /// The keys the gestures hold.
    pub keys: KeySet,
    /// The media key the gestures hold.
    pub media: Option<MediaKey>,
    /// Call [`Engine::tick`] at this time, in milliseconds.
    pub wake_at: Option<u64>,
    /// The haptic settings were changed by hand, and are worth saving.
    pub tuned: bool,
}

/// What the fingers are doing.
#[derive(Clone, Copy, Debug, Default)]
enum Mode {
    /// Not clear yet.
    #[default]
    Open,
    /// One finger moves the pointer.
    Point,
    /// Two fingers scroll. False keeps an axis still.
    Scroll { across: bool, along: bool },
    /// Two fingers zoom.
    Zoom,
    /// One finger turns the dial on the right edge.
    Dial,
    /// With Fn held, two fingers set the haptics.
    Tune,
    /// A gesture is made: nothing more until all fingers have left.
    Done,
}

/// How far the pad is pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Up,
    Down,
    Deep,
}

/// From the first finger landing to the last one lifting.
#[derive(Clone, Copy, Debug)]
struct Session {
    since: u64,
    most_fingers: usize,
    /// Nothing happened yet that a tap does not do.
    may_tap: bool,
}

/// Turns the trackpad's reports into what the deck does.
#[derive(Clone, Debug, Default)]
pub struct Engine {
    contacts: Contacts,
    session: Option<Session>,
    fingers: usize,
    mode: Mode,
    /// Movement and change of spread since the mode opened.
    moved: (i32, i32),
    spread: i32,
    /// No movement counts before this time.
    lifting_until: u64,
    motion: Motion,
    dial: i32,
    glide: Option<Glide>,
    glide_at: u64,
    stage: Stage,
    button: u8,
    /// Movement since the pad was pressed.
    since_press: (i32, i32),
    zoom_until: u64,
    player: Player,
    tuner: Tuner,
    tuned: bool,
    last_report: u64,
    keys: KeySet,
    typed_at: Option<u64>,
    told_buttons: u8,
}

/// Movement to report.
#[derive(Clone, Copy, Debug, Default)]
struct Movement {
    pointer: (i32, i32),
    /// To the right and up, in parts of a notch.
    wheel: (i32, i32),
}

impl Engine {
    /// Starts with no finger down.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The keys now held on the keyboard. After a new one, palms brushing the pad are ignored for a moment, and a
    /// glide stops, so that Ctrl does not turn it into a zoom.
    pub fn keys(&mut self, held: &KeySet, now: u64) {
        let before = core::mem::replace(&mut self.keys, *held);
        let mut pressed = held.iter().filter(|key| !before.contains(*key)).peekable();
        if pressed.peek().is_some() {
            self.glide = None;
        }
        // Ctrl and the like go together with clicks.
        if pressed.any(|key| key.modifier_bit().is_none()) {
            self.typed_at = Some(now);
        }
    }

    /// Takes one trackpad report, which arrived at `now` milliseconds.
    ///
    /// With Fn held, two fingers change `haptics`.
    pub fn touched(
        &mut self,
        touches: &Touches,
        now: u64,
        settings: &Settings,
        haptics: &mut Haptics,
    ) -> Response {
        let interval = i32::try_from(now.saturating_sub(self.last_report)).unwrap_or(i32::MAX);
        self.last_report = now;
        let typing = self.typed_at.is_some_and(|at| now.saturating_sub(at) < TYPING_MS);
        self.contacts.update(touches, typing, TYPING_TRAVEL);

        let fingers = self.contacts.fingers().count();
        if fingers > 0 && self.session.is_none() {
            self.session = Some(Session { since: now, most_fingers: 0, may_tap: true });
            self.lifting_until = 0;
            self.glide = None;
        }
        if let Some(session) = &mut self.session {
            session.most_fingers = session.most_fingers.max(fingers);
            session.may_tap &= self.contacts.fingers().all(|finger| finger.travel < TAP_TRAVEL);
        }

        let mut effect = self.press(touches.clicked, fingers, settings);
        let mut movement = Movement::default();
        if fingers != self.fingers {
            self.count_changed(fingers, now, settings);
        } else if self.stage != Stage::Up {
            movement.pointer = self.drag(interval, settings);
        } else if fingers > 0 && now >= self.lifting_until {
            let ticked = self.follow(fingers, interval, settings, haptics, &mut movement);
            effect = effect.or(ticked);
        }
        if fingers == 0 {
            self.lifted(now, settings);
        }
        self.respond(movement, effect, now)
    }

    /// Carries on what takes time: glides, and the keys of gestures.
    pub fn tick(&mut self, now: u64, settings: &Settings) -> Response {
        let mut movement = Movement::default();
        if let Some(glide) = &mut self.glide
            && now >= self.glide_at
        {
            let late = now.saturating_sub(self.glide_at).saturating_add(GLIDE_STEP_MS);
            let interval = i32::try_from(late).unwrap_or(i32::MAX);
            let (counts, more) =
                glide.step(interval, settings.glide_ms, settings.scroll_percent, UNITS_PER_WHEEL);
            movement.wheel = wheel(counts, settings);
            self.glide_at = now.saturating_add(GLIDE_STEP_MS);
            if !more {
                self.glide = None;
            }
        }
        self.respond(movement, None, now)
    }

    /// Works out how far the pad is pressed.
    fn press(&mut self, clicked: bool, fingers: usize, settings: &Settings) -> Option<Effect> {
        let force = self.contacts.force();
        let down = settings.firmness.force().map_or(clicked, |limit| {
            // Letting go takes half the force, so that a trembling finger clicks once.
            force >= if self.stage == Stage::Up { limit } else { limit.div_euclid(2) }
        });
        let deep = i32::from(settings.deep_force);
        let next = match self.stage {
            _ if !down => Stage::Up,
            Stage::Up => Stage::Down,
            // Pushing hard while dragging is not a second click.
            Stage::Down if force >= deep && length(self.since_press) < CLICK_SLOP => Stage::Deep,
            Stage::Deep if force < deep.saturating_mul(2).div_euclid(3) => Stage::Down,
            same @ (Stage::Down | Stage::Deep) => same,
        };
        let before = core::mem::replace(&mut self.stage, next);
        match (before, next) {
            (Stage::Up, Stage::Down) => {
                self.button = match fingers {
                    // A palm or a thumb alone can press, too.
                    0 | 1 => LEFT,
                    2 => RIGHT,
                    _ => MIDDLE,
                };
                self.since_press = (0, 0);
                self.open();
                if let Some(session) = &mut self.session {
                    session.may_tap = false;
                }
                Some(Effect::Press)
            }
            (Stage::Down, Stage::Deep) => {
                if fingers == 1 && settings.gestures.deep_click != Action::None {
                    self.player.play(settings.gestures.deep_click);
                    return Some(Effect::DeepPress);
                }
                None
            }
            (Stage::Deep, Stage::Down) => {
                (fingers == 1 && settings.gestures.deep_click != Action::None).then_some(Effect::DeepRelease)
            }
            (Stage::Down | Stage::Deep, Stage::Up) => {
                self.button = 0;
                self.open();
                Some(Effect::Release)
            }
            _ => None,
        }
    }

    /// With the pad pressed, one finger can hold while another one drags.
    fn drag(&mut self, interval: i32, settings: &Settings) -> (i32, i32) {
        let delta = self.contacts.fastest();
        if length(self.since_press) < CLICK_SLOP {
            self.since_press = plus(self.since_press, delta);
            return (0, 0);
        }
        self.point(delta, interval, settings)
    }

    fn point(&mut self, (dx, dy): (i32, i32), interval: i32, settings: &Settings) -> (i32, i32) {
        // The trackpad counts upwards, a mouse downwards.
        self.motion.update(
            (dx, dy.saturating_neg()),
            interval,
            &settings.pointer_curve,
            settings.pointer_percent,
            UNITS_PER_COUNT,
        )
    }

    fn open(&mut self) {
        self.mode = Mode::Open;
        self.moved = (0, 0);
        self.spread = 0;
        self.motion = Motion::default();
    }

    fn count_changed(&mut self, fingers: usize, now: u64, settings: &Settings) {
        let fewer = fingers < self.fingers;
        self.fingers = fingers;
        match self.mode {
            Mode::Done => return,
            Mode::Scroll { .. } if fewer => {
                self.glide = Glide::start(self.motion, &settings.scroll_curve, settings.glide_ms);
                self.glide_at = now.saturating_add(GLIDE_STEP_MS);
            }
            Mode::Zoom => self.zoom_until = now.saturating_add(ZOOM_TAIL_MS),
            Mode::Open | Mode::Point | Mode::Scroll { .. } | Mode::Dial | Mode::Tune => {}
        }
        if fewer {
            self.lifting_until = now.saturating_add(LIFT_MS);
        }
        self.open();
    }

    /// Follows fingers that have not changed in number.
    fn follow(
        &mut self,
        fingers: usize,
        interval: i32,
        settings: &Settings,
        haptics: &mut Haptics,
        movement: &mut Movement,
    ) -> Option<Effect> {
        // Fingers still down after a lift go on with something else.
        self.glide = None;
        let delta = self.contacts.delta();
        let spread = self.contacts.spread_change();
        match self.mode {
            Mode::Open => {
                self.moved = plus(self.moved, delta);
                self.spread = self.spread.saturating_add(spread);
                return self.decide(fingers, settings);
            }
            Mode::Point => movement.pointer = self.point(delta, interval, settings),
            Mode::Scroll { across, along } => {
                let delta = (if across { delta.0 } else { 0 }, if along { delta.1 } else { 0 });
                let counts = self.motion.update(
                    delta,
                    interval,
                    &settings.scroll_curve,
                    settings.scroll_percent,
                    UNITS_PER_WHEEL,
                );
                movement.wheel = wheel(counts, settings);
            }
            Mode::Zoom => {
                movement.wheel.1 = take(&mut self.spread, spread, ZOOM_NOTCH).saturating_mul(NOTCH);
            }
            Mode::Dial => {
                let steps = take(&mut self.dial, delta.1, DIAL_STEP);
                if steps != 0 {
                    let gestures = &settings.gestures;
                    let action = if steps > 0 { gestures.edge_up } else { gestures.edge_down };
                    for _ in 0..steps.unsigned_abs() {
                        self.player.play(action);
                    }
                    return Some(Effect::Tick);
                }
            }
            Mode::Tune => {
                if self.tuner.moved(delta, haptics) {
                    self.tuned = true;
                    return Some(Effect::Press);
                }
            }
            Mode::Done => {}
        }
        None
    }

    /// Decides what the fingers are doing, once they have moved enough to tell.
    fn decide(&mut self, fingers: usize, settings: &Settings) -> Option<Effect> {
        let gestures = &settings.gestures;
        let (across, along) = (self.moved.0.saturating_abs(), self.moved.1.saturating_abs());
        let moved = length(self.moved);
        let spread = self.spread.saturating_abs();
        match fingers {
            1 => {
                if moved >= POINT_SLOP {
                    let at_edge =
                        self.contacts.fingers().all(|finger| finger.start.0 >= RIGHT_EDGE - DIAL_WIDTH);
                    self.mode = if at_edge && gestures.has_dial() && along > across {
                        self.dial = 0;
                        Mode::Dial
                    } else {
                        Mode::Point
                    };
                }
                None
            }
            2 => {
                if self.keys.fn_held {
                    self.tuner = Tuner::default();
                    self.mode = Mode::Tune;
                } else if gestures.zoom && spread >= ZOOM_SLOP && spread > moved {
                    self.spread = 0;
                    self.mode = Mode::Zoom;
                } else if moved >= SCROLL_SLOP && moved >= spread {
                    // A page scrolls straight unless the fingers clearly go across it.
                    self.mode = Mode::Scroll {
                        across: across.saturating_mul(2) > along,
                        along: along.saturating_mul(2) > across,
                    };
                }
                None
            }
            _ => {
                let swipes = if fingers == 3 { &gestures.three } else { &gestures.four };
                let action = if fingers > 3 && spread >= PINCH && spread > moved {
                    if self.spread > 0 { gestures.spread } else { gestures.pinch }
                } else if moved < SWIPE {
                    return None;
                } else if across > along {
                    if self.moved.0 > 0 { swipes.right } else { swipes.left }
                } else if self.moved.1 > 0 {
                    swipes.up
                } else {
                    swipes.down
                };
                self.mode = Mode::Done;
                self.player.play(action);
                (action != Action::None).then_some(Effect::Tick)
            }
        }
    }

    /// All fingers have left. If they were quick, that was a tap.
    fn lifted(&mut self, now: u64, settings: &Settings) {
        self.mode = Mode::Open;
        let Some(session) = self.session.take() else { return };
        if !settings.tap_to_click || !session.may_tap || now.saturating_sub(session.since) > TAP_MS {
            return;
        }
        let action = match session.most_fingers {
            1 => Action::Click(LEFT),
            2 => Action::Click(RIGHT),
            3 => settings.gestures.three_tap,
            4 => settings.gestures.four_tap,
            _ => Action::None,
        };
        self.player.play(action);
    }

    fn respond(&mut self, movement: Movement, haptic: Option<Effect>, now: u64) -> Response {
        let mut wake_at = self.player.step(now);
        let mut keys = self.player.keys();
        let zooming = matches!(self.mode, Mode::Zoom);
        if zooming || now < self.zoom_until {
            keys.insert(Key::LEFT_CTRL);
            if !zooming {
                wake_at = earliest(wake_at, Some(self.zoom_until));
            }
        }
        wake_at = earliest(wake_at, self.glide.is_some().then_some(self.glide_at));

        let buttons = self.button | self.player.buttons();
        let report = PointerReport {
            buttons,
            x: clamp(movement.pointer.0),
            y: clamp(movement.pointer.1),
            pan: clamp(movement.wheel.0),
            wheel: clamp(movement.wheel.1),
        };
        let still = PointerReport { buttons: self.told_buttons, ..PointerReport::default() };
        self.told_buttons = buttons;
        let tuned = self.tuned && !matches!(self.mode, Mode::Tune);
        self.tuned &= !tuned;
        Response {
            pointer: (report != still).then_some(report),
            haptic,
            keys,
            media: self.player.media(),
            wake_at,
            tuned,
        }
    }
}

/// Wheel movement for finger movement. A wheel turned up shows what is above, a page pulled down does.
const fn wheel((x, y): (i32, i32), settings: &Settings) -> (i32, i32) {
    if settings.natural_scroll { (x.saturating_neg(), y.saturating_neg()) } else { (x, y) }
}

const fn plus(a: (i32, i32), b: (i32, i32)) -> (i32, i32) {
    (a.0.saturating_add(b.0), a.1.saturating_add(b.1))
}

fn earliest(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a.into_iter().chain(b).min()
}

fn clamp(value: i32) -> i16 {
    i16::try_from(value.clamp(-32_767, 32_767)).unwrap_or(0)
}
