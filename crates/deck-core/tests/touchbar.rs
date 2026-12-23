//! The link between the two controllers, and the Touch Bar display's low-power commands.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test helpers may panic: that fails the test"
)]

use std::{collections::VecDeque, convert::Infallible};

use deck_core::{
    deck::{Battery, Charge, Host, Hosts, Pairing},
    keyboard::{
        Key,
        hid::MediaKey,
        keymap::{Command, Layer, Secret},
    },
    link::{
        DeckState, FromTouchBar, Link, MAX_FRAME, PROTOCOL, Press, Receiver, ToTouchBar, TouchBarCheck,
        encode,
    },
    panel::{LINE_BYTES, Lane, START_UP, Step, brightness, packet, send_low_power, window},
    selftest::{Model, Outcome, Reason},
};
use embassy_futures::block_on;
use embedded_io_async::{ErrorType, Read, Write};
use proptest::prelude::*;

/// The numbers that take the most bytes.
const FULLEST: DeckState = DeckState {
    updating: Some(100),
    secret: Some(Secret::BadApple),
    model: Model::A2141,
    layer: Layer::Numbers,
    fn_held: true,
    media_row: true,
    caps_lock: true,
    modifiers: 255,
    key_light: 255,
    battery: Some(Battery {
        percent: Some(255),
        charge: Charge::Fault,
        voltage_mv: u16::MAX,
        current_ma: i16::MIN,
        input_mv: u16::MAX,
        minutes: Some(u16::MAX),
    }),
    host: Some(Host::Bluetooth),
    connected: Hosts::NONE,
    pairing: Some(Pairing::Passkey { typed: 6 }),
};

fn messages() -> Vec<FromTouchBar> {
    let outcomes = [Outcome::Pass, Outcome::Absent, Outcome::Skipped, Outcome::Fail(Reason::Timeout)];
    let checks = [
        TouchBarCheck::Clocks,
        TouchBarCheck::IoVoltage,
        TouchBarCheck::PanelBus,
        TouchBarCheck::Display,
        TouchBarCheck::TouchPanel,
    ];
    let results =
        checks.into_iter().flat_map(|check| outcomes.map(|outcome| FromTouchBar::Check { check, outcome }));
    [
        FromTouchBar::Hello { protocol: PROTOCOL },
        FromTouchBar::Held(None),
        FromTouchBar::Held(Some(Press::Key(Key(255)))),
        FromTouchBar::Held(Some(Press::Media(MediaKey::Mute))),
        FromTouchBar::Held(Some(Press::Shortcut { modifiers: 255, key: Key(255) })),
        FromTouchBar::Command(Command::Light(255)),
        FromTouchBar::Command(Command::Secret(Secret::BadApple)),
        FromTouchBar::Command(Command::Use(Host::Bluetooth)),
        FromTouchBar::SelfTestDone,
    ]
    .into_iter()
    .chain(results)
    .collect()
}

fn feed(receiver: &mut Receiver, bytes: &[u8]) -> Vec<FromTouchBar> {
    bytes.iter().filter_map(|byte| receiver.push(*byte)).collect()
}

#[test]
fn every_message_survives_the_link() {
    let mut receiver = Receiver::new();
    for message in messages() {
        let frame = encode(&message).unwrap();
        assert!(frame.len() < MAX_FRAME && frame.iter().position(|byte| *byte == 0) == Some(frame.len() - 1));
        assert_eq!(feed(&mut receiver, &frame), [message]);
    }
    let to_touch_bar = [
        ToTouchBar::Hello { protocol: PROTOCOL },
        ToTouchBar::Brightness(0),
        ToTouchBar::State(FULLEST),
        ToTouchBar::SelfTest,
    ];
    for message in to_touch_bar {
        let frame = encode(&message).unwrap();
        assert_eq!(frame.iter().find_map(|byte| receiver.push(*byte)), Some(message));
    }
    assert_eq!(receiver.damaged(), 0);
}

#[test]
fn a_message_too_long_is_an_error() {
    assert!(encode(&[1_u8; 32]).is_ok());
    assert!(encode(&[[1_u8; 32]; 2]).is_err());
}

proptest! {
    #[test]
    fn the_receiver_recovers_from_any_noise(noise in proptest::collection::vec(any::<u8>(), 0..200)) {
        let mut receiver = Receiver::new();
        feed(&mut receiver, &noise);
        // At worst one frame is lost in the noise: its zero ends it.
        let message = FromTouchBar::Held(Some(Press::Key(Key(9))));
        let frame = encode(&message).unwrap();
        feed(&mut receiver, &frame);
        prop_assert_eq!(feed(&mut receiver, &frame), vec![message]);
    }

    #[test]
    fn a_damaged_frame_is_dropped(index in 0_usize..5, flip in 1_u8..=255) {
        let message = FromTouchBar::Held(Some(Press::Key(Key(9))));
        let mut frame = encode(&message).unwrap();
        frame[index] ^= flip;
        let mut receiver = Receiver::new();
        prop_assert!(feed(&mut receiver, &frame).is_empty());
        prop_assert!(receiver.damaged() > 0);
    }

    #[test]
    fn what_goes_out_in_low_power_mode_is_the_packet(command in proptest::collection::vec(any::<u8>(), 1..181)) {
        let bytes = packet(&command).unwrap();
        let mut wires = Wires::default();
        send_low_power(&mut wires, &bytes);
        prop_assert_eq!(wires.decode(), bytes.as_slice());
    }
}

