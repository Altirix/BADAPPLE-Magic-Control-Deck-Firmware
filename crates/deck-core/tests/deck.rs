//! Stories played through the middle of the deck.

use deck_core::{
    applespi::{Finger, Touches},
    battery::Load,
    bq25792::{Cells, ChargeState, Measurements, Status},
    deck::{Battery, Charge, Deck, Effect, Host, Input},
    keyboard::{
        Key, KeySet,
        hid::{KeyboardReport, MediaKey, PointerReport},
        keymap::{Command, Layer},
        layers::{TAP_LENGTH, TAP_WITHIN},
    },
    link::{DeckState, Press, ToTouchBar},
    outbox::{Outbox, Report},
    power::{battery, estimate_percent},
    selftest::Model,
    settings::Settings,
};
use proptest::prelude::*;

const A: Key = Key(0x04);
const NOTHING: Report = Report::Keyboard(KeyboardReport { modifiers: 0, keys: [0; 6] });

fn play(deck: &mut Deck, input: Input) -> Vec<Effect> {
    let mut effects = Vec::new();
    deck.handle(0, input, &mut |effect| effects.push(effect));
    effects
}

fn keys(held: &[Key]) -> Input {
    Input::Keys(held.iter().copied().collect())
}

fn with_fn(held: &[Key]) -> Input {
    let mut set: KeySet = held.iter().copied().collect();
    set.fn_held = true;
    Input::Keys(set)
}

const fn typed(code: u8) -> Report {
    Report::Keyboard(KeyboardReport { modifiers: 0, keys: [code, 0, 0, 0, 0, 0] })
}

fn click(clicked: bool) -> Input {
    let mut touches = Touches { clicked, ..Touches::default() };
    assert!(touches.fingers.push(Finger::default()).is_ok());
    Input::Touches(touches)
}

/// Three fingers at a height of `y`, which is in trackpad units.
fn three_fingers(y: i16) -> Input {
    let fingers = [-2_000, 0, 2_000].map(|x| Finger { x, y, size: 500, pressure: 50 });
    Input::Touches(Touches { clicked: false, fingers: fingers.into_iter().collect() })
}

/// Lets time pass until the deck has nothing left to do.
fn rest(deck: &mut Deck, mut now: u64) -> Vec<Effect> {
    let mut effects = Vec::new();
    while let Some(at) = deck.next_tick() {
        assert!(now < 100_000, "the deck must come to rest");
        now = at.max(now).saturating_add(1);
        deck.handle(now, Input::Tick, &mut |effect| effects.push(effect));
    }
    effects
}

fn told(effects: &[Effect]) -> Vec<(Host, Report)> {
    effects
        .iter()
        .filter_map(
            |effect| if let Effect::Tell(host, report) = effect { Some((*host, *report)) } else { None },
        )
        .collect()
}

fn on(hosts: &[Host]) -> Deck {
    let mut deck = Deck::new(Settings::default());
    for host in hosts {
        play(&mut deck, Input::Connected(*host, true));
    }
    deck
}

#[test]
fn keys_go_to_the_computer_in_use_and_only_when_they_change() {
    let mut deck = on(&[Host::Usb]);
    assert_eq!(play(&mut deck, keys(&[A])), [Effect::Tell(Host::Usb, typed(4))]);
    assert_eq!(play(&mut deck, keys(&[A])), []);
    assert_eq!(play(&mut deck, keys(&[])), [Effect::Tell(Host::Usb, NOTHING)]);
}

#[test]
fn without_a_computer_nothing_is_sent_and_nothing_is_kept_for_later() {
    let mut deck = on(&[]);
    assert_eq!(play(&mut deck, keys(&[A])), []);
    assert_eq!(play(&mut deck, keys(&[])), []);
    assert_eq!(play(&mut deck, Input::Connected(Host::Usb, true)), []);
}

#[test]
fn the_cable_wins_then_the_dongle_then_bluetooth() {
    let mut deck = on(&[Host::Bluetooth, Host::Dongle]);
    assert_eq!(deck.host(), Some(Host::Dongle));
    play(&mut deck, Input::Connected(Host::Usb, true));
    assert_eq!(deck.host(), Some(Host::Usb));
    play(&mut deck, Input::Connected(Host::Usb, false));
    assert_eq!(deck.host(), Some(Host::Dongle));
}

