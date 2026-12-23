//! Fingers on the trackpad, and what the deck makes of them.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    reason = "test helpers may panic: that fails the test"
)]

use deck_core::{
    applespi::{Command, Event, Finger, Touches},
    keyboard::{
        Key, KeySet,
        hid::{MediaKey, PointerReport},
    },
    trackpad::{
        Engine, Response,
        gesture::Action,
        haptics::{Actuator, Effect, Haptics, Pulse},
        motion::{Curve, CurvePoint},
        settings::{Firmness, MM, Settings},
    },
};
use proptest::prelude::*;

/// Time between two reports.
const REPORT_MS: u64 = 8;
const PRESSED: i16 = 150;

/// A hand on the pad. Places are in millimetres from the middle, up and to the right.
struct Hand {
    engine: Engine,
    settings: Settings,
    haptics: Haptics,
    now: u64,
    fingers: Vec<(i32, i32)>,
    force: i16,
    clicked: bool,
    wake_at: Option<u64>,
    seen: Vec<Response>,
}

impl Hand {
    fn new() -> Self {
        Self::with(Settings::DEFAULT)
    }

    fn with(settings: Settings) -> Self {
        Self {
            engine: Engine::new(),
            settings,
            haptics: Haptics::DEFAULT,
            now: 1_000,
            fingers: Vec::new(),
            force: 50,
            clicked: false,
            wake_at: None,
            seen: Vec::new(),
        }
    }

    fn note(&mut self, response: Response) {
        self.wake_at = response.wake_at;
        self.seen.push(response);
    }

    /// Lets time pass, with the engine's own timer running.
    fn wait(&mut self, ms: u64) {
        let end = self.now + ms;
        while let Some(at) = self.wake_at.filter(|at| *at <= end) {
            self.now = at.max(self.now);
            let response = self.engine.tick(self.now, &self.settings);
            assert!(response.wake_at.is_none_or(|next| next > self.now), "the engine must not spin");
            self.note(response);
        }
        self.now = end;
    }

    fn report(&mut self) {
        self.wait(REPORT_MS);
        let place = |mm: i32, middle: i32| i16::try_from(mm * MM + middle).unwrap();
        let fingers = self
            .fingers
            .iter()
            .map(|(x, y)| Finger { x: place(*x, 260), y: place(*y, 4_560), size: 500, pressure: self.force })
            .collect();
        let touches = Touches { clicked: self.clicked, fingers };
        let response = self.engine.touched(&touches, self.now, &self.settings, &mut self.haptics);
        self.note(response);
    }

    fn land(&mut self, fingers: &[(i32, i32)]) -> &mut Self {
        self.fingers = fingers.to_vec();
        self.report();
        self
    }

    /// Moves all fingers by so many millimetres in each of some reports.
    fn slide(&mut self, step: (i32, i32), reports: usize) -> &mut Self {
        for _ in 0..reports {
            for finger in &mut self.fingers {
                *finger = (finger.0 + step.0, finger.1 + step.1);
            }
            self.report();
        }
        self
    }

    fn hold(&mut self, reports: usize) -> &mut Self {
        self.slide((0, 0), reports)
    }

    fn press(&mut self) -> &mut Self {
        self.force = PRESSED;
        self.clicked = true;
        self.hold(1)
    }

    fn release(&mut self) -> &mut Self {
        self.force = 50;
        self.clicked = false;
        self.hold(1)
    }

    fn lift(&mut self) -> &mut Self {
        self.fingers.clear();
        self.report();
        self
    }

    /// Lifts, and waits until all is over.
    fn finish(&mut self) -> &mut Self {
        self.lift();
        self.wait(5_000);
        assert_eq!(self.wake_at, None, "the engine must come to rest");
        let last = self.seen.last().unwrap();
        assert_eq!((last.keys, last.media), (KeySet::EMPTY, None), "no key stays held");
        self
    }

    fn total(&self, field: impl Fn(&PointerReport) -> i16) -> i32 {
        self.seen.iter().filter_map(|seen| seen.pointer.as_ref()).map(|report| i32::from(field(report))).sum()
    }

    fn travelled(&self) -> (i32, i32) {
        (self.total(|report| report.x), self.total(|report| report.y))
    }

    /// To the right and up.
    fn scrolled(&self) -> (i32, i32) {
        (self.total(|report| report.pan), self.total(|report| report.wheel))
    }

