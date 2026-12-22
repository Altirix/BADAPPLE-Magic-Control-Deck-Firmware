//! Apple's trackpad protocol, and fingers becoming a mouse.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test helpers may panic: that fails the test"
)]

use deck_core::{
    applespi::{Command, Decoder, Error, Event, Finger, PACKET, ParseError, Touches, Trackpad, encode},
    keyboard::{Key, KeySet, hid::PointerReport},
    pointer::{Pointer, Speed},
};
use deck_sim::{Clock, SelectPin, TrackpadChip};
use embassy_futures::block_on;
use proptest::prelude::*;

const READ: u8 = 0x20;
const WRITE: u8 = 0x40;

fn trackpad() -> (TrackpadChip, Trackpad<TrackpadChip, SelectPin, Clock>) {
    let chip = TrackpadChip::new();
    let driver = Trackpad::new(chip.clone(), chip.select_pin(), Clock::default());
    (chip, driver)
}

fn touch_body(clicked: bool, fingers: &[(i16, i16, i16)]) -> Vec<u8> {
    let mut body = vec![0; 46 + 2];
    body[1] = u8::from(clicked);
    body[30] = u8::try_from(fingers.len()).unwrap();
    for (x, y, size) in fingers {
        let mut finger = [0; 30];
        finger[2..4].copy_from_slice(&x.to_le_bytes());
        finger[4..6].copy_from_slice(&y.to_le_bytes());
        finger[16..18].copy_from_slice(&size.to_le_bytes());
        finger[24..26].copy_from_slice(&77_i16.to_le_bytes());
        body.extend(finger);
    }
    // The last finger's last field is the message CRC, which the simulated chip adds.
    if !fingers.is_empty() {
        body.truncate(body.len() - 2);
    }
    body
}

fn event(chip: &TrackpadChip, device: u8, kind: u16, body: &[u8]) -> Event {
    chip.queue(READ, device, kind, body);
    let mut driver = Trackpad::new(chip.clone(), chip.select_pin(), Clock::default());
    block_on(driver.receive()).unwrap()
}

#[test]
fn commands_have_the_bytes_linux_sends() {
    let packet = encode(Command::EnableMultitouch, 7);
    assert_eq!(
        packet[..20],
        [0x40, 2, 0, 0, 0, 0, 12, 0, 0x52, 2, 0, 7, 2, 0, 2, 0, 2, 1, packet[18], packet[19]]
    );
    let packet = encode(Command::Identify, 0);
    assert_eq!(packet[..16], [0x40, 0xD0, 0, 0, 0, 0, 10, 0, 0x20, 0x10, 2, 0, 0, 2, 0, 0]);
    assert_eq!(encode(Command::CapsLed(true), 0)[16..18], [1, 2]);
    assert_eq!(encode(Command::CapsLed(false), 0)[16..18], [1, 0]);
    assert_eq!(
        encode(Command::Backlight(200), 0)[8..22],
        [0x51, 0xB0, 0, 0, 6, 0, 6, 0, 0xB0, 1, 200, 0, 0xF4, 1]
    );
    assert_eq!(encode(Command::Backlight(0), 0)[16..22], [0xB0, 1, 0, 0, 1, 0]);
}

#[test]
fn the_controller_accepts_every_command() {
    let (chip, mut driver) = trackpad();
    let commands =
        [Command::Identify, Command::EnableMultitouch, Command::CapsLed(true), Command::Backlight(255)];
    for command in commands {
        assert_eq!(block_on(driver.send(command)), Ok(()));
    }
    let counters: Vec<_> = chip.received().iter().map(|packet| packet[11]).collect();
    assert_eq!(counters, [0, 1, 2, 3]);
}

#[test]
fn an_unplugged_trackpad_is_noticed() {
    let (chip, mut driver) = trackpad();
    chip.unplug();
    assert_eq!(block_on(driver.send(Command::Identify)), Err(Error::Refused([0; 4])));
    assert_eq!(block_on(driver.receive()), Err(Error::Parse(ParseError::NoDevice)));
    chip.queue_raw(vec![0xFF; PACKET]);
    assert_eq!(block_on(driver.receive()), Err(Error::Parse(ParseError::NoDevice)));
}

