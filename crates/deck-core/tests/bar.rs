//! What the Touch Bar shows, and what touching it does.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test may panic, in its helpers as well"
)]

use std::ops::Range;

use deck_core::{
    bar::{
        Action, Bar, CHARGER_NOTE_MS, Canvas, Colour, Column, Contact, DIM_AFTER_MS, HEIGHT, Light,
        OFF_AFTER_MS, Phase,
        screens::{self, Screen},
        state::State,
    },
    deck::{Battery, Charge, Host, Pairing},
    keyboard::{
        Key,
        hid::MediaKey,
        keymap::{Command, Layer},
    },
    link::{DeckState, Press},
    panel::{Frame, Shape},
    selftest::Model,
};
use proptest::prelude::*;

const LENGTH: u16 = 2_170;
const SHORT: u16 = 2_008;
const SCREENS: [Screen; 7] = [
    Screen::Keys,
    Screen::Menu,
    Screen::Media,
    Screen::Shortcuts,
    Screen::Timer,
    Screen::Deck,
    Screen::Battery,
];
const CHARGES: [Charge; 6] =
    [Charge::Discharging, Charge::Charging, Charge::NearlyFull, Charge::Full, Charge::Paused, Charge::Fault];

/// Places on the A1990's bar.
const ESCAPE: u16 = 60;
const F1: u16 = 220;
const F3: u16 = 490;
const MENU: u16 = 1_890;
const STATUS: u16 = 2_060;

/// A display that refuses pixels it does not have.
#[derive(Clone, PartialEq, Eq)]
struct Glass {
    length: u16,
    pixels: Vec<Colour>,
}

impl Glass {
    fn new(length: u16) -> Self {
        // A colour no screen uses, to find what was never drawn.
        Self { length, pixels: vec![[1, 2, 3]; usize::from(length) * usize::from(HEIGHT)] }
    }

    fn at(&self, x: u16, y: u16) -> Colour {
        self.pixels[usize::from(x) * usize::from(HEIGHT) + usize::from(y)]
    }

    fn columns(&self, part: Range<u16>) -> &[Colour] {
        &self.pixels
            [usize::from(part.start) * usize::from(HEIGHT)..usize::from(part.end) * usize::from(HEIGHT)]
    }
}

impl Canvas for Glass {
    fn column(&mut self, x: u16, column: &Column) {
        assert!(x < self.length, "{x} is outside the display");
        self.pixels[usize::from(x) * column.len()..][..column.len()].copy_from_slice(column);
    }
}

fn battery(charge: Charge, percent: u8) -> Battery {
    Battery {
        percent: Some(percent),
        charge,
        voltage_mv: 11_600,
        current_ma: if charge == Charge::Discharging { -250 } else { 1_000 },
        input_mv: if charge == Charge::Discharging { 0 } else { 20_000 },
        minutes: Some(155),
    }
}

fn on(charge: Charge, percent: u8) -> DeckState {
    DeckState { battery: Some(battery(charge, percent)), host: Some(Host::Usb), ..State::START.deck }
}

fn bar() -> Bar {
    let mut bar = Bar::new(LENGTH);
    bar.deck(on(Charge::Discharging, 64), 0);
    bar
}

fn picture(bar: &Bar, now: u64) -> Glass {
    let mut glass = Glass::new(LENGTH);
    let mut bar = bar.clone();
    bar.redraw();
    assert_eq!(bar.draw(&mut glass, now), Some(0..LENGTH));
    glass
}

const AMBER: Colour = [255, 176, 32];

const fn is_green([red, green, blue]: Colour) -> bool {
    green > red.saturating_add(40) && green > blue.saturating_add(40)
}

/// The glass of a key with nothing on it.
const fn is_dark([red, green, blue]: Colour) -> bool {
    red < 45 && green < 45 && blue < 50
}

const fn is_white([red, green, blue]: Colour) -> bool {
    red > 200 && green > 200 && blue > 200
}

