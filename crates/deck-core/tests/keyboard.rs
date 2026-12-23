//! From the A2141's switches to HID reports.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test helpers may panic: that fails the test"
)]

use std::{cell::RefCell, rc::Rc};

use deck_core::{
    keyboard::{
        Key, KeySet,
        debounce::Debouncer,
        hid::{
            KEYBOARD_DESCRIPTOR, KEYBOARD_ID, KeyboardReport, MediaKey, POINTER_AND_MEDIA_DESCRIPTOR,
            PointerReport, REPORT_MAP,
        },
        keymap::{Layer, Options, Output, action},
        layers::{Layers, TAP_LENGTH, TAP_WITHIN},
        matrix::{A2141_LAYOUT, COLUMNS, Contacts, EXPANDER_A, EXPANDER_B, Layout, Matrix, Position, ROWS},
    },
    selftest::{Model, Outcome, PowerBus, Reason, check_matrix},
};
use deck_sim::{Bus, BusError, Keyboard, Memory};
use embassy_futures::block_on;
use proptest::{collection::btree_set, prelude::*};

const A: Key = Key(0x04);

fn keyboard() -> (Bus, Rc<RefCell<Keyboard>>, Matrix<Bus>) {
    let bus = Bus::new();
    let (keyboard, first, second) = Keyboard::new();
    bus.add(EXPANDER_A, first);
    bus.add(EXPANDER_B, second);
    let mut matrix = Matrix::new(bus.clone(), bus.clone());
    block_on(matrix.init()).unwrap();
    (bus, keyboard, matrix)
}

fn held(keys: &[Key]) -> KeySet {
    keys.iter().copied().collect()
}

/// What the keys give when they are pressed together out of nothing.
fn resolve(held: &KeySet, options: Options) -> Output {
    Layers::new().update(held, options, 0)
}

#[test]
fn every_crossing_reads_as_itself() {
    let (_bus, keyboard, mut matrix) = keyboard();
    assert_eq!(block_on(matrix.scan()), Ok(Contacts::OPEN));
    for y in 0..8 {
        for x in 0..13 {
            keyboard.borrow_mut().press(y, x);
            let contacts = block_on(matrix.scan()).unwrap();
            assert_eq!(contacts.closed().collect::<Vec<_>>(), [(usize::from(y), usize::from(x))]);
            assert_eq!(contacts.modifiers, 0);
            keyboard.borrow_mut().release(y, x);
        }
    }
}

#[test]
fn the_three_direct_keys_read_high_when_pressed() {
    for (index, key) in [(0, Key::RIGHT_SHIFT), (1, Key::LEFT_ALT), (2, Key::LEFT_CTRL)] {
        let (_bus, keyboard, mut matrix) = keyboard();
        keyboard.borrow_mut().press_modifier(index);
        let contacts = block_on(matrix.scan()).unwrap();
        assert_eq!(contacts.keys(&A2141_LAYOUT), held(&[key]));
    }
}

#[test]
fn a_ghost_is_flagged() {
    let (_bus, keyboard, mut matrix) = keyboard();
    for (y, x) in [(1, 2), (1, 7), (5, 2)] {
        keyboard.borrow_mut().press(y, x);
    }
    let contacts = block_on(matrix.scan()).unwrap();
    assert_eq!(contacts.closed().count(), 4, "the fourth corner closes by itself");
    assert!(contacts.is_ambiguous());
}