    /// Every set of buttons the computer was told, without repeats.
    fn buttons(&self) -> Vec<u8> {
        let mut buttons: Vec<u8> =
            self.seen.iter().filter_map(|seen| seen.pointer.as_ref()).map(|report| report.buttons).collect();
        buttons.dedup();
        buttons
    }

    /// Every set of keys the gestures held, without repeats.
    fn keys(&self) -> Vec<Vec<Key>> {
        let mut keys: Vec<Vec<Key>> = self.seen.iter().map(|seen| seen.keys.iter().collect()).collect();
        keys.dedup();
        keys.retain(|keys| !keys.is_empty());
        keys
    }

    fn media(&self) -> Vec<Option<MediaKey>> {
        let mut media: Vec<_> = self.seen.iter().map(|seen| seen.media).collect();
        media.dedup();
        // One entry for each press.
        media.retain(Option::is_some);
        media
    }

    fn felt(&self) -> Vec<Effect> {
        self.seen.iter().filter_map(|seen| seen.haptic).collect()
    }
}

fn row(fingers: i32) -> Vec<(i32, i32)> {
    (0..fingers).map(|finger| (finger * 18 - 30, 0)).collect()
}

fn key(key: Key) -> KeySet {
    std::iter::once(key).collect()
}

const fn fn_key(held: bool) -> KeySet {
    let mut keys = KeySet::EMPTY;
    keys.fn_held = held;
    keys
}

const WIN: Key = Key::LEFT_GUI;
const CTRL: Key = Key::LEFT_CTRL;

#[test]
fn one_finger_moves_the_pointer() {
    let mut hand = Hand::new();
    hand.land(&[(0, 0)]).slide((1, 1), 20).hold(20).finish();
    let (x, y) = hand.travelled();
    assert!(x > 100 && y == -x, "to the right and up: {x}, {y}");
    assert_eq!(hand.scrolled(), (0, 0));
    assert_eq!(hand.buttons(), [0], "a long stroke is not a tap");
}

#[test]
fn a_fast_stroke_goes_further_than_a_slow_one() {
    let mut slow = Hand::new();
    slow.land(&[(-40, 0)]);
    for _ in 0..40 {
        slow.slide((1, 0), 1).hold(9);
    }
    let mut fast = Hand::new();
    fast.land(&[(-40, 0)]).slide((4, 0), 10);
    assert!(fast.travelled().0 > 3 * slow.travelled().0, "{:?} {:?}", fast.travelled(), slow.travelled());
}

#[test]
fn a_resting_finger_does_not_move_the_pointer() {
    let mut hand = Hand::new();
    hand.land(&[(0, 0)]).hold(100).finish();
    assert!(hand.seen.iter().all(|seen| seen.pointer.is_none() && seen.haptic.is_none()));
}

#[test]
fn landing_and_lifting_fingers_do_not_make_the_pointer_jump() {
    let mut hand = Hand::new();
    hand.land(&[(-30, 0)]).hold(5).land(&[(-30, 0), (30, 5)]).hold(5).land(&[(30, 5)]).hold(30).finish();
    assert_eq!((hand.travelled(), hand.scrolled()), ((0, 0), (0, 0)));
}

#[test]
fn a_page_follows_two_fingers() {
    let mut hand = Hand::new();
    hand.land(&[(-10, 0), (10, 0)]).slide((0, 1), 20).hold(20).finish();
    let (across, along) = hand.scrolled();
    assert!(across == 0 && along < -200, "{along}");
    assert_eq!(hand.travelled(), (0, 0));

    let mut wheel = Hand::with(Settings { natural_scroll: false, ..Settings::DEFAULT });
    wheel.land(&[(-10, 0), (10, 0)]).slide((0, 1), 20).hold(20).finish();
    assert_eq!(wheel.scrolled().1, -along, "the other way round");
}

#[test]
fn a_page_scrolls_straight_when_the_fingers_nearly_do() {
    let scrolled = |step| {
        let mut hand = Hand::new();
        hand.land(&[(-10, 0), (10, 0)]).slide(step, 10).hold(20).finish();
        hand.scrolled()
    };
    assert_eq!(scrolled((1, 3)).0, 0);
    assert_eq!(scrolled((3, 1)).1, 0);
    let (across, along) = scrolled((2, 2));
    assert!(across < 0 && along < 0, "slanted is allowed");
}