/// Whether the middle of the bar asks for the user.
fn is_alarming(picture: &Glass) -> bool {
    picture.columns(156..1_836).contains(&AMBER)
}

fn finger(bar: &mut Bar, phase: Phase, x: u16, now: u64) {
    bar.touch(Contact { id: 0, x, y: 0, phase }, now);
}

fn tap(bar: &mut Bar, x: u16, now: u64) {
    finger(bar, Phase::Down, x, now);
    finger(bar, Phase::Up, x, now);
}

/// Everything the bar wants done, with the time each took to come.
fn timed(bar: &mut Bar, now: u64) -> Vec<(u64, Action)> {
    (0..2_000)
        .flat_map(|after| {
            std::iter::from_fn(|| bar.next_action(now + after)).map(move |a| (after, a)).collect::<Vec<_>>()
        })
        .collect()
}

fn actions(bar: &mut Bar, now: u64) -> Vec<Action> {
    timed(bar, now).into_iter().map(|(_, action)| action).collect()
}

fn pressed(press: Press) -> Vec<Action> {
    vec![Action::Held(Some(press)), Action::Held(None)]
}

#[test]
fn a_function_key_is_held_as_long_as_the_finger() {
    let mut bar = bar();
    let key = |code| Action::Held(Some(Press::Key(Key(code))));
    for (now, x, code) in [(0, ESCAPE, 0x29), (20_000, F1, 0x3A), (40_000, F3, 0x3C), (60_000, 1_750, 0x45)] {
        finger(&mut bar, Phase::Down, x, now);
        assert_eq!(actions(&mut bar, now), [key(code)]);
        finger(&mut bar, Phase::Move, x + 5, now);
        assert_eq!(actions(&mut bar, now + 5_000), []);
        // It lets go even if the finger has slid off the key.
        finger(&mut bar, Phase::Up, 1_000, now);
        assert_eq!(actions(&mut bar, now + 10_000), [Action::Held(None)]);
    }
}

#[test]
fn the_shorter_bar_has_the_same_keys_without_escape() {
    let mut bar = Bar::new(SHORT);
    bar.deck(DeckState { model: Model::A2141, ..on(Charge::Discharging, 64) }, 0);
    let mut glass = Glass::new(SHORT);
    assert_eq!(bar.draw(&mut glass, 0), Some(0..SHORT));
    finger(&mut bar, Phase::Down, 0, 0);
    assert_eq!(actions(&mut bar, 0), [Action::Held(Some(Press::Key(Key::F1)))]);

    let long = picture(&self::bar(), 0);
    assert!(glass.columns(0..1_680) == long.columns(156..1_836), "the middle is the same on both");
}

#[test]
fn the_media_row_sends_f_keys_and_shortcuts_where_there_is_no_media_key() {
    let mut bar = bar();
    bar.deck(DeckState { media_row: true, ..on(Charge::Discharging, 64) }, 0);
    tap(&mut bar, F1, 0);
    assert_eq!(actions(&mut bar, 0), pressed(Press::Key(Key::F1)));
    tap(&mut bar, F3, 5_000);
    assert_eq!(actions(&mut bar, 5_000), pressed(Press::Shortcut { modifiers: 0x08, key: Key(0x2B) }));
}

#[test]
fn a_press_and_its_release_are_20_ms_apart() {
    let mut bar = bar();
    tap(&mut bar, F1, 0);
    tap(&mut bar, F3, 0);
    let times: Vec<_> = timed(&mut bar, 0).into_iter().map(|(time, _)| time).collect();
    assert_eq!(times, [0, 20, 40, 60]);
}