#[test]
fn a_change_of_computer_lets_go_on_the_old_one_and_types_nothing_on_the_new_one() {
    let mut deck = on(&[Host::Dongle]);
    play(&mut deck, click(true));
    play(&mut deck, keys(&[A]));
    let effects = told(&play(&mut deck, Input::Connected(Host::Usb, true)));
    let released = [NOTHING, Report::Media(None), Report::Pointer(PointerReport::default())];
    assert_eq!(effects, released.map(|report| (Host::Dongle, report)));
    // Still held from before, so another key with it does not type either.
    assert_eq!(told(&play(&mut deck, keys(&[A, Key(5)]))), []);
    assert_eq!(told(&play(&mut deck, keys(&[]))), []);
    assert_eq!(told(&play(&mut deck, keys(&[A]))), [(Host::Usb, typed(4))]);
}

#[test]
fn nothing_is_sent_to_a_computer_that_is_gone() {
    let mut deck = on(&[Host::Usb, Host::Bluetooth]);
    play(&mut deck, keys(&[A]));
    assert_eq!(play(&mut deck, Input::Connected(Host::Usb, false)), []);
    assert_eq!(deck.host(), Some(Host::Bluetooth));
}

#[test]
fn fn_and_a_number_pick_the_computer_and_it_is_remembered() {
    let mut deck = on(&Host::ALL);
    let effects = play(&mut deck, with_fn(&[Key(0x20)]));
    assert_eq!(deck.host(), Some(Host::Bluetooth));
    let saved = Settings { preferred_host: Some(Host::Bluetooth), ..Settings::default() };
    assert!(effects.contains(&Effect::Save(saved)));
    // Held, it does not run again.
    assert_eq!(play(&mut deck, with_fn(&[Key(0x20), A])), []);
    play(&mut deck, keys(&[]));
    play(&mut deck, with_fn(&[Key(0x1F)]));
    assert_eq!(deck.host(), Some(Host::Dongle));
    play(&mut deck, keys(&[]));
    play(&mut deck, with_fn(&[Key(0x1E)]));
    assert_eq!(deck.host(), Some(Host::Usb));
    play(&mut deck, keys(&[]));
    play(&mut deck, with_fn(&[Key(0x20)]));
    play(&mut deck, keys(&[]));
    play(&mut deck, with_fn(&[Key(0x27)]));
    assert_eq!((deck.host(), deck.settings()), (Some(Host::Usb), Settings::default()));
}

#[test]
fn a_computer_picked_but_away_does_not_leave_the_deck_mute() {
    let mut deck = on(&[Host::Usb]);
    play(&mut deck, with_fn(&[Key(0x20)]));
    assert_eq!(deck.host(), Some(Host::Usb));
    play(&mut deck, keys(&[]));
    play(&mut deck, Input::Connected(Host::Bluetooth, true));
    assert_eq!(deck.host(), Some(Host::Bluetooth));
}

#[test]
fn the_keyboard_light_steps_up_and_down_and_stops_at_the_ends() {
    let mut deck = on(&[Host::Usb]);
    let mut levels = Vec::new();
    for key in [0x3F; 5].into_iter().chain([0x3E; 8]) {
        for effect in play(&mut deck, with_fn(&[Key(key)])) {
            if let Effect::KeyLight(level) = effect {
                levels.push(level);
            }
        }
        play(&mut deck, with_fn(&[]));
    }
    assert_eq!(levels, [144, 200, 255, 200, 144, 96, 56, 32, 0]);
}

#[test]
fn a_held_light_key_repeats_until_it_is_let_go() {
    let mut deck = on(&[Host::Usb]);
    let mut lights = Vec::new();
    let mut at = |deck: &mut Deck, now, input| {
        deck.handle(now, input, &mut |effect| {
            if let Effect::KeyLight(level) = effect {
                lights.push((now, level));
            }
        });
        deck.next_tick()
    };
    assert_eq!(at(&mut deck, 1_000, with_fn(&[Key(0x3F)])), Some(1_500));
    assert_eq!(at(&mut deck, 1_499, Input::Tick), Some(1_500));
    assert_eq!(at(&mut deck, 1_500, Input::Tick), Some(1_700));
    assert_eq!(at(&mut deck, 1_700, Input::Tick), Some(1_900));
    assert_eq!(at(&mut deck, 1_800, keys(&[])), None);
    at(&mut deck, 1_900, Input::Tick);
    // Picking a computer does not repeat.
    assert_eq!(at(&mut deck, 2_000, with_fn(&[Key(0x1E)])), None);
    assert_eq!(lights, [(1_000, 144), (1_500, 200), (1_700, 255)]);
}

