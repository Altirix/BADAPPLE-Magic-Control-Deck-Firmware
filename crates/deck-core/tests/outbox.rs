//! What reaches the computer when it is slow, asleep or not there.

use deck_core::{
    keyboard::hid::{KEYBOARD_ID, KeyboardReport, MEDIA_ID, MediaKey, POINTER_ID, PointerReport},
    outbox::{Outbox, Report},
};

const DOWN: KeyboardReport = KeyboardReport { modifiers: 0, keys: [4, 0, 0, 0, 0, 0] };
const UP: KeyboardReport = KeyboardReport { modifiers: 0, keys: [0; 6] };

const fn moved(buttons: u8, x: i16, wheel: i16) -> PointerReport {
    PointerReport { buttons, x, y: 0, wheel, pan: 0 }
}

#[test]
fn reports_leave_once_and_keys_go_first() {
    let mut outbox = Outbox::new();
    outbox.pointer(moved(0, 1, 0));
    outbox.media(Some(MediaKey::Mute));
    outbox.keyboard(DOWN);
    assert_eq!(outbox.take(), Some(Report::Keyboard(DOWN)));
    assert_eq!(outbox.take(), Some(Report::Media(Some(MediaKey::Mute))));
    assert_eq!(outbox.take(), Some(Report::Pointer(moved(0, 1, 0))));
    assert_eq!(outbox.take(), None);
}

#[test]
fn a_release_is_not_lost_when_the_press_failed_to_send() {
    let mut outbox = Outbox::new();
    outbox.keyboard(DOWN);
    assert_eq!(outbox.take(), Some(Report::Keyboard(DOWN)));
    outbox.keyboard(UP);
    outbox.put_back(Report::Keyboard(DOWN));
    assert_eq!(outbox.take(), Some(Report::Keyboard(UP)));
    assert_eq!(outbox.take(), None);
}

#[test]
fn a_report_that_failed_is_tried_again() {
    let mut outbox = Outbox::new();
    outbox.put_back(Report::Keyboard(UP));
    outbox.put_back(Report::Media(None));
    assert_eq!(outbox.take(), Some(Report::Keyboard(UP)));
    assert_eq!(outbox.take(), Some(Report::Media(None)));
}

#[test]
fn movement_adds_up_while_the_computer_is_slow() {
    let mut outbox = Outbox::new();
    outbox.set_fine_wheel(true);
    outbox.pointer(moved(1, 30_000, 30_000));
    outbox.pointer(moved(0, 30_000, 30_000));
    assert_eq!(outbox.take(), Some(Report::Pointer(moved(0, i16::MAX, i16::MAX))));
}

#[test]
fn the_pointer_does_not_jump_when_the_computer_comes_back() {
    let mut outbox = Outbox::new();
    outbox.put_back(Report::Pointer(moved(1, 500, 3)));
    assert_eq!(outbox.take(), Some(Report::Pointer(moved(1, 0, 0))));
}

#[test]
fn a_plain_computer_gets_whole_notches_and_loses_nothing() {
    let mut outbox = Outbox::new();
    let mut notches = 0;
    for _ in 0..12 {
        outbox.pointer(moved(0, 0, -50));
        if let Some(Report::Pointer(report)) = outbox.take() {
            notches += report.wheel;
        }
    }
    assert_eq!(notches, -5);
    outbox.set_fine_wheel(true);
    outbox.pointer(moved(0, 0, -50));
    assert_eq!(outbox.take(), Some(Report::Pointer(moved(0, 0, -50))));
}

#[test]
fn the_dongle_reads_what_the_deck_sends() {
    let keyboard = KeyboardReport { modifiers: 3, keys: [4, 5, 6, 7, 8, 9] };
    let pointer = PointerReport { buttons: 5, x: -300, y: 301, wheel: -120, pan: 7 };
    assert_eq!(Report::from_radio(KEYBOARD_ID, &keyboard.to_bytes()), Some(Report::Keyboard(keyboard)));
    assert_eq!(Report::from_radio(POINTER_ID, &pointer.to_bytes()[1..]), Some(Report::Pointer(pointer)));
    for key in [
        None,
        Some(MediaKey::BrightnessUp),
        Some(MediaKey::BrightnessDown),
        Some(MediaKey::NextTrack),
        Some(MediaKey::PreviousTrack),
        Some(MediaKey::PlayPause),
        Some(MediaKey::Mute),
        Some(MediaKey::VolumeUp),
        Some(MediaKey::VolumeDown),
    ] {
        assert_eq!(Report::from_radio(MEDIA_ID, &MediaKey::report(key)[1..]), Some(Report::Media(key)));
    }
    assert_eq!(Report::from_radio(9, &[0; 8]), None);
    assert_eq!(Report::from_radio(KEYBOARD_ID, &[0; 7]), None);
}