#[test]
fn the_newest_finger_counts() {
    let mut bar = bar();
    bar.touch(Contact { id: 1, x: ESCAPE, y: 0, phase: Phase::Down }, 0);
    bar.touch(Contact { id: 2, x: F1, y: 0, phase: Phase::Down }, 0);
    bar.touch(Contact { id: 1, x: ESCAPE, y: 0, phase: Phase::Up }, 0);
    bar.touch(Contact { id: 1, x: ESCAPE, y: 0, phase: Phase::Cancel }, 0);
    let held = |code| Action::Held(Some(Press::Key(Key(code))));
    assert_eq!(actions(&mut bar, 0), [held(0x29), Action::Held(None), held(0x3A)]);
    bar.touch(Contact { id: 2, x: F1, y: 0, phase: Phase::Cancel }, 0);
    assert_eq!(actions(&mut bar, 5_000), [Action::Held(None)]);
}

#[test]
fn a_shortcut_waits_for_the_finger_to_leave_and_can_be_called_off() {
    let mut bar = bar();
    bar.show(Screen::Shortcuts);
    finger(&mut bar, Phase::Down, 200, 0);
    assert_eq!(actions(&mut bar, 0), []);
    finger(&mut bar, Phase::Up, 1_000, 0);
    assert_eq!(actions(&mut bar, 0), []);
    tap(&mut bar, 200, 0);
    assert_eq!(actions(&mut bar, 0), pressed(Press::Shortcut { modifiers: 0x0A, key: Key(0x16) }));
}

#[test]
fn a_slide_steps_the_volume_both_ways() {
    let mut bar = bar();
    bar.show(Screen::Media);
    finger(&mut bar, Phase::Down, 1_000, 0);
    finger(&mut bar, Phase::Move, 1_023, 0);
    assert_eq!(actions(&mut bar, 0), []);
    finger(&mut bar, Phase::Move, 1_050, 0);
    assert_eq!(actions(&mut bar, 0), pressed(Press::Media(MediaKey::VolumeUp)).repeat(2));
    finger(&mut bar, Phase::Move, 1_020, 5_000);
    assert_eq!(actions(&mut bar, 5_000), pressed(Press::Media(MediaKey::VolumeDown)));
    // A fast slide is not lost, but does not run on for seconds either.
    finger(&mut bar, Phase::Move, 1_280, 10_000);
    assert_eq!(actions(&mut bar, 10_000).len(), 8);
    finger(&mut bar, Phase::Move, 1_280, 15_000);
    assert_eq!(actions(&mut bar, 15_000).len(), 8);
}

#[test]
fn the_light_sliders_set_levels_and_only_the_latest_waits() {
    let mut bar = bar();
    bar.show(Screen::Deck);
    for x in [1_000, 1_100, 156 + 752 + 439] {
        finger(&mut bar, if x == 1_000 { Phase::Down } else { Phase::Move }, x, 0);
    }
    assert_eq!(actions(&mut bar, 0), [Action::Command(Command::Light(255))]);
    finger(&mut bar, Phase::Move, 0, 0);
    assert_eq!(actions(&mut bar, 0), [Action::Command(Command::Light(0))]);
    finger(&mut bar, Phase::Up, 0, 0);

    finger(&mut bar, Phase::Down, 1_600, 0);
    finger(&mut bar, Phase::Move, 0, 0);
    assert_eq!(actions(&mut bar, 0), [Action::Brightness(screens::MIN_BRIGHTNESS)]);
    assert_eq!(bar.light(0), Light::On(screens::MIN_BRIGHTNESS));
}

#[test]
fn the_deck_screen_picks_the_computer() {
    let mut bar = bar();
    for (x, host) in [(200, Host::Usb), (450, Host::Dongle), (700, Host::Bluetooth)] {
        bar.show(Screen::Deck);
        tap(&mut bar, x, 0);
        assert_eq!(actions(&mut bar, 0), [Action::Command(Command::Use(host))]);
    }
}