#[test]
fn a_thrown_page_glides_to_a_stop() {
    let throw = |settings| {
        let mut hand = Hand::with(settings);
        hand.land(&[(-10, -20), (10, -20)]).slide((0, 3), 12);
        let before = hand.scrolled().1;
        hand.finish();
        (before, hand.scrolled().1 - before, hand)
    };
    let (_, glided, hand) = throw(Settings::DEFAULT);
    assert!(glided < -500, "{glided}");
    let steps: Vec<i16> =
        hand.seen.iter().filter_map(|seen| seen.pointer).map(|report| report.wheel).skip(12).collect();
    assert!(steps.first().unwrap() < steps.last().unwrap(), "it slows down");
    assert_eq!(throw(Settings { glide_ms: 0, ..Settings::DEFAULT }).1, 0, "gliding can be switched off");
}

#[test]
fn a_page_that_stood_still_does_not_glide() {
    let mut hand = Hand::new();
    hand.land(&[(-10, -20), (10, -20)]).slide((0, 3), 12).hold(12);
    let before = hand.scrolled();
    hand.finish();
    assert_eq!(hand.scrolled(), before);
}

#[test]
fn a_touch_or_a_key_stops_the_glide() {
    let gliding = || {
        let mut hand = Hand::new();
        hand.land(&[(-10, -20), (10, -20)]).slide((0, 3), 12).lift();
        hand.wait(50);
        hand
    };
    let mut touched = gliding();
    touched.land(&[(0, 0)]);
    let before = touched.scrolled();
    touched.hold(50);
    assert_eq!(touched.scrolled(), before);

    let mut typed = gliding();
    let before = typed.scrolled();
    typed.engine.keys(&key(CTRL), typed.now);
    typed.wait(1_000);
    assert_eq!(typed.scrolled(), before);
}

#[test]
fn a_finger_lifting_late_does_not_move_the_pointer() {
    let mut hand = Hand::new();
    hand.land(&[(-10, 0), (10, 0)]).slide((0, 2), 12);
    hand.fingers.truncate(1);
    hand.slide((0, 2), 4).finish();
    assert_eq!(hand.travelled(), (0, 0));
}

#[test]
fn a_pinch_zooms_with_ctrl_held() {
    let mut hand = Hand::new();
    hand.land(&[(-10, 0), (10, 0)]);
    for step in 1..=16 {
        hand.land(&[(-10 - step, 0), (10 + step, 0)]);
    }
    hand.finish();
    assert_eq!(hand.keys(), [[CTRL]]);
    let (across, zoomed) = hand.scrolled();
    assert!(across == 0 && zoomed > 0 && zoomed % 120 == 0, "whole notches, inwards: {zoomed}");
    let held = |seen: &Response| seen.keys.contains(CTRL);
    assert!(hand.seen.iter().all(|seen| seen.pointer.is_none_or(|report| report.wheel == 0) || held(seen)));
}

#[test]
fn swipes_press_their_shortcuts_once() {
    let swipe = |fingers, step| {
        let mut hand = Hand::new();
        hand.land(&row(fingers)).slide(step, 20).finish();
        assert_eq!((hand.travelled(), hand.scrolled()), ((0, 0), (0, 0)));
        assert_eq!(hand.felt(), [Effect::Tick]);
        hand.keys()
    };
    assert_eq!(swipe(3, (0, 1)), [[Key(0x2B), WIN]]);
    assert_eq!(swipe(3, (0, -1)), [[Key(0x07), WIN]]);
    assert_eq!(swipe(3, (-1, 0)), [[Key::RIGHT, CTRL, WIN]]);
    assert_eq!(swipe(3, (1, 0)), [[Key::LEFT, CTRL, WIN]]);
    assert_eq!(swipe(4, (0, 1)), [[Key::UP, WIN]]);
    assert_eq!(swipe(4, (0, -1)), [[Key::DOWN, WIN]]);
    assert_eq!(swipe(5, (-1, 0)), [[Key::RIGHT, Key::LEFT_ALT]]);
    assert_eq!(swipe(4, (1, 0)), [[Key::LEFT, Key::LEFT_ALT]]);
}