#[test]
fn reads_the_identity_and_the_answers() {
    let (chip, mut driver) = trackpad();
    let mut body = [0; 110];
    body[105] = 0x12;
    body[106] = 0x08;
    chip.queue(WRITE, 0xD0, 0x1020, &body);
    assert_eq!(block_on(driver.receive()), Ok(Event::Identity { model: 0x08, flags: 0x12 }));
    chip.queue(WRITE, 2, 0x0252, &[]);
    assert_eq!(block_on(driver.receive()), Ok(Event::Done));
    chip.queue(READ, 9, 0x7777, &[1]);
    assert_eq!(block_on(driver.receive()), Ok(Event::Other { kind: 0x7777 }));
}

#[test]
fn reads_the_keyboard() {
    let (chip, _) = trackpad();
    let mut expected: KeySet = [Key(4), Key(0x28), Key::LEFT_SHIFT, Key::RIGHT_GUI].into_iter().collect();
    expected.fn_held = true;
    assert_eq!(event(&chip, 1, 0x0110, &[0, 0x82, 0, 4, 0x28, 0, 0, 0, 0, 1]), Event::Keys(expected));
    assert_eq!(event(&chip, 1, 0x0110, &[0; 10]), Event::Keys(KeySet::EMPTY));
    assert_eq!(event(&chip, 1, 0x0110, &[0, 0, 0, 1, 1, 1, 1, 1, 1, 0]), Event::RollOver);
}

#[test]
fn reads_fingers_across_two_packets() {
    let (chip, mut driver) = trackpad();
    let fingers: Vec<_> = (1..=9).map(|n| (n * 100, -n * 50, if n == 4 { 0 } else { n })).collect();
    chip.queue(READ, 2, 0x0210, &touch_body(true, &fingers));
    assert_eq!(block_on(driver.receive()), Ok(Event::Partial));
    let Ok(Event::Touches(touches)) = block_on(driver.receive()) else { panic!("no touches") };
    assert!(touches.clicked);
    assert_eq!(touches.fingers.len(), 8, "the one only hovering is left out");
    assert_eq!(touches.fingers[7], Finger { x: 900, y: -450, size: 9, pressure: 77 });
}

#[test]
fn a_lone_second_half_is_refused() {
    let packets = TrackpadChip::packets(READ, 2, 0x0210, &touch_body(false, &[(1, 1, 1); 9]));
    let second: [u8; PACKET] = packets[1].clone().try_into().unwrap();
    let first: [u8; PACKET] = packets[0].clone().try_into().unwrap();
    let mut decoder = Decoder::new();
    assert_eq!(decoder.packet(&second), Err(ParseError::OutOfOrder));
    // A message broken off starts afresh.
    assert_eq!(decoder.packet(&first), Ok(Event::Partial));
    assert_eq!(decoder.packet(&first), Ok(Event::Partial));
    assert!(matches!(decoder.packet(&second), Ok(Event::Touches(_))));
}

#[test]
fn length_fields_that_lie_are_refused() {
    let fix_crc = |mut packet: Vec<u8>| -> [u8; PACKET] {
        let crc = crc::Crc::<u16>::new(&crc::CRC_16_ARC).checksum(&packet[..254]);
        packet[254..].copy_from_slice(&crc.to_le_bytes());
        packet.try_into().unwrap()
    };
    let good = TrackpadChip::packets(READ, 1, 0x0110, &[0; 10]).remove(0);
    let mut long = good.clone();
    long[6] = 247;
    assert_eq!(Decoder::new().packet(&fix_crc(long)), Err(ParseError::Length));
    let mut short = good.clone();
    short[6] = 4;
    assert_eq!(Decoder::new().packet(&fix_crc(short)), Err(ParseError::Length));
    let mut damaged = good;
    damaged[17] ^= 1;
    assert_eq!(Decoder::new().packet(&fix_crc(damaged)), Err(ParseError::MessageCrc));
    for (device, kind, body) in [(1, 0x0110, vec![0; 9]), (2, 0x0210, vec![0; 40]), (2, 0x0210, vec![1; 60])]
    {
        let packet = TrackpadChip::packets(READ, device, kind, &body).remove(0);
        assert_eq!(Decoder::new().packet(&packet.try_into().unwrap()), Err(ParseError::Length));
    }
    let packet = TrackpadChip::packets(WRITE, 0xD0, 0x1020, &[0; 20]).remove(0);
    assert_eq!(Decoder::new().packet(&packet.try_into().unwrap()), Err(ParseError::Length));
}