#[test]
fn a_tap_of_caps_lock_ends_by_itself() {
    let mut deck = on(&[Host::Usb]);
    let mut at = |now, input| {
        let mut effects = Vec::new();
        deck.handle(now, input, &mut |effect| effects.push(effect));
        (told(&effects), deck.next_tick())
    };
    assert_eq!(at(0, keys(&[Key::CAPS_LOCK])), (vec![], None));
    let end = TAP_WITHIN + TAP_LENGTH;
    assert_eq!(at(TAP_WITHIN, keys(&[])), (vec![(Host::Usb, typed(0x39))], Some(end)));
    assert_eq!(at(end, Input::Tick), (vec![(Host::Usb, NOTHING)], None));
}

#[test]
fn a_tap_of_caps_lock_does_not_follow_to_another_computer() {
    let mut deck = on(&[Host::Dongle]);
    play(&mut deck, keys(&[Key::CAPS_LOCK]));
    play(&mut deck, Input::Connected(Host::Usb, true));
    assert_eq!(told(&play(&mut deck, keys(&[]))), []);
    assert_eq!(deck.next_tick(), None);
}

#[test]
fn the_touch_bar_sends_media_keys_shortcuts_and_commands() {
    let mut deck = on(&[Host::Usb]);
    let press = |press| Input::TouchBar(Some(press));
    let mute = Some(MediaKey::Mute);
    assert_eq!(
        told(&play(&mut deck, press(Press::Media(MediaKey::Mute)))),
        [(Host::Usb, Report::Media(mute))]
    );
    // Ctrl+Shift+A, held with the keyboard's own B.
    play(&mut deck, Input::TouchBar(None));
    play(&mut deck, keys(&[Key(5)]));
    let shortcut = play(&mut deck, press(Press::Shortcut { modifiers: 3, key: A }));
    let expected = KeyboardReport { modifiers: 3, keys: [4, 5, 0, 0, 0, 0] };
    assert_eq!(told(&shortcut), [(Host::Usb, Report::Keyboard(expected))]);
    let light = Settings { key_light: 9, ..Settings::default() };
    let effects = play(&mut deck, Input::Command(Command::Light(9)));
    assert!(effects.starts_with(&[Effect::KeyLight(9), Effect::Save(light)]));
}

#[test]
fn the_caps_lock_light_follows_the_computer_in_use() {
    let mut deck = on(&[Host::Usb, Host::Bluetooth]);
    assert_eq!(play(&mut deck, Input::CapsLock(Host::Bluetooth, true)), []);
    assert_eq!(play(&mut deck, Input::Connected(Host::Usb, false)), [Effect::CapsLight(true)]);
    assert_eq!(play(&mut deck, Input::Connected(Host::Bluetooth, false)), [Effect::CapsLight(false)]);
}

#[test]
fn the_touch_bar_hears_everything_it_shows() {
    let state = |effects: &[Effect]| {
        effects.iter().find_map(|effect| {
            if let Effect::TouchBar(ToTouchBar::State(state)) = effect { Some(*state) } else { None }
        })
    };
    let mut deck = on(&[Host::Usb]);
    let mut expected = DeckState {
        model: Model::A1990,
        layer: Layer::Base,
        media_row: false,
        caps_lock: false,
        modifiers: 0,
        key_light: 96,
        battery: None,
        host: Some(Host::Usb),
        connected: deck.connected(),
    };
    let effects = play(&mut deck, Input::Ready(Model::A1990));
    assert_eq!((state(&effects), effects.contains(&Effect::KeyLight(96))), (Some(expected), true));

    expected.media_row = true;
    expected.layer = Layer::Fn;
    assert_eq!(state(&play(&mut deck, with_fn(&[]))), Some(expected));
    expected.media_row = false;
    expected.layer = Layer::Navigation;
    assert_eq!(state(&play(&mut deck, keys(&[Key::CAPS_LOCK]))), Some(expected));
    play(&mut deck, keys(&[Key::CAPS_LOCK, Key::TAB]));
    expected.layer = Layer::Numbers;
    assert_eq!(state(&play(&mut deck, keys(&[]))), Some(expected));
    play(&mut deck, keys(&[Key::CAPS_LOCK, Key::TAB]));
    expected.layer = Layer::Base;
    assert_eq!(state(&play(&mut deck, keys(&[]))), Some(expected));
    expected.modifiers = 2;
    assert_eq!(state(&play(&mut deck, keys(&[Key::LEFT_SHIFT]))), Some(expected));
    expected.battery = Some(Battery {
        percent: Some(50),
        charge: Charge::Charging,
        voltage_mv: 0,
        current_ma: 0,
        input_mv: 0,
        minutes: None,
    });
    assert_eq!(state(&play(&mut deck, Input::Battery(expected.battery))), Some(expected));
    assert_eq!(play(&mut deck, Input::Battery(expected.battery)), []);

    // After its restart it hears it all again.
    let effects = play(&mut deck, Input::TouchBarStarted);
    assert_eq!(
        (state(&effects), effects[0]),
        (Some(expected), Effect::TouchBar(ToTouchBar::Brightness(160)))
    );
}