proptest! {
    #[test]
    fn a_scan_finds_every_key_pressed(pressed in btree_set((0_u8..8, 0_u8..13), 0..8)) {
        let (_bus, keyboard, mut matrix) = keyboard();
        for (y, x) in &pressed {
            keyboard.borrow_mut().press(*y, *x);
        }
        let contacts = block_on(matrix.scan()).unwrap();
        let expected: Vec<_> = pressed.iter().map(|(y, x)| (usize::from(*y), usize::from(*x))).collect();
        for crossing in &expected {
            prop_assert!(contacts.closed().any(|closed| closed == *crossing));
        }
        if !contacts.is_ambiguous() {
            prop_assert_eq!(contacts.closed().collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn the_key_set_holds_what_was_put_in(codes in btree_set(1_u8..=255, 0..40)) {
        let set: KeySet = codes.iter().copied().map(Key).collect();
        prop_assert_eq!(set.iter().map(|Key(code)| code).collect::<Vec<_>>(), codes.into_iter().collect::<Vec<_>>());
    }

    #[test]
    fn a_report_never_drops_keys_silently(codes in btree_set(4_u8..0xDD, 0..12)) {
        let report = KeyboardReport::new(&codes.iter().copied().map(Key).collect());
        if codes.len() <= 6 {
            let sent: Vec<_> = report.keys.into_iter().filter(|code| *code != 0).collect();
            prop_assert_eq!(sent, codes.into_iter().collect::<Vec<_>>());
        } else {
            prop_assert_eq!(report.keys, [1; 6]);
        }
    }

    #[test]
    fn bounces_shorter_than_the_filter_never_show(noise in proptest::collection::vec(any::<bool>(), 0..60)) {
        let mut debouncer = Debouncer::<3>::new();
        let mut closed = Contacts::OPEN;
        closed.rows[2] = 1 << 4;
        closed.modifiers = 0b010;
        let mut run = 0;
        for level in noise {
            run = if level { run + 1 } else { 0 };
            let state = debouncer.update(if level { &closed } else { &Contacts::OPEN });
            if run >= 3 {
                prop_assert_eq!(state, closed);
                break;
            }
            prop_assert_eq!(state, Contacts::OPEN);
        }
    }
}

#[test]
fn a_release_is_debounced_too() {
    let mut debouncer = Debouncer::<2>::default();
    let mut closed = Contacts::OPEN;
    closed.rows[7] = 1 << 12;
    debouncer.update(&closed);
    assert_eq!(debouncer.update(&closed), closed);
    assert_eq!(debouncer.update(&Contacts::OPEN), closed);
    assert_eq!(debouncer.update(&Contacts::OPEN), Contacts::OPEN);
}

#[test]
fn the_layout_table_names_the_keys() {
    let mut layout: Layout = [[Position::Unknown; COLUMNS]; ROWS];
    layout[3][5] = Position::Key(A);
    layout[0][0] = Position::Fn;
    let mut contacts = Contacts::OPEN;
    contacts.rows[3] = 1 << 5 | 1 << 6;
    assert_eq!(contacts.keys(&layout), held(&[A]));
    contacts.rows[0] = 1;
    assert!(contacts.keys(&layout).fn_held);
}

#[test]
fn the_caps_lock_led_survives_a_scan() {
    let (_bus, keyboard, mut matrix) = keyboard();
    assert!(!keyboard.borrow().caps_led());
    block_on(matrix.set_caps_led(true)).unwrap();
    keyboard.borrow_mut().press(0, 0);
    keyboard.borrow_mut().press(5, 8);
    let contacts = block_on(matrix.scan()).unwrap();
    assert_eq!(contacts.closed().collect::<Vec<_>>(), [(0, 0), (5, 8)]);
    assert!(matrix.caps_led() && keyboard.borrow().caps_led());
    block_on(matrix.set_caps_led(false)).unwrap();
    assert!(!matrix.caps_led() && !keyboard.borrow().caps_led());
}

#[test]
fn a_scan_works_again_after_a_bus_failure() {
    for transfers in 0..34 {
        let (bus, keyboard, mut matrix) = keyboard();
        keyboard.borrow_mut().press(6, 9);
        bus.fail_after(transfers);
        assert_eq!(block_on(matrix.scan()), Err(BusError::Injected));
        bus.repair();
        block_on(matrix.init()).unwrap();
        assert_eq!(block_on(matrix.scan()).unwrap().closed().collect::<Vec<_>>(), [(6, 9)]);
    }
}

#[test]
fn the_matrix_test_tells_the_faults_apart() {
    let (_bus, keyboard, mut matrix) = keyboard();
    assert_eq!(block_on(check_matrix(&mut matrix)), Outcome::Pass);
    keyboard.borrow_mut().press(1, 1);
    assert_eq!(block_on(check_matrix(&mut matrix)), Outcome::Fail(Reason::LineLevel));
    let mut absent = Matrix::new(Bus::new(), Bus::new());
    assert_eq!(block_on(check_matrix(&mut absent)), Outcome::Absent);
    // Something at the right addresses that is no expander, or has a broken strap.
    let bus = Bus::new();
    bus.add(EXPANDER_A, Memory::of_words(&[]));
    bus.add(EXPANDER_B, Memory::of_words(&[]));
    let mut wrong = Matrix::new(bus.clone(), bus);
    assert_eq!(block_on(check_matrix(&mut wrong)), Outcome::Fail(Reason::WrongAnswer));
    let bus = Bus::new();
    bus.add(EXPANDER_A, Memory::of_words(&[(0x06, 0xFFFF)]));
    bus.add(EXPANDER_B, Memory::of_words(&[(0x06, 0xBFFF), (0x00, 0x8000)]));
    let mut open_strap = Matrix::new(bus.clone(), bus);
    assert_eq!(block_on(check_matrix(&mut open_strap)), Outcome::Fail(Reason::LineLevel));
}

#[test]
fn the_expanders_tell_the_model() {
    let (mut bus, _keyboard, _matrix) = keyboard();
    assert_eq!(block_on(PowerBus::scan(&mut bus)).model(), Ok(Model::A2141));
    assert_eq!(PowerBus::default().model(), Ok(Model::A1990));
    let half = PowerBus { expander_a: true, ..PowerBus::default() };
    assert_eq!(half.model(), Err(Reason::NoAnswer));
}

#[test]
fn fn_changes_the_arrows_and_the_function_row() {
    let plain = Options { swap_command_and_option: false, media_first: false, caps_lock_layer: true };
    let with_fn = |key| {
        let mut set = held(&[key]);
        set.fn_held = true;
        resolve(&set, plain)
    };
    let pairs = [
        (Key::LEFT, Key::HOME),
        (Key::RIGHT, Key::END),
        (Key::UP, Key::PAGE_UP),
        (Key::DOWN, Key::PAGE_DOWN),
        (Key::BACKSPACE, Key::DELETE),
        (Key::ENTER, Key::INSERT),
        (A, A),
    ];
    for (key, other) in pairs {
        assert_eq!(resolve(&held(&[key]), plain).keys, held(&[key]));
        assert_eq!(with_fn(key).keys, held(&[other]));
    }
    let media = [
        (0x3A, Some(MediaKey::BrightnessDown)),
        (0x3B, Some(MediaKey::BrightnessUp)),
        (0x3C, None),
        (0x40, Some(MediaKey::PreviousTrack)),
        (0x41, Some(MediaKey::PlayPause)),
        (0x42, Some(MediaKey::NextTrack)),
        (0x43, Some(MediaKey::Mute)),
        (0x44, Some(MediaKey::VolumeDown)),
        (0x45, Some(MediaKey::VolumeUp)),
    ];
    let media_first = Options { media_first: true, ..plain };
    for (code, expected) in media {
        let key = Key(code);
        // F5 and F6 are the keyboard light: see tests/deck.rs.
        let keys = if expected.is_some() { KeySet::EMPTY } else { held(&[key]) };
        assert_eq!((with_fn(key).media, with_fn(key).keys), (expected, keys));
        assert_eq!(resolve(&held(&[key]), media_first).media, expected);
        assert_eq!(resolve(&held(&[key]), plain).keys, held(&[key]));
    }
}

#[test]
fn command_and_option_swap_for_a_pc() {
    let pairs =
        [(Key::LEFT_ALT, Key::LEFT_GUI), (Key::RIGHT_ALT, Key::RIGHT_GUI), (Key::LEFT_CTRL, Key::LEFT_CTRL)];
    for (one, other) in pairs {
        assert_eq!(resolve(&held(&[one]), Options::default()).keys, held(&[other]));
        assert_eq!(resolve(&held(&[other]), Options::default()).keys, held(&[one]));
    }
}

#[test]
fn reports_have_the_bytes_hid_expects() {
    let report = KeyboardReport::new(&held(&[Key::LEFT_SHIFT, Key::RIGHT_GUI, A]));
    assert_eq!(report.to_bytes(), [0x82, 0, 4, 0, 0, 0, 0, 0]);
    let pointer = PointerReport { buttons: 1, x: 300, y: -2, wheel: -1, pan: 2 };
    assert_eq!(pointer.to_bytes(), [1, 1, 0x2C, 0x01, 0xFE, 0xFF, 0xFF, 0xFF, 2, 0]);
    assert_eq!(MediaKey::report(Some(MediaKey::VolumeUp)), [2, 0xE9, 0]);
    assert_eq!(MediaKey::report(None), [2, 0, 0]);
    assert!(KeySet::EMPTY.is_empty() && !held(&[A]).is_empty());
    assert_eq!(held(&[Key::NONE]), KeySet::EMPTY);
}

/// Input bits by report id, added up from a descriptor, and whether its collections close.
fn input_bits(descriptor: &[u8]) -> (std::collections::BTreeMap<u32, u32>, i32) {
    let (mut size, mut count, mut id, mut depth) = (0, 0, 0, 0);
    let mut bits = std::collections::BTreeMap::new();
    let mut rest = descriptor;
    while let [item, tail @ ..] = rest {
        let length = [0, 1, 2, 4][usize::from(item & 3)];
        let value = tail[..length].iter().rev().fold(0_u32, |value, byte| value << 8 | u32::from(*byte));
        match item & 0xFC {
            0x74 => size = value,
            0x94 => count = value,
            0x84 => id = value,
            0x80 => *bits.entry(id).or_default() += size * count,
            0xA0 => depth += 1,
            0xC0 => depth -= 1,
            _ => {}
        }
        rest = &tail[length..];
    }
    (bits, depth)
}

#[test]
fn descriptors_match_the_reports() {
    assert_eq!(input_bits(KEYBOARD_DESCRIPTOR), ([(0, 8 * 8)].into(), 0));
    // One byte less than each report: the id is not in the descriptor's count.
    assert_eq!(input_bits(POINTER_AND_MEDIA_DESCRIPTOR), ([(1, 9 * 8), (2, 2 * 8)].into(), 0));
}

#[test]
fn the_report_map_is_both_descriptors_with_an_id_for_the_keyboard() {
    let (keyboard, rest) = REPORT_MAP.split_at(KEYBOARD_DESCRIPTOR.len() + 2);
    assert_eq!(keyboard[6..8], [0x85, KEYBOARD_ID]);
    assert_eq!([&keyboard[..6], &keyboard[8..]].concat(), KEYBOARD_DESCRIPTOR);
    assert_eq!(rest, POINTER_AND_MEDIA_DESCRIPTOR);
}

/// Layers with a clock that moves 10 ms with every change of the keys.
struct Typist {
    layers: Layers,
    now: u64,
}

impl Typist {
    const fn new() -> Self {
        Self { layers: Layers::new(), now: 0 }
    }

    fn hold(&mut self, keys: &[Key]) -> KeySet {
        self.now += 10;
        self.layers.update(&held(keys), Options::default(), self.now).keys
    }

    /// Presses a key with the layer's key held, and lets go of both.
    fn on_navigation(&mut self, key: Key) -> KeySet {
        self.hold(&[Key::CAPS_LOCK]);
        let output = self.hold(&[Key::CAPS_LOCK, key]);
        self.hold(&[Key::CAPS_LOCK]);
        assert_eq!(self.hold(&[]), KeySet::EMPTY, "using the layer is not a tap");
        output
    }
}

const CAPS: Key = Key::CAPS_LOCK;
const J: Key = Key(0x0D);

#[test]
fn caps_lock_held_gives_the_navigation_layer() {
    let mut typist = Typist::new();
    let pairs = [
        (Key(0x0B), Key::LEFT),
        (J, Key::DOWN),
        (Key(0x0E), Key::UP),
        (Key(0x0F), Key::RIGHT),
        (Key(0x1C), Key::HOME),
        (Key(0x18), Key::PAGE_DOWN),
        (Key(0x0C), Key::PAGE_UP),
        (Key(0x12), Key::END),
        (Key(0x1E), Key::F1),
        (Key(0x27), Key(0x43)),
        (Key(0x2D), Key(0x44)),
        (Key(0x2E), Key::F12),
        (Key::BACKSPACE, Key::DELETE),
        (Key::ENTER, Key::INSERT),
        (A, A),
        (Key::LEFT_SHIFT, Key::LEFT_SHIFT),
        (Key::LEFT_ALT, Key::LEFT_GUI),
    ];
    for (key, other) in pairs {
        assert_eq!(typist.on_navigation(key), held(&[other]));
        assert_eq!(typist.layers.active(), Layer::Base);
    }
}

#[test]
fn a_tap_of_caps_lock_is_caps_lock() {
    let mut layers = Layers::new();
    assert_eq!(layers.update(&held(&[CAPS]), Options::default(), 1000).keys, KeySet::EMPTY);
    assert_eq!(layers.active(), Layer::Navigation);
    let released = 1000 + TAP_WITHIN;
    assert_eq!(layers.update(&KeySet::EMPTY, Options::default(), released).keys, held(&[CAPS]));
    assert_eq!(layers.next_update(), Some(released + TAP_LENGTH));
    // Typing goes on meanwhile.
    assert_eq!(layers.update(&held(&[A]), Options::default(), released + 1).keys, held(&[CAPS, A]));
    assert_eq!(layers.update(&held(&[A]), Options::default(), released + TAP_LENGTH).keys, held(&[A]));
    assert_eq!(layers.next_update(), None);
}

#[test]
fn a_long_press_of_caps_lock_alone_does_nothing() {
    let mut layers = Layers::new();
    layers.update(&held(&[CAPS]), Options::default(), 0);
    assert_eq!(layers.update(&KeySet::EMPTY, Options::default(), TAP_WITHIN + 1), Output::default());
    assert_eq!(layers.next_update(), None);
}

#[test]
fn two_quick_taps_reach_the_computer_as_two() {
    let mut typist = Typist::new();
    typist.hold(&[CAPS]);
    assert_eq!(typist.hold(&[]), held(&[CAPS]));
    assert_eq!(typist.hold(&[CAPS]), KeySet::EMPTY);
    assert_eq!(typist.hold(&[]), held(&[CAPS]));
}

#[test]
fn a_key_keeps_the_meaning_it_was_pressed_with() {
    let mut typist = Typist::new();
    typist.hold(&[CAPS]);
    typist.hold(&[CAPS, J]);
    assert_eq!(typist.hold(&[J]), held(&[Key::DOWN]), "the layer key went up first");
    assert_eq!(typist.hold(&[]), KeySet::EMPTY);
    typist.hold(&[J]);
    assert_eq!(typist.hold(&[J, CAPS]), held(&[J]), "the layer key came second");
}

#[test]
fn the_numbers_stay_on_until_switched_off() {
    let mut typist = Typist::new();
    let pad = [
        (0x24, 0x24),
        (0x25, 0x25),
        (0x26, 0x26),
        (0x18, 0x21),
        (0x0C, 0x22),
        (0x12, 0x23),
        (0x0D, 0x1E),
        (0x0E, 0x1F),
        (0x0F, 0x20),
        (0x10, 0x27),
        (0x27, 0x54),
        (0x13, 0x55),
        (0x33, 0x56),
        (0x38, 0x57),
        (0x37, 0x37),
        (0x04, 0x04),
    ];
    assert_eq!(typist.on_navigation(Key::TAB), KeySet::EMPTY);
    assert_eq!(typist.layers.active(), Layer::Numbers);
    for (key, other) in pad {
        assert_eq!(typist.hold(&[Key(key)]), held(&[Key(other)]));
        typist.hold(&[]);
    }
    assert_eq!(typist.on_navigation(J), held(&[Key::DOWN]), "navigation is still there on top");
    typist.on_navigation(Key::TAB);
    assert_eq!(typist.hold(&[J]), held(&[J]));
}

#[test]
fn a_tap_of_caps_lock_leaves_the_numbers() {
    let mut typist = Typist::new();
    typist.on_navigation(Key::TAB);
    typist.hold(&[CAPS]);
    assert_eq!(typist.hold(&[]), KeySet::EMPTY, "the computer sees no caps lock");
    assert_eq!(typist.layers.active(), Layer::Base);
}

#[test]
fn fn_wins_over_the_other_layers() {
    let mut layers = Layers::new();
    let mut keys = held(&[CAPS, Key::LEFT]);
    keys.fn_held = true;
    assert_eq!(layers.update(&keys, Options::default(), 0).keys, held(&[Key::HOME]));
    assert_eq!(layers.active(), Layer::Fn);
}

#[test]
fn the_function_row_is_the_same_on_every_layer_but_fn() {
    for media_first in [false, true] {
        let options = Options { media_first, ..Options::default() };
        for code in 0x3A..=0x45 {
            let on = |layer| action(layer, Key(code), options);
            assert_eq!(on(Layer::Navigation), on(Layer::Base));
            assert_eq!(on(Layer::Numbers), on(Layer::Base));
        }
    }
}

#[test]
fn caps_lock_can_stay_a_plain_key() {
    let mut layers = Layers::default();
    let plain = Options { caps_lock_layer: false, ..Options::default() };
    assert_eq!(layers.update(&held(&[CAPS, J]), plain, 0).keys, held(&[CAPS, J]));
    assert_eq!(layers.active(), Layer::Base);
}

proptest! {
    #[test]
    fn nothing_stays_held(steps in proptest::collection::vec((btree_set(1_u8..=255, 0..5), any::<bool>(), 0_u64..300), 0..40)) {
        let mut layers = Layers::new();
        let mut now = 0;
        for (codes, fn_held, pause) in steps {
            now += pause;
            let mut keys: KeySet = codes.into_iter().map(Key).collect();
            keys.fn_held = fn_held;
            layers.update(&keys, Options::default(), now);
        }
        layers.update(&KeySet::EMPTY, Options::default(), now);
        prop_assert_eq!(layers.update(&KeySet::EMPTY, Options::default(), now + TAP_LENGTH), Output::default());
        prop_assert_eq!(layers.next_update(), None);
    }
}