#[test]
fn the_right_end_leads_to_the_menu_the_battery_and_back() {
    let mut bar = bar();
    let screen = |screen| {
        let mut bar = self::bar();
        bar.show(screen);
        picture(&bar, 0)
    };
    let shows = |bar: &Bar, wanted| picture(bar, 0) == screen(wanted);
    tap(&mut bar, MENU, 0);
    assert!(shows(&bar, Screen::Menu));
    for (number, wanted) in
        (0..).zip([Screen::Media, Screen::Shortcuts, Screen::Timer, Screen::Deck, Screen::Battery])
    {
        bar.show(Screen::Menu);
        tap(&mut bar, 300 + number * 332, 0);
        assert!(shows(&bar, wanted), "{wanted:?}");
    }
    tap(&mut bar, MENU, 0);
    assert!(shows(&bar, Screen::Keys));
    tap(&mut bar, STATUS, 0);
    assert!(shows(&bar, Screen::Battery));
    assert_eq!(actions(&mut bar, 0), []);
}

#[test]
fn plugging_in_a_charger_shows_a_note_for_a_while() {
    let mut bar = bar();
    bar.deck(on(Charge::Charging, 64), 1_000);
    let note = picture(&bar, 1_000);
    assert!(is_green(note.at(200, 10)), "green from the left");
    let after = picture(&bar, 1_000 + CHARGER_NOTE_MS);
    assert!(is_dark(after.at(200, 10)), "the keys again");
    assert!(is_green(after.at(1_990, 10)), "the battery stays green");

    // Starting on a charger is no news, and neither is going on charging.
    let mut bar = Bar::new(LENGTH);
    bar.deck(on(Charge::Charging, 64), 0);
    bar.deck(on(Charge::NearlyFull, 95), 0);
    assert!(is_dark(picture(&bar, 0).at(200, 10)));
}

#[test]
fn a_low_battery_asks_once() {
    let mut bar = bar();
    bar.deck(on(Charge::Discharging, 10), 0);
    assert!(is_alarming(&picture(&bar, 0)));
    tap(&mut bar, F1, 0);
    assert!(!is_alarming(&picture(&bar, 0)));
    bar.deck(on(Charge::Discharging, 9), 0);
    assert!(!is_alarming(&picture(&bar, 0)));
    // Charged and run down again, it asks again.
    bar.deck(on(Charge::Charging, 30), 0);
    bar.deck(on(Charge::Discharging, 10), 0);
    assert!(is_alarming(&picture(&bar, 0)));
}

#[test]
fn a_passkey_shows_how_many_digits_are_typed() {
    let mut bar = bar();
    bar.deck(State::START.deck, 0);
    let at_rest = picture(&bar, 0);
    let digits = |bar: &Bar| {
        let picture = picture(bar, 0);
        (0..6_u16)
            .filter(|digit| {
                picture.at(156 + 968 + 62 + 68 * digit + if *digit > 2 { 16 } else { 0 }, 30) == [255; 3]
            })
            .count()
    };
    let mut last = at_rest.clone();
    for typed in 0..=6 {
        bar.deck(pairing(Pairing::Passkey { typed }), 0);
        assert_eq!(digits(&bar), usize::from(typed));
        let shown = picture(&bar, 0);
        assert!(shown != last, "{typed} digits look different from one less");
        last = shown;
    }
    bar.deck(State::START.deck, 0);
    assert!(picture(&bar, 0) == at_rest, "the question is gone");
}

#[test]
fn cancel_gives_up_pairing_like_escape() {
    let mut bar = bar();
    bar.deck(pairing(Pairing::Passkey { typed: 2 }), 0);
    tap(&mut bar, 500, 0);
    assert_eq!(actions(&mut bar, 0), [], "the text is no button");
    tap(&mut bar, 1_700, 0);
    assert_eq!(actions(&mut bar, 0), [Action::Held(Some(Press::Key(Key::ESCAPE))), Action::Held(None)]);
}