#[test]
fn touch_bar_keys_work_with_the_keyboard() {
    let mut deck = on(&[Host::Usb]);
    let f1 = Input::TouchBar(Some(Press::Key(Key::F1)));
    assert_eq!(told(&play(&mut deck, f1.clone())), [(Host::Usb, typed(0x3A))]);
    // A restart of the bar lets go.
    assert_eq!(told(&play(&mut deck, Input::TouchBarStarted)), [(Host::Usb, NOTHING)]);
    play(&mut deck, with_fn(&[]));
    assert_eq!(told(&play(&mut deck, f1)), [(Host::Usb, Report::Media(Some(MediaKey::BrightnessDown)))]);
}

#[test]
fn battery_readings_are_put_in_plain_words() {
    let now = Measurements { vbus_mv: 19_960, vbat_mv: 11_449, vsys_mv: 11_500, ibat_ma: 1_234 };
    let status = |vbus_present, charge| Status {
        vbus_present,
        power_good: true,
        watchdog_expired: false,
        timer_expired: false,
        charge,
        faults_0: 0,
        faults_1: 0,
    };
    let charging = battery(Cells::Three, now, status(true, ChargeState::Charging), None, None);
    let expected = Battery {
        percent: Some(54),
        charge: Charge::Charging,
        voltage_mv: 11_400,
        current_ma: 1_200,
        input_mv: 20_000,
        minutes: None,
    };
    assert_eq!(charging, expected);
    let cases = [
        (true, ChargeState::Finishing, Charge::NearlyFull),
        (true, ChargeState::Done, Charge::Full),
        (true, ChargeState::Idle, Charge::Paused),
        (false, ChargeState::Idle, Charge::Discharging),
    ];
    for (input, state, charge) in cases {
        assert_eq!(battery(Cells::Three, now, status(input, state), None, None).charge, charge);
    }
}

#[test]
fn the_charge_estimate_never_falls_as_the_voltage_rises() {
    let mut last = 0;
    for mv in 0..5_000 {
        let percent = estimate_percent(Cells::One, mv);
        assert!((last..=100).contains(&percent));
        last = percent;
    }
    assert_eq!([3_450, 3_600, 4_180].map(|mv| estimate_percent(Cells::One, mv)), [0, 10, 100]);
}

#[test]
fn a_swipe_presses_a_shortcut_and_lets_go() {
    let mut deck = on(&[Host::Usb]);
    let mut effects = Vec::new();
    for y in [0, 700, 1_400, 2_100] {
        effects.extend(play(&mut deck, three_fingers(y)));
    }
    effects.extend(play(&mut deck, Input::Touches(Touches::default())));
    effects.extend(rest(&mut deck, 0));
    let shortcut = Report::Keyboard(KeyboardReport { modifiers: 8, keys: [0x2B, 0, 0, 0, 0, 0] });
    assert_eq!(told(&effects), [(Host::Usb, shortcut), (Host::Usb, NOTHING)]);
    assert!(effects.iter().any(|effect| matches!(effect, Effect::Tap(pulse) if !pulse.full)), "it is felt");
}

#[test]
fn clicks_are_felt_and_gentler_on_a_weak_battery() {
    let mut deck = on(&[Host::Usb]);
    let press = |deck: &mut Deck| {
        let effects = play(deck, click(true));
        play(deck, click(false));
        effects
            .iter()
            .find_map(|effect| if let Effect::Tap(pulse) = effect { Some(pulse.strength) } else { None })
    };
    let full = Settings::default().haptics.strength;
    assert_eq!(press(&mut deck), Some(full));
    play(&mut deck, Input::Load(Load::Reduced));
    assert_eq!(press(&mut deck), Some(full / 2));
    play(&mut deck, Input::Load(Load::Minimal));
    assert_eq!(press(&mut deck), None);
    play(&mut deck, Input::Load(Load::Normal));
    assert_eq!(press(&mut deck), Some(full));
}