#[test]
fn a_gesture_can_do_nothing() {
    let mut settings = Settings::DEFAULT;
    settings.gestures.three.up = Action::None;
    let mut hand = Hand::with(settings);
    hand.land(&row(3)).slide((0, 1), 20).finish();
    assert!(hand.keys().is_empty() && hand.felt().is_empty());
}

#[test]
fn the_whole_hand_pinches_and_spreads() {
    let grab = |from: i32, to: i32| {
        let mut hand = Hand::new();
        let at = |mm: i32| [(-mm, 0), (mm, 0), (0, mm), (0, -mm)];
        hand.land(&at(from));
        for step in 0..=20 {
            hand.land(&at(from + (to - from) * step / 20));
        }
        hand.finish();
        hand.keys()
    };
    assert_eq!(grab(35, 12), [[WIN]]);
    assert_eq!(grab(12, 35), [[Key(0x07), WIN]]);
}

#[test]
fn taps_click() {
    let tap = |fingers| {
        let mut hand = Hand::new();
        hand.land(&row(fingers)).hold(5).finish();
        (hand.buttons(), hand.keys())
    };
    assert_eq!(tap(1), (vec![1, 0], vec![]));
    assert_eq!(tap(2), (vec![2, 0], vec![]));
    assert_eq!(tap(3), (vec![4, 0], vec![]));
    assert_eq!(tap(4), (vec![], vec![vec![Key(0x04), WIN]]));
    assert_eq!(tap(5), (vec![], vec![]));
}

#[test]
fn two_quick_taps_are_two_clicks() {
    let mut hand = Hand::new();
    hand.land(&[(0, 0)]).hold(2).lift().land(&[(0, 0)]).hold(2).finish();
    assert_eq!(hand.buttons(), [1, 0, 1, 0]);
}

#[test]
fn slow_or_unwanted_taps_do_not_click() {
    let mut slow = Hand::new();
    slow.land(&[(0, 0)]).hold(40).finish();
    assert!(slow.buttons().is_empty());
    let mut off = Hand::with(Settings { tap_to_click: false, ..Settings::DEFAULT });
    off.land(&[(0, 0)]).hold(5).finish();
    assert!(off.buttons().is_empty());
}

#[test]
fn a_press_clicks_and_is_felt() {
    for (fingers, button) in [(1, 1), (2, 2), (3, 4)] {
        let mut hand = Hand::new();
        hand.land(&row(fingers)).press();
        // Lifting a finger does not change the button.
        hand.land(&row(1)).hold(5).release().finish();
        assert_eq!(hand.buttons(), [button, 0]);
        assert_eq!(hand.felt(), [Effect::Press, Effect::Release]);
    }
}

#[test]
fn a_press_does_not_move_the_pointer_but_a_drag_does() {
    let mut hand = Hand::new();
    hand.land(&[(0, 0)]).press();
    assert_eq!(hand.travelled(), (0, 0));
    // One finger holds, the other one drags.
    hand.land(&[(0, 0), (20, 20)]);
    for step in 1..=20 {
        hand.land(&[(0, 0), (20 + step, 20)]);
    }
    assert!(hand.travelled().0 > 100);
    assert_eq!(hand.buttons(), [1]);
}

#[test]
fn the_firmness_of_a_click_can_be_chosen() {
    let clicks = |firmness, force| {
        let mut hand = Hand::with(Settings { firmness, ..Settings::DEFAULT });
        hand.land(&[(0, 0)]);
        hand.force = force;
        hand.hold(1);
        hand.seen.last().unwrap().haptic == Some(Effect::Press)
    };
    assert!(clicks(Firmness::Light, 90) && !clicks(Firmness::Light, 89));
    assert!(clicks(Firmness::Firm, 200) && !clicks(Firmness::Firm, 199));
    assert!(!clicks(Firmness::Medium, 1_000), "the trackpad decides");
}

#[test]
fn a_trembling_finger_clicks_once() {
    let mut hand = Hand::with(Settings { firmness: Firmness::Firm, ..Settings::DEFAULT });
    hand.land(&[(0, 0)]);
    for force in [200, 190, 205, 150, 201, 120, 90] {
        hand.force = force;
        hand.hold(1);
    }
    assert_eq!(hand.felt(), [Effect::Press, Effect::Release]);
}