#[test]
fn waiting_for_a_computer_keeps_the_bar_on() {
    let mut bar = bar();
    let hour = 3_600_000;
    assert_eq!(bar.light(hour), Light::Off);
    bar.deck(pairing(Pairing::Open(Host::Bluetooth)), hour);
    let bluetooth = picture(&bar, hour);
    assert!(matches!(bar.light(2 * hour), Light::On(_)));
    bar.deck(pairing(Pairing::Open(Host::Dongle)), hour);
    assert!(picture(&bar, hour) != bluetooth);
    // Afterwards there is time to see how it went.
    bar.deck(State::START.deck, 2 * hour);
    assert!(matches!(bar.light(2 * hour), Light::On(_)));
    assert_eq!(bar.light(3 * hour), Light::Off);
}

/// The deck while it pairs.
const fn pairing(pairing: Pairing) -> DeckState {
    DeckState { pairing: Some(pairing), ..State::START.deck }
}

#[test]
fn the_timer_runs_stops_and_says_when_it_is_over() {
    let mut bar = bar();
    bar.show(Screen::Timer);
    let fresh = picture(&bar, 0);
    tap(&mut bar, 230, 0);
    assert!(picture(&bar, 60_000) != fresh);
    tap(&mut bar, 230, 60_000);
    assert!(picture(&bar, 60_000) == picture(&bar, 100_000), "it stands");
    tap(&mut bar, 1_750, 100_000);
    assert!(picture(&bar, 100_000) == fresh, "it is reset");

    // Down to five minutes, and no further.
    for _ in 0..30 {
        tap(&mut bar, 1_480, 100_000);
    }
    tap(&mut bar, 230, 100_000);
    let end = 100_000 + 5 * 60_000;
    let mut glass = Glass::new(LENGTH);
    bar.draw(&mut glass, end - 1);
    assert!(!is_alarming(&glass));
    bar.draw(&mut glass, end);
    // The note moves in.
    bar.draw(&mut glass, end + 1_000);
    assert!(is_alarming(&glass), "the note");
    assert_eq!(bar.light(end + OFF_AFTER_MS), Light::On(160), "it stays on for the note");
    tap(&mut bar, 1_000, end);
    let mut five = self::bar();
    five.show(Screen::Timer);
    for _ in 0..4 {
        tap(&mut five, 1_480, 0);
    }
    bar.draw(&mut glass, end + 2_000);
    assert!(picture(&bar, end + 3_000) == picture(&five, 0));
    for _ in 0..60 {
        tap(&mut five, 1_610, 0);
    }
    assert!(picture(&five, 0) != picture(&bar, end));
}

#[test]
fn an_unused_bar_dims_and_turns_off_and_the_first_touch_only_wakes_it() {
    let mut bar = bar();
    assert_eq!(bar.light(DIM_AFTER_MS - 1), Light::On(160));
    assert_eq!(bar.light(DIM_AFTER_MS), Light::On(40));
    assert_eq!(bar.light(OFF_AFTER_MS), Light::Off);
    tap(&mut bar, F1, OFF_AFTER_MS);
    assert_eq!(actions(&mut bar, OFF_AFTER_MS), []);
    assert_eq!(bar.light(OFF_AFTER_MS), Light::On(160));
    tap(&mut bar, F1, OFF_AFTER_MS);
    assert_eq!(actions(&mut bar, OFF_AFTER_MS), pressed(Press::Key(Key::F1)));

    bar.keep_awake(2 * OFF_AFTER_MS);
    assert_eq!(bar.light(2 * OFF_AFTER_MS), Light::On(160));
    bar.updating(Some(3), 2 * OFF_AFTER_MS);
    assert_eq!(bar.light(9 * OFF_AFTER_MS), Light::On(160));
    bar.updating(None, 9 * OFF_AFTER_MS);
    assert_eq!(bar.light(10 * OFF_AFTER_MS), Light::Off);

    // A running timer stays in sight.
    bar.brightness(100);
    bar.show(Screen::Timer);
    tap(&mut bar, 230, 10 * OFF_AFTER_MS);
    tap(&mut bar, 230, 10 * OFF_AFTER_MS);
    assert_eq!(bar.light(11 * OFF_AFTER_MS), Light::On(25));
}

