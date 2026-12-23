//! The touch controller's protocol, on a simulated controller.
#![expect(clippy::expect_used, reason = "test helpers may panic: that fails the test")]

use std::{convert::Infallible, future::Future, pin::pin, task::Poll};

use deck_core::{
    panel::Shape,
    selftest::Model,
    touch::{
        Contact, Controller, Error, Finger, Fingers, Glass, MAX_CONTACTS, MAX_FINGERS, Phase, Tracker,
        is_whole,
    },
};
use deck_sim::{Clock, InterruptPin, ResetPin, TouchChip, TouchSelectPin};
use embassy_futures::{block_on, poll_once};
use proptest::prelude::*;

type Driver = Controller<TouchChip, TouchSelectPin, ResetPin, InterruptPin, Clock>;

fn driver(chip: &TouchChip) -> Driver {
    let (select, reset, interrupt) = (chip.select_pin(), chip.reset_pin(), chip.interrupt_pin());
    Controller::new(chip.clone(), select, reset, interrupt, Clock::default())
}

fn part(kind: u32, data: &[u8]) -> Vec<u8> {
    let mut part = kind.to_le_bytes().to_vec();
    part.extend(u32::try_from(data.len()).expect("short").to_le_bytes());
    part.extend(data);
    part.resize(part.len().next_multiple_of(4), 0);
    part
}

/// A file as `tools/touch_firmware.py` makes it: start bytes, a block, and the place for the calibration.
fn file() -> Vec<u8> {
    let mut file = b"Z2FW\x01\0\0\0".to_vec();
    file.extend(part(0, &[1, 2, 3]));
    file.extend(part(1, &[0x01, 0x30, 0x10, 0x20, 0x30, 0x40]));
    file.extend([2, 0, 0, 0, 0x00, 0x10, 0x00, 0x20]);
    file
}

fn running(chip: &TouchChip) -> Driver {
    let mut driver = driver(chip);
    assert_eq!(block_on(driver.start(&file(), &[])), Ok(()));
    driver
}

fn is_ready(future: impl Future) -> bool {
    matches!(poll_once(pin!(future)), Poll::Ready(_))
}

#[test]
fn the_firmware_goes_out_in_order() {
    let chip = TouchChip::new();
    assert_eq!(block_on(driver(&chip).start(&file(), &[1, 2, 3, 250])), Ok(()));
    assert_eq!(
        chip.received(),
        [
            vec![1, 2, 3, 0x1A, 0xA1],
            // Words have their bytes swapped, the two bytes at the end don't.
            vec![0x30, 0x01, 0x20, 0x10, 0x40, 0x30, 0x1A, 0xA1],
            // One word to 0x2000_1000, the sum of length and address, the data, and its sum: 256.
            vec![0x30, 0x01, 0, 1, 0x10, 0x00, 0x20, 0x00, 0, 0x31, 2, 1, 250, 3, 1, 0, 0, 0, 0x1A, 0xA1],
        ]
    );
    assert!(chip.is_running());
    assert_eq!(chip.counters(), [1]);
}

#[test]
fn without_a_calibration_its_part_is_left_out() {
    let chip = TouchChip::new();
    let _driver = running(&chip);
    assert_eq!(chip.received().len(), 2);
}

#[test]
fn a_long_block_arrives_whole() {
    let block: Vec<u8> = (0..=255).cycle().take(1_000).collect();
    let mut file = b"Z2FW\x01\0\0\0".to_vec();
    file.extend(part(1, &block));
    let chip = TouchChip::new();
    assert_eq!(block_on(driver(&chip).start(&file, &[])), Ok(()));
    let swapped: Vec<u8> = block.chunks(2).flat_map(|pair| [pair[1], pair[0]]).chain([0x1A, 0xA1]).collect();
    assert_eq!(chip.received(), [swapped]);
}

#[test]
fn a_start_that_fails_leaves_the_controller_in_reset() {
    let chip = TouchChip::new();
    assert_eq!(block_on(driver(&chip).start(&[], &[])), Err(Error::NoFirmware));
    assert_eq!(block_on(driver(&chip).start(b"Z2FW", &[])), Err(Error::BadFirmware));
    assert_eq!(block_on(driver(&chip).start(&file(), &[1])), Err(Error::BadFirmware));
    chip.unplug();
    assert_eq!(block_on(driver(&chip).start(&file(), &[])), Err(Error::NoAnswer));
    assert!(!chip.is_running() && chip.received().is_empty());
}

#[test]
fn damaged_files_are_refused() {
    let good = file();
    assert!(is_whole(&good));
    // Cut anywhere but between two parts.
    let whole = [8, 20, 36, 44];
    assert!((0..good.len()).all(|end| is_whole(&good[..end]) == (end > 8 && whole.contains(&end))
        // The padding after a part may be missing.
        || end == 19 || end == 34 || end == 35));
    let with = |at: usize, value: u8| {
        let mut bad = good.clone();
        bad[at] = value;
        bad
    };
    assert!(!is_whole(&with(0, b'X')) && !is_whole(&with(4, 2)) && !is_whole(&with(8, 3)));
    assert!(!is_whole(&with(24, 5)), "half a word");
}