#[test]
fn pressing_harder_clicks_a_second_time() {
    let mut hand = Hand::new();
    hand.land(&[(0, 0)]).press();
    hand.force = 400;
    hand.hold(10);
    hand.force = PRESSED;
    hand.hold(5).release().finish();
    assert_eq!(hand.felt(), [Effect::Press, Effect::DeepPress, Effect::DeepRelease, Effect::Release]);
    assert_eq!(hand.media(), [Some(MediaKey::PlayPause)]);
    assert_eq!(hand.buttons(), [1, 0]);
}

#[test]
fn pressing_harder_while_dragging_does_nothing() {
    let mut hand = Hand::new();
    hand.land(&[(0, 0)]).press().slide((1, 0), 10);
    hand.force = 400;
    hand.hold(5).release().finish();
    assert_eq!(hand.felt(), [Effect::Press, Effect::Release]);
    assert!(hand.media().is_empty());
}

#[test]
fn the_right_edge_is_a_volume_dial() {
    let turn = |step| {
        let mut hand = Hand::new();
        hand.land(&[(79, 0)]).slide((0, step), 21).finish();
        assert_eq!(hand.travelled(), (0, 0));
        (hand.media(), hand.felt())
    };
    // Four steps of 5 mm, each felt.
    assert_eq!(turn(1), (vec![Some(MediaKey::VolumeUp); 4], vec![Effect::Tick; 4]));
    assert_eq!(turn(-1), (vec![Some(MediaKey::VolumeDown); 4], vec![Effect::Tick; 4]));

    let mut settings = Settings::DEFAULT;
    settings.gestures.edge_up = Action::None;
    settings.gestures.edge_down = Action::None;
    let mut plain = Hand::with(settings);
    plain.land(&[(79, 0)]).slide((0, 1), 21).finish();
    assert!(plain.travelled().1 < 0 && plain.media().is_empty(), "without a dial it is pad like any other");
}

#[test]
fn typing_keeps_the_palms_out() {
    let mut hand = Hand::new();
    hand.engine.keys(&key(Key(4)), hand.now);
    hand.land(&[(0, 0)]).hold(5).finish();
    assert!(hand.buttons().is_empty(), "no tap");
    hand.engine.keys(&KeySet::EMPTY, hand.now);
    hand.engine.keys(&key(Key(5)), hand.now);
    hand.land(&[(0, 0)]).slide((1, 0), 4);
    assert_eq!(hand.travelled(), (0, 0));
    hand.slide((1, 0), 20);
    assert!(hand.travelled().0 > 0, "a finger that means it gets through");
}

#[test]
fn a_palm_and_a_resting_thumb_do_not_count() {
    let mut hand = Hand::new();
    hand.land(&[(0, -45), (0, 0)]);
    for step in 1..=20 {
        hand.land(&[(0, -45), (step, 0)]);
    }
    assert!(hand.travelled().0 > 50 && hand.scrolled() == (0, 0), "the thumb rests");

    let mut engine = Engine::new();
    let mut haptics = Haptics::DEFAULT;
    let palm = |x| Finger { x, y: 0, size: 2_000, pressure: 60 };
    for step in 0..40 {
        let touches = Touches { clicked: false, fingers: std::iter::once(palm(step * 100)).collect() };
        let now = 1_000 + u64::from(step.unsigned_abs()) * REPORT_MS;
        assert_eq!(engine.touched(&touches, now, &Settings::DEFAULT, &mut haptics), Response::default());
    }
}

#[test]
fn fn_and_two_fingers_tune_the_click() {
    let tune = |step, reports| {
        let mut hand = Hand::new();
        hand.engine.keys(&fn_key(true), hand.now);
        hand.land(&[(-10, 0), (10, 0)]).slide(step, reports).finish();
        assert_eq!(hand.scrolled(), (0, 0));
        assert_eq!(hand.seen.iter().filter(|seen| seen.tuned).count(), 1, "saved once, at the end");
        assert!(hand.felt().iter().all(|effect| *effect == Effect::Press));
        assert!(!hand.felt().is_empty(), "every step can be felt");
        hand.haptics
    };
    let default = Haptics::DEFAULT;
    let stronger = tune((0, 1), 20);
    assert!(stronger.strength > default.strength && stronger.softness == default.softness);
    let softer = tune((1, 0), 20);
    assert!(softer.softness > default.softness && softer.strength == default.strength);
    assert_eq!(tune((0, -2), 40).strength, 0, "all the way down is off");
}