#[test]
fn layers_and_caps_lock_show_at_the_right_end() {
    let shown = |layer, caps_lock| {
        let mut bar = bar();
        bar.deck(DeckState { layer, caps_lock, ..on(Charge::Discharging, 64) }, 0);
        picture(&bar, 0)
    };
    let is_lit = |sign: &Glass| is_white(sign.at(2_100, 10));
    assert!(!is_lit(&shown(Layer::Base, false)));
    let signs = [shown(Layer::Numbers, false), shown(Layer::Navigation, false), shown(Layer::Base, true)];
    assert!(signs.iter().all(is_lit));
    assert!(signs[0] != signs[1] && signs[1] != signs[2] && signs[0] != signs[2]);
}

#[test]
fn fn_brings_up_the_function_row_from_everywhere_but_not_over_a_question() {
    let deck = DeckState { layer: Layer::Fn, media_row: true, ..on(Charge::Discharging, 5) };
    let mut bar = bar();
    bar.deck(deck, 0);
    let row = picture(&bar, 0);
    assert!(!is_alarming(&row), "keys, and not the low battery");
    for screen in SCREENS {
        bar.show(screen);
        assert!(picture(&bar, 0) == row, "{screen:?}");
    }
    bar.deck(DeckState { pairing: Some(Pairing::Open(Host::Bluetooth)), ..deck }, 0);
    assert!(picture(&bar, 0) != row);
}

#[test]
fn only_what_changed_is_drawn() {
    let mut bar = bar();
    let mut glass = Glass::new(LENGTH);
    assert_eq!(bar.draw(&mut glass, 0), Some(0..LENGTH));
    assert_eq!(bar.draw(&mut glass, 0), None);
    bar.deck(on(Charge::Discharging, 63), 0);
    assert_eq!(bar.draw(&mut glass, 0), Some(1_964..LENGTH));
    // The lens with its shadow.
    finger(&mut bar, Phase::Down, F1, 0);
    assert_eq!(bar.draw(&mut glass, 0), Some(142..298));
    // The menu's glass instead of the keys', and nothing of Escape and the battery.
    let mut bar = self::bar();
    bar.draw(&mut glass, 0);
    bar.show(Screen::Menu);
    assert_eq!(bar.draw(&mut glass, 0), Some(156..1_956));
}

/// Draws every 10 ms until nothing changes any more, and says how long that took.
fn settle(bar: &mut Bar, glass: &mut Glass, from: u64) -> u64 {
    let last = (0..200).filter(|step| bar.draw(glass, from + 10 * step).is_some()).last();
    last.map_or(0, |step| 10 * step)
}

#[test]
fn a_lens_grows_under_the_finger_moves_with_it_and_goes_away() {
    let mut bar = bar();
    let mut glass = Glass::new(LENGTH);
    settle(&mut bar, &mut glass, 0);
    let at_rest = glass.clone();

    finger(&mut bar, Phase::Down, F1, 2_000);
    let time = settle(&mut bar, &mut glass, 2_000);
    assert!((100..=400).contains(&time), "it is there after {time} ms");
    let differs = |glass: &Glass, part: Range<u16>| glass.columns(part.clone()) != at_rest.columns(part);
    assert!(differs(&glass, 156..284), "it is on F1");
    assert!(!differs(&glass, 298..LENGTH), "and nowhere else");
    // It is higher than the glass under it.
    assert!(is_dark(at_rest.at(F1, 0)) && glass.at(F1, 0) > at_rest.at(F1, 0));

    // To another key without a jump: it is between them first.
    finger(&mut bar, Phase::Down, F3, 4_000);
    bar.draw(&mut glass, 4_030);
    assert!(differs(&glass, 300..420));
    settle(&mut bar, &mut glass, 4_040);
    assert!(!differs(&glass, 156..412) && differs(&glass, 428..556));

    finger(&mut bar, Phase::Up, F3, 6_000);
    settle(&mut bar, &mut glass, 6_000);
    assert!(glass == at_rest);
}

