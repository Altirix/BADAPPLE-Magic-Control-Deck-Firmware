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
        hid::{KEYBOARD_DESCRIPTOR, KeyboardReport, MediaKey, POINTER_AND_MEDIA_DESCRIPTOR, PointerReport},
        keymap::{Options, resolve},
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
    let plain = Options { swap_command_and_option: false, media_first: false };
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