proptest! {
    #[test]
    fn a_flipped_bit_never_gets_through(byte in 0_usize..PACKET, bit in 0_u8..8) {
        let packet = TrackpadChip::packets(READ, 1, 0x0110, &[0, 0, 0, 4, 0, 0, 0, 0, 0, 0]).remove(0);
        let mut packet: [u8; PACKET] = packet.try_into().unwrap();
        packet[byte] ^= 1 << bit;
        prop_assert_eq!(Decoder::new().packet(&packet), Err(ParseError::PacketCrc));
    }

    #[test]
    fn any_packets_at_all_are_survived(seeds in proptest::collection::vec(any::<[u8; 16]>(), 1..6)) {
        // Headers at random with good CRCs, so that the parser behind the CRC sees them.
        let mut decoder = Decoder::new();
        for seed in seeds {
            let mut packet: Vec<u8> = seed.iter().copied().cycle().take(254).collect();
            packet[0] &= 0x60;
            packet[3] = 0;
            packet[7] = 0;
            packet.extend(crc::Crc::<u16>::new(&crc::CRC_16_ARC).checksum(&packet).to_le_bytes());
            drop(decoder.packet(&packet.try_into().unwrap()));
        }
    }

    #[test]
    fn no_movement_is_lost_to_rounding(steps in proptest::collection::vec(-50_i16..50, 1..100)) {
        let mut pointer = Pointer::new(Speed { units_per_count: 8, ..Speed::default() });
        pointer.update(&touches(false, &[(0, 0)]));
        let (mut x, mut moved) = (0_i16, 0_i32);
        for step in steps {
            x += step;
            moved += pointer.update(&touches(false, &[(x, 0)])).map_or(0, |report| i32::from(report.x));
        }
        prop_assert!((moved * 8 - i32::from(x)).abs() < 8);
    }
}

fn touches(clicked: bool, fingers: &[(i16, i16)]) -> Touches {
    let fingers = fingers.iter().map(|(x, y)| Finger { x: *x, y: *y, size: 1, pressure: 1 }).collect();
    Touches { clicked, fingers }
}

#[test]
fn one_finger_moves() {
    let mut pointer = Pointer::new(Speed::default());
    assert_eq!(pointer.update(&touches(false, &[(100, 100)])), None, "landing is no movement");
    let report = pointer.update(&touches(false, &[(180, 140)])).unwrap();
    assert_eq!((report.x, report.y), (10, -5));
    assert_eq!(pointer.update(&touches(false, &[])), None, "neither is lifting");
}

#[test]
fn two_fingers_scroll() {
    let mut pointer = Pointer::new(Speed::default());
    pointer.update(&touches(false, &[(0, 0), (1_000, 0)]));
    let report = pointer.update(&touches(false, &[(800, 800), (1_800, 800)])).unwrap();
    assert_eq!(report, PointerReport { wheel: -2, pan: -2, ..PointerReport::default() });
    let mut wheel = Pointer::new(Speed { wheel_direction: true, ..Speed::default() });
    wheel.update(&touches(false, &[(0, 0), (1_000, 0)]));
    assert_eq!(wheel.update(&touches(false, &[(0, 400), (1_000, 400)])).unwrap().wheel, 1);
}

#[test]
fn a_click_counts_the_fingers_and_holds() {
    for (fingers, button) in [(1, 1), (2, 2), (3, 4)] {
        let mut pointer = Pointer::new(Speed::default());
        let down = vec![(0, 0); fingers];
        pointer.update(&touches(false, &down));
        assert_eq!(pointer.update(&touches(true, &down)).unwrap().buttons, button);
        // Lifting one finger while dragging does not change the button.
        assert_eq!(pointer.update(&touches(true, &[(0, 0)])).map_or(button, |report| report.buttons), button);
        assert_eq!(pointer.update(&touches(false, &[(0, 0)])).unwrap().buttons, 0);
    }
}

#[test]
fn wild_jumps_are_clamped() {
    let mut pointer = Pointer::new(Speed { units_per_count: 1, units_per_notch: 1, wheel_direction: true });
    pointer.update(&touches(false, &[(i16::MIN, i16::MIN)]));
    let report = pointer.update(&touches(false, &[(i16::MAX, i16::MAX)])).unwrap();
    assert_eq!((report.x, report.y), (32_767, -32_767));
    let mut stuck = Pointer::new(Speed { units_per_count: 0, ..Speed::default() });
    stuck.update(&touches(false, &[(0, 0)]));
    assert_eq!(stuck.update(&touches(false, &[(500, 0)])), None, "a zero setting does not divide");
}