#[test]
fn a_knob_goes_with_the_finger_and_rests_in_the_middle_without_a_level() {
    // The volume, whose level only the computer knows, and the deck's own light.
    for (screen, start, end, returns) in
        [(Screen::Media, 844, 1_304, true), (Screen::Deck, 908, 1_348, false)]
    {
        let mut bar = bar();
        bar.show(screen);
        let mut glass = Glass::new(LENGTH);
        settle(&mut bar, &mut glass, 0);
        let knob = |glass: &Glass| {
            let lit = |x: &u16| (12..18).all(|y| is_white(glass.at(*x, y)));
            // Not the icons at the ends.
            let knob: Vec<_> = (start + 60..end - 60).filter(lit).collect();
            (!knob.is_empty()).then(|| knob[knob.len() / 2])
        };
        let at_rest = glass.clone();
        let place = knob(&at_rest).expect("there is a knob");

        finger(&mut bar, Phase::Down, end - 120, 2_000);
        settle(&mut bar, &mut glass, 2_000);
        assert_eq!(knob(&glass), None, "the lens is there instead");
        finger(&mut bar, Phase::Up, end - 120, 4_000);
        settle(&mut bar, &mut glass, 4_000);
        if returns {
            assert!(place.abs_diff(u16::midpoint(start, end)) <= 1, "{place}");
            assert!(glass == at_rest);
        } else {
            let place = knob(&glass).expect("the knob is back");
            assert!(place.abs_diff(end - 120) <= 1, "{place}");
        }
    }
}

#[test]
fn a_new_screen_moves_in_within_300_ms() {
    let mut bar = bar();
    let mut glass = Glass::new(LENGTH);
    bar.draw(&mut glass, 0);
    bar.show(Screen::Media);
    let steps: Vec<_> = (0..100).filter(|step| bar.draw(&mut glass, 10 * step).is_some()).collect();
    assert_eq!(steps, [0, 5, 10, 15, 20, 25], "no more steps than the display can show");
    let mut there = self::bar();
    there.show(Screen::Media);
    assert!(glass == picture(&there, 0));

    // Turning back halfway starts from where the glass is.
    bar.show(Screen::Keys);
    bar.draw(&mut glass, 1_000);
    bar.show(Screen::Menu);
    settle(&mut bar, &mut glass, 1_070);
    there.show(Screen::Menu);
    assert!(glass == picture(&there, 0));
}

#[test]
fn every_battery_state_and_no_battery_can_be_shown() {
    let mut pictures = Vec::new();
    let states = CHARGES.map(|charge| Some(battery(charge, 50)));
    let unknown = CHARGES
        .map(|charge| Some(Battery { percent: None, minutes: None, current_ma: 0, ..battery(charge, 0) }));
    for battery in states.into_iter().chain(unknown).chain([None]) {
        let mut bar = bar();
        bar.show(Screen::Battery);
        bar.deck(DeckState { battery, ..on(Charge::Discharging, 50) }, 0);
        // First with the note about the charger, then without.
        for now in [0, CHARGER_NOTE_MS] {
            assert!(!picture(&bar, now).pixels.contains(&[1, 2, 3]));
        }
        let picture = picture(&bar, CHARGER_NOTE_MS);
        assert!(!pictures.contains(&picture), "{battery:?} looks like another");
        pictures.push(picture);
    }
}

fn any_deck() -> impl Strategy<Value = DeckState> {
    let pairing = prop_oneof![
        prop::sample::select(Host::ALL.to_vec()).prop_map(Pairing::Open),
        any::<u8>().prop_map(|typed| Pairing::Passkey { typed }),
    ];
    let battery =
        (prop::option::of(0..=100_u8), 0..CHARGES.len(), any::<(u16, i16, u16)>(), any::<Option<u16>>())
            .prop_map(|(percent, charge, (voltage_mv, current_ma, input_mv), minutes)| Battery {
                percent,
                charge: CHARGES[charge],
                voltage_mv,
                current_ma,
                input_mv,
                minutes,
            });
    (
        any::<(bool, bool, bool, bool, u8)>(),
        prop::option::of(battery),
        prop::option::of(0..Host::ALL.len()),
        prop::option::weighted(0.2, pairing),
    )
        .prop_map(|((escape, with_fn, media_row, caps_lock, key_light), battery, host, pairing)| {
            DeckState {
                pairing,
                model: if escape { Model::A1990 } else { Model::A2141 },
                layer: if with_fn { Layer::Fn } else { Layer::Base },
                media_row,
                caps_lock,
                key_light,
                battery,
                host: host.map(|host| Host::ALL[host]),
                ..State::START.deck
            }
        })
}

