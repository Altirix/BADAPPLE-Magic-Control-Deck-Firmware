//! The high-speed picture: what goes out on the lane is decoded the way the panel does it.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test helpers may panic: that fails the test"
)]

use std::{iter, ops::Range};

use deck_core::{
    panel::{Burst, Checksum, Frame, LINE_BYTES, MAX_LENGTH, Shape, Software, WIDTH, packet},
    selftest::Model,
};
use proptest::prelude::*;

const SHAPE: Shape = Shape { length: 2_170, flip_x: false, flip_y: false };

fn frame(shape: Shape) -> Box<Frame> {
    let mut frame = Box::new(Frame::new());
    frame.start(shape);
    frame
}

/// The bits on the lane, first one first.
fn bits(burst: &Burst<'_>) -> Vec<bool> {
    let words = burst.head.iter().chain(burst.body).chain(&burst.tail);
    words.flat_map(|word| (0..32).map(move |bit| word >> bit & 1 == 1)).collect()
}

/// Waits for the sync byte, reads packets up to the "end of transmission" one, and returns their payloads.
fn receive(burst: &Burst<'_>) -> Vec<Vec<u8>> {
    let bits = bits(burst);
    let zeros = bits.iter().position(|bit| *bit).expect("the lane leaves zero");
    // The sync byte 0xB8 starts with three zeros of its own.
    assert!(zeros - 3 >= 220, "{zeros} bits of zero");
    let bytes: Vec<u8> = bits[zeros - 3..]
        .chunks_exact(8)
        .map(|bits| (0..8).fold(0, |byte, bit| byte | u8::from(bits[bit]) << bit))
        .collect();
    assert_eq!(bytes[0], 0xB8);

    let mut lines = Vec::new();
    let mut rest = &bytes[1..];
    while rest[..4] != [0x08, 0x0F, 0x0F, 0x01] {
        let length = usize::from(u16::from_le_bytes([rest[1], rest[2]]));
        let (whole, after) = rest.split_at(4 + length + 2);
        let payload = &whole[4..4 + length];
        assert_eq!(packet(payload).expect("a line fits a packet").as_slice(), whole);
        lines.push(payload.to_vec());
        rest = after;
    }
    // The last bit was a zero: the lane is held at one for at least 60 ns and 52 bits.
    assert!(rest[4..].len() >= 40 && rest[4..].iter().all(|byte| *byte == 0xFF));
    lines
}

#[test]
fn a_new_frame_has_nothing_to_send() {
    let mut frame = Box::new(Frame::default());
    frame.set(0, 0, [1; 3]);
    assert_eq!((frame.length(), frame.get(0, 0), frame.lines(&(0..9))), (0, None, None));
    assert!(frame.burst(&(0..1), &mut Software).is_none());
}

#[test]
fn a_whole_frame_goes_out_line_by_line() {
    let mut frame = frame(SHAPE);
    let colour = |x: u16, y: u16| [x.to_le_bytes()[0], x.to_be_bytes()[0], u8::try_from(y).expect("60 rows")];
    for (x, y) in (0..SHAPE.length).flat_map(|x| (0..WIDTH).map(move |y| (x, y))) {
        frame.set(x, y, colour(x, y));
    }
    let lines = receive(&frame.burst(&(0..SHAPE.length), &mut Software).expect("the bar has these lines"));
    assert_eq!(lines.len(), 2_170);
    for (x, line) in (0..).zip(lines) {
        assert_eq!(frame.line(x).as_slice(), line);
        let expected: Vec<u8> = iter::once(0x3C).chain((0..WIDTH).flat_map(|y| colour(x, y))).collect();
        assert_eq!(line, expected);
    }
}

#[test]
fn the_shape_turns_the_picture() {
    let shape = Shape { length: 100, flip_x: true, flip_y: true };
    let mut frame = frame(shape);
    frame.set(2, 1, [7, 8, 9]);
    assert_eq!((frame.get(2, 1), frame.get(3, 1)), (Some([7, 8, 9]), Some([0; 3])));
    assert_eq!(frame.lines(&(2..5)), Some(95..98));
    let lines = receive(&frame.burst(&(97..98), &mut Software).expect("the bar has this line"));
    assert_eq!(lines[0][LINE_BYTES + 1 - 6..LINE_BYTES + 1 - 3], [7, 8, 9]);
}

#[test]
fn nothing_outside_the_bar_is_touched() {
    let mut frame = frame(Shape { length: 100, ..SHAPE });
    for (x, y) in [(100, 0), (0, WIDTH), (u16::MAX, u16::MAX)] {
        frame.set(x, y, [255; 3]);
        assert_eq!(frame.get(x, y), None);
    }
    assert_eq!(frame.lines(&(90..500)), Some(90..100));
    assert_eq!(frame.lines(&(100..500)), None);
    assert!(
        frame.burst(&(99..101), &mut Software).is_none() && frame.burst(&(5..5), &mut Software).is_none()
    );
    assert!(
        receive(&frame.burst(&(0..100), &mut Software).expect("the whole bar"))
            .iter()
            .all(|l| l[1..] == [0; LINE_BYTES])
    );
}

#[test]
fn a_bar_longer_than_the_memory_is_cut() {
    assert_eq!(frame(Shape { length: u16::MAX, ..SHAPE }).length(), MAX_LENGTH);
    assert!([Model::A1990, Model::A2141].map(Shape::of).iter().all(|shape| shape.length <= MAX_LENGTH));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn a_column_is_the_same_as_its_pixels(
        x in 0..101_u16,
        column in prop::array::uniform32(any::<[u8; 3]>()),
        flip_x in any::<bool>(),
        flip_y in any::<bool>(),
    ) {
        let column = std::array::from_fn(|y| column[y % 32]);
        let shape = Shape { length: 100, flip_x, flip_y };
        let (mut whole, mut single) = (frame(shape), frame(shape));
        for near in x.saturating_sub(1)..x + 2 {
            // What is around it must stay.
            for y in 0..WIDTH {
                whole.set(near, y, [9; 3]);
                single.set(near, y, [9; 3]);
            }
        }
        whole.column(x, &column);
        for (y, colour) in (0..WIDTH).zip(column) {
            single.set(x, y, colour);
        }
        prop_assert!(
            receive(&whole.burst(&(0..100), &mut Software).expect("the whole bar"))
                == receive(&single.burst(&(0..100), &mut Software).expect("the whole bar"))
        );
    }

    #[test]
    fn any_part_goes_out_whole(start in 0_u16..2_170, length in 1_u16..40, colour in any::<[u8; 3]>()) {
        let part: Range<u16> = start..(start + length).min(SHAPE.length);
        let mut frame = frame(SHAPE);
        frame.set(part.start, 0, colour);
        frame.set(part.end - 1, WIDTH - 1, colour);
        let lines = receive(&frame.burst(&part, &mut Software).expect("the bar has these lines"));
        prop_assert_eq!(lines.len(), part.len());
        prop_assert_eq!(&lines[0][1..4], &colour);
        prop_assert_eq!(&lines[lines.len() - 1][LINE_BYTES - 2..], &colour);
    }
}

#[test]
fn the_checksum_is_the_one_mipi_wants() {
    // The published check value: the sum of the digits 1 to 9. They start in the middle of a word.
    assert_eq!(Software.checksum(&[0x3231_00FF, 0x3635_3433, 0xFF39_3837], 2..11), 0x6F91);
}