#[test]
fn the_click_is_set_with_fn_and_two_fingers_and_remembered() {
    let mut deck = on(&[]);
    play(&mut deck, with_fn(&[]));
    for y in [0, 400, 800, 1_200] {
        let fingers = [-1_000, 1_000].map(|x| Finger { x, y, size: 500, pressure: 50 });
        let touches = Touches { clicked: false, fingers: fingers.into_iter().collect() };
        play(&mut deck, Input::Touches(touches));
    }
    let effects = play(&mut deck, Input::Touches(Touches::default()));
    assert!(deck.settings().haptics.strength > Settings::default().haptics.strength);
    assert!(effects.contains(&Effect::Save(deck.settings())));
}

fn any_input() -> impl Strategy<Value = Input> {
    let host = || proptest::sample::select(Host::ALL.to_vec());
    let key =
        proptest::sample::select(vec![0x04, 0x05, 0x1E, 0x1F, 0x20, 0x27, 0x3A, 0x39, 0x3E, 0x3F, 0xE1]);
    prop_oneof![
        (proptest::collection::vec(key, 0..3), any::<bool>()).prop_map(|(codes, fn_held)| {
            let mut set: KeySet = codes.into_iter().map(Key).collect();
            set.fn_held = fn_held;
            Input::Keys(set)
        }),
        (host(), any::<bool>()).prop_map(|(host, on)| Input::Connected(host, on)),
        any::<bool>().prop_map(click),
        any::<i16>().prop_map(three_fingers),
        Just(Input::Touches(Touches::default())),
        Just(Input::Tick),
        any::<bool>().prop_map(|held| Input::TouchBar(held.then_some(Press::Key(Key::F1)))),
    ]
}

proptest! {
    /// Whatever happens, a computer that is still there never keeps a key or button down once everything is let go.
    #[test]
    fn no_key_ever_sticks(story in proptest::collection::vec(any_input(), 0..60)) {
        let mut deck = Deck::new(Settings::default());
        let mut connected = Vec::new();
        let mut held: Vec<(Host, Report)> = Vec::new();
        let let_go =
            [Input::TouchBar(None), keys(&[]), click(false), Input::Touches(Touches::default())];
        // Time for the gestures and the layers to finish.
        let ticks = core::iter::repeat_n(Input::Tick, 60);
        for (step, input) in story.into_iter().chain(let_go).chain(ticks).enumerate() {
            let now = u64::try_from(step).unwrap().saturating_mul(50);
            if let Input::Connected(host, on) = input {
                connected.retain(|other| *other != host);
                if on {
                    connected.push(host);
                } else {
                    held.retain(|(other, _)| *other != host);
                }
            }
            let mut effects = Vec::new();
            deck.handle(now, input, &mut |effect| effects.push(effect));
            for (host, report) in told(&effects) {
                prop_assert!(connected.contains(&host), "told a computer that is not there");
                held.retain(|(other, old)| (*other, core::mem::discriminant(old)) != (host, core::mem::discriminant(&report)));
                let idle = match report {
                    Report::Keyboard(report) => report == KeyboardReport::default(),
                    Report::Media(key) => key.is_none(),
                    Report::Pointer(report) => report.buttons == 0,
                };
                if !idle {
                    held.push((host, report));
                }
            }
        }
        prop_assert!(held.is_empty(), "still down: {held:?}");
    }
}

#[test]
fn the_outbox_takes_any_report() {
    let mut outbox = Outbox::new();
    for report in [typed(4), Report::Media(None), Report::Pointer(PointerReport::default())] {
        outbox.post(report);
        assert_eq!(outbox.take(), Some(report));
    }
}

#[test]
fn the_lights_follow_what_the_battery_allows() {
    let settings = Settings { key_light: 96, touch_bar_brightness: 160, ..Settings::default() };
    let mut deck = Deck::new(settings);
    let mut lights = |load| play(&mut deck, Input::Load(load));
    let shine = |keys, bar| vec![Effect::KeyLight(keys), Effect::TouchBar(ToTouchBar::Brightness(bar))];
    assert_eq!(lights(Load::Normal), []);
    assert_eq!(lights(Load::Reduced), shine(32, 80));
    assert_eq!(lights(Load::Reduced), []);
    assert_eq!(lights(Load::Minimal), shine(0, 24));
    // The user's own setting is kept, but waits. So does a Touch Bar that starts now.
    assert_eq!(
        play(&mut deck, Input::Command(Command::Light(200))),
        [Effect::KeyLight(0), Effect::Save(Settings { key_light: 200, ..settings })]
    );
    assert_eq!(play(&mut deck, Input::TouchBarStarted), [Effect::TouchBar(ToTouchBar::Brightness(24))]);
    assert_eq!(deck.load(), Load::Minimal);
    assert_eq!(play(&mut deck, Input::Load(Load::Normal)), shine(200, 160));
}