#[test]
fn effects_scale_with_the_strength() {
    let haptics = Haptics::DEFAULT;
    let strength = |effect, gentle| haptics.pulse(effect, gentle).unwrap().strength;
    assert_eq!(strength(Effect::Press, false), 150);
    assert_eq!(strength(Effect::Press, true), 75, "gentle on a weak battery");
    assert_eq!(strength(Effect::DeepPress, false), 195);
    assert_eq!(strength(Effect::Tick, false), 60);
    assert!(haptics.pulse(Effect::Press, false).unwrap().full);
    assert!(!haptics.pulse(Effect::Release, false).unwrap().full);
    let off = Haptics { strength: 0, ..haptics };
    assert_eq!(off.pulse(Effect::Press, false), None);
    let loud = Haptics { strength: 255, deep_percent: 255, ..haptics };
    assert_eq!(loud.pulse(Effect::DeepPress, false).unwrap().strength, 255);
}

#[test]
fn the_actuator_is_taken_first_and_a_refused_click_is_played_again_once() {
    let mut actuator = Actuator::default();
    let pulse = Pulse { strength: 1, softness: 2, full: true };
    assert_eq!(actuator.play(pulse), None, "nothing is known to be there");
    assert!(actuator.event(&Event::Actuator(false)).is_empty());
    assert_eq!(actuator.play(pulse), None);
    assert_eq!(actuator.event(&Event::Actuator(true)), [Command::TakeActuator]);
    assert_eq!(actuator.play(pulse), Some(Command::Play(pulse)));
    assert_eq!(actuator.event(&Event::NotPlayed), [Command::TakeActuator, Command::Play(pulse)]);
    assert!(actuator.event(&Event::NotPlayed).is_empty(), "not for ever");
    assert!(actuator.event(&Event::Done).is_empty());
    assert_eq!(actuator.play(pulse), Some(Command::Play(pulse)));
    assert_eq!(actuator.event(&Event::NotPlayed).len(), 2, "the next click tries again");
}

#[test]
fn curves_go_straight_from_point_to_point() {
    let curve =
        Curve([(10, 50), (20, 100), (40, 300), (40, 400)].map(|(speed, gain)| CurvePoint { speed, gain }));
    let gains = [0, 10, 15, 20, 30, 39, 40, 10_000].map(|speed| curve.gain(speed));
    assert_eq!(gains, [50, 50, 75, 100, 200, 290, 400, 400]);
}

#[test]
fn ctrl_and_a_tap_go_together() {
    let mut hand = Hand::new();
    hand.engine.keys(&key(CTRL), hand.now);
    hand.land(&[(0, 0)]).hold(5).finish();
    assert_eq!(hand.buttons(), [1, 0]);
}

proptest! {
    #[test]
    fn nothing_the_trackpad_sends_leaves_a_button_or_key_held(
        reports in proptest::collection::vec(
            (
                any::<bool>(),
                proptest::collection::vec((any::<i16>(), any::<i16>(), any::<i16>(), any::<i16>()), 0..=11),
                0_u64..200,
                any::<bool>(),
            ),
            1..60,
        ),
    ) {
        let mut engine = Engine::new();
        let settings = Settings::DEFAULT;
        let mut haptics = Haptics::DEFAULT;
        let mut now = 0;
        let mut buttons = 0;
        for (clicked, fingers, pause, fn_held) in reports {
            now += pause;
            engine.keys(&fn_key(fn_held), now);
            let fingers = fingers.into_iter().map(|(x, y, size, pressure)| Finger { x, y, size, pressure }).collect();
            let response = engine.touched(&Touches { clicked, fingers }, now, &settings, &mut haptics);
            buttons = response.pointer.map_or(buttons, |report| report.buttons);
        }
        let mut response = engine.touched(&Touches::default(), now + 1, &settings, &mut haptics);
        let mut steps = 0;
        loop {
            buttons = response.pointer.map_or(buttons, |report| report.buttons);
            let Some(at) = response.wake_at else { break };
            steps += 1;
            prop_assert!(steps < 2_000, "the engine must come to rest");
            now = now.max(at);
            response = engine.tick(now, &settings);
        }
        prop_assert_eq!(buttons, 0);
        prop_assert_eq!(response.keys, KeySet::EMPTY);
        prop_assert_eq!(response.media, None);
    }
}