#[derive(Clone, Debug)]
enum Event {
    Deck(DeckState),
    Show(usize),
    Updating(Option<u8>),
    Touch(Contact),
    Wait(u64),
}

fn any_event() -> impl Strategy<Value = Event> {
    let phase = prop::sample::select(vec![Phase::Down, Phase::Move, Phase::Up, Phase::Cancel]);
    let touch = (0..3_u8, any::<u16>(), 0..LENGTH + 50, phase);
    prop_oneof![
        2 => any_deck().prop_map(Event::Deck),
        2 => (0..SCREENS.len()).prop_map(Event::Show),
        1 => any::<Option<u8>>().prop_map(Event::Updating),
        8 => touch.prop_map(|(id, far, near, phase)| {
            Event::Touch(Contact { id, x: if far > 65_000 { far } else { near }, y: 0, phase })
        }),
        1 => (0..100_000_u64).prop_map(Event::Wait),
        // In the middle of a movement.
        3 => (0..300_u64).prop_map(Event::Wait),
    ]
}

proptest! {
    // Each case draws whole pictures.
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever happens: drawing only the changes gives the same picture as drawing it all, nothing is drawn
    /// outside the part reported, and once every finger is gone nothing stays held.
    #[test]
    fn any_story_leaves_a_whole_picture_and_nothing_held(events in prop::collection::vec(any_event(), 1..25)) {
        let mut bar = Bar::new(LENGTH);
        let mut glass = Glass::new(LENGTH);
        let mut now = 0;
        let mut held = None;
        for event in events {
            match event {
                Event::Deck(deck) => bar.deck(deck, now),
                Event::Show(screen) => bar.show(SCREENS[screen]),
                Event::Updating(percent) => bar.updating(percent, now),
                Event::Touch(contact) => bar.touch(contact, now),
                Event::Wait(time) => now += time,
            }
            while let Some(action) = bar.next_action(now) {
                if let Action::Held(press) = action {
                    prop_assert!(press.is_none() || held.is_none(), "one press before the last one ended");
                    held = press;
                }
            }
            let before = glass.clone();
            let part = bar.draw(&mut glass, now).unwrap_or(0..0);
            prop_assert!(glass.columns(0..part.start) == before.columns(0..part.start));
            prop_assert!(glass.columns(part.end..LENGTH) == before.columns(part.end..LENGTH));
            prop_assert!(glass == picture(&bar, now));
        }
        for id in 0..3 {
            bar.touch(Contact { id, x: 0, y: 0, phase: Phase::Cancel }, now);
        }
        for action in actions(&mut bar, now) {
            if let Action::Held(press) = action {
                held = press;
            }
        }
        prop_assert_eq!(held, None);
    }
}

/// The bar draws on the display's own frame.
#[test]
fn the_display_shows_the_bar() {
    let shape = Shape::of(Model::A2141);
    let mut frame = Box::new(Frame::new());
    frame.start(shape);
    let mut bar = Bar::new(shape.length);
    assert_eq!(bar.draw(&mut *frame, 0), Some(0..shape.length));
    let lit = (0..shape.length).flat_map(|x| (0..HEIGHT).map(move |y| (x, y)));
    assert!(lit.filter_map(|(x, y)| frame.get(x, y)).any(|colour| colour != [0; 3]));
}