/// Records the lane and decodes it the way the panel does.
#[derive(Default)]
struct Wires(Vec<(bool, bool)>);

impl Lane for Wires {
    fn set(&mut self, positive: bool, negative: bool) {
        self.0.push((positive, negative));
    }
}

impl Wires {
    fn decode(&self) -> Vec<u8> {
        const ONE: (bool, bool) = (true, false);
        const ZERO: (bool, bool) = (false, true);
        const SPACE: (bool, bool) = (false, false);
        // LP-11 at rest, then the escape request: LP-10, LP-00, LP-01, LP-00.
        let body = self.0.strip_prefix(&[ONE, SPACE, ZERO, SPACE]).expect("escape request");
        let body = body.strip_suffix(&[ONE, (true, true)]).expect("mark and stop");
        let bits: Vec<bool> = body
            .chunks(2)
            .map(|pulse| {
                assert_eq!(pulse[1], SPACE);
                assert!(pulse[0] == ONE || pulse[0] == ZERO);
                pulse[0] == ONE
            })
            .collect();
        assert_eq!(bits[..8], [true, true, true, false, false, false, false, true], "data entry");
        let byte = |bits: &[bool]| (0..8).fold(0, |byte, bit| byte | u8::from(bits[bit]) << bit);
        bits[8..].chunks(8).map(byte).collect()
    }
}

#[test]
fn packets_match_published_examples() {
    // Header codes as other DSI hosts send them, for generic writes.
    let ecc = |bytes: &[u8]| packet(bytes).unwrap()[3];
    assert_eq!(packet(&[0x11]).unwrap()[..3], [0x13, 0x11, 0]);
    assert_eq!(packet(&[0x51, 0xFF]).unwrap()[..3], [0x23, 0x51, 0xFF]);
    // A single flipped header bit always changes the code: it can be corrected.
    let reference = ecc(&[0x51, 0x00]);
    for bit in 0..8 {
        assert_ne!(ecc(&[0x51, 1 << bit]), reference);
        assert_ne!(ecc(&[0x51 ^ (1 << bit), 0]), reference);
    }
    // The checksum example of the MIPI CSI-2 specification, which DSI shares.
    let data = [
        0xFF, 0x00, 0x00, 0x02, 0xB9, 0xDC, 0xF3, 0x72, 0xBB, 0xD4, 0xB8, 0x5A, 0xC8, 0x75, 0xC2, 0x7C, 0x81,
        0xF8, 0x05, 0xDF, 0xFF, 0x00, 0x00, 0x01,
    ];
    let long = packet(&data).unwrap();
    assert_eq!(long[..3], [0x29, 24, 0]);
    assert_eq!(long[28..], [0xF0, 0x00]);
}

#[test]
fn the_start_up_commands_all_fit() {
    assert!(START_UP.iter().all(|step| match step {
        Step::Send(command) => packet(command).is_some(),
        Step::Wait(ms) => *ms <= 200,
    }));
    assert_eq!(brightness(9), [0x51, 9]);
    assert_eq!(window(0, 2_169), [0x2B, 0x00, 0x00, 0x08, 0x79]);
    assert!(
        packet(&[0; LINE_BYTES + 1]).is_some()
            && packet(&[]).is_none()
            && packet(&[0; LINE_BYTES + 2]).is_none()
    );
}

/// A serial port joined to itself, which moves a few bytes at a time.
#[derive(Debug, Default)]
struct Loopback(VecDeque<u8>);

impl ErrorType for Loopback {
    type Error = Infallible;
}

impl Read for Loopback {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Infallible> {
        Read::read(&mut self.0, buffer).await
    }
}

impl Write for Loopback {
    async fn write(&mut self, bytes: &[u8]) -> Result<usize, Infallible> {
        let taken = bytes.iter().take(3).copied().collect::<Vec<_>>();
        self.0.extend(&taken);
        Ok(taken.len())
    }

    async fn flush(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
}

#[test]
fn a_link_carries_messages_over_a_serial_port() {
    let noise = Loopback(VecDeque::from([0x55, 0xAA, 0]));
    let mut link = Link::<_, FromTouchBar, FromTouchBar>::new(noise);
    for message in messages() {
        block_on(link.send(message)).expect("this port does not fail");
        assert_eq!(block_on(link.receive()), Ok(message));
    }
}