#[test]
fn reports_are_read_and_numbered() {
    let chip = TouchChip::new();
    let mut driver = running(&chip);
    chip.queue_fingers(&[(7, 3, 1_000, 20), (8, 4, -5, 640), (9, 5, 0, 0)]);
    chip.queue(&[0; 3]);
    let finger = |id, down, x, y| Finger { id, down, x, y };
    let report = block_on(driver.read()).expect("the bus works").expect("a report");
    assert_eq!(report, [finger(7, true, 1_000, 20), finger(8, true, -5, 640), finger(9, false, 0, 0)]);
    assert_eq!(block_on(driver.read()), Ok(Some(Fingers::new())));
    assert_eq!(block_on(driver.read()), Ok(None));
    assert_eq!(chip.counters(), [1, 2, 1, 2]);
}

#[test]
fn waiting_ends_with_a_report() {
    let chip = TouchChip::new();
    let mut driver = running(&chip);
    assert!(!is_ready(driver.wait()));
    chip.queue_fingers(&[]);
    assert_eq!(block_on(driver.read()), Ok(Some(Fingers::new())));
    chip.queue_fingers(&[]);
    assert!(is_ready(driver.wait()));
}

#[test]
fn reports_that_make_no_sense_are_errors() {
    let chip = TouchChip::new();
    let mut driver = running(&chip);
    // Two fingers announced, one there.
    let mut short = vec![0; 24 + 30];
    short[16] = 2;
    chip.queue(&short);
    assert_eq!(block_on(driver.read()), Err(Error::<Infallible>::BadReport));
    chip.queue(&[0; 600]);
    assert_eq!(block_on(driver.read()), Err(Error::BadReport));
    chip.queue_fingers(&[(0, 3, 0, 0); MAX_FINGERS]);
    assert_eq!(block_on(driver.read()).expect("the bus works").expect("a report").len(), MAX_FINGERS);
}

const SHAPE: Shape = Shape { length: 2_000, flip_x: false, flip_y: false };
const GLASS: Glass = Glass { width: 20_000, height: 600, flip_x: false, flip_y: false };

fn fingers(fingers: &[(u8, bool, i16, i16)]) -> Fingers {
    fingers.iter().map(|&(id, down, x, y)| Finger { id, down, x, y }).collect()
}

#[test]
fn a_finger_is_followed_from_down_to_up() {
    let mut tracker = Tracker::new(GLASS, SHAPE);
    let contact = |id, phase, x, y| Contact { id, phase, x, y };
    assert_eq!(tracker.report(&fingers(&[(1, true, 100, 300)])), [contact(1, Phase::Down, 10, 30)]);
    assert!(tracker.report(&fingers(&[(1, true, 101, 301)])).is_empty(), "the same pixel");
    assert_eq!(
        tracker.report(&fingers(&[(1, true, 200, 300), (2, true, 19_999, 599)])),
        [contact(1, Phase::Move, 20, 30), contact(2, Phase::Down, 1_999, 59)]
    );
    assert_eq!(
        tracker.report(&fingers(&[(1, false, 200, 300), (3, false, 0, 0)])),
        [contact(1, Phase::Up, 20, 30)]
    );
    assert_eq!(tracker.cancel(), [contact(2, Phase::Cancel, 1_999, 59)]);
    assert!(tracker.cancel().is_empty());
    tracker.report(&fingers(&[(4, true, 0, 0)]));
    assert_eq!(tracker.report(&Fingers::new()), [contact(4, Phase::Up, 0, 0)]);
}

#[test]
fn the_glass_can_be_flipped_and_its_edges_hold() {
    let finger = |x, y| Finger { id: 0, down: true, x, y };
    assert_eq!(GLASS.pixel(finger(-50, 32_000), SHAPE), (0, 59));
    let flipped = Glass { flip_x: true, flip_y: true, ..GLASS };
    assert_eq!(flipped.pixel(finger(0, 0), SHAPE), (1_999, 59));
    for model in [Model::A1990, Model::A2141] {
        let (glass, shape) = (Glass::of(model), Shape::of(model));
        let end = finger(i16::try_from(glass.width - 1).expect("fits"), 639);
        assert_eq!(glass.pixel(end, shape), (shape.length - 1, 59));
    }
}

proptest! {
    /// Whatever the controller reports, each contact comes down once and leaves once.
    #[test]
    fn contacts_always_pair_up(reports in proptest::collection::vec(
        proptest::collection::vec((0_u8..20, any::<bool>(), any::<i16>(), any::<i16>()), 0..16), 0..40)) {
        let mut tracker = Tracker::new(GLASS, SHAPE);
        let mut down = std::collections::BTreeSet::new();
        for report in reports {
            for contact in tracker.report(&fingers(&report)) {
                prop_assert!(contact.x < SHAPE.length && contact.y < 60);
                match contact.phase {
                    Phase::Down => prop_assert!(down.insert(contact.id)),
                    Phase::Move => prop_assert!(down.contains(&contact.id)),
                    Phase::Up | Phase::Cancel => prop_assert!(down.remove(&contact.id)),
                }
                prop_assert!(down.len() <= MAX_CONTACTS);
            }
        }
        let left = tracker.cancel();
        prop_assert_eq!(left.len(), down.len());
        prop_assert!(left.iter().all(|contact| down.contains(&contact.id)));
    }
}
