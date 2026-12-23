//! The pictures for trying the display.

use deck_core::{
    panel::{Frame, Shape, WIDTH},
    selftest::Model,
    test_card::Card,
};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];

/// The A1990's bar.
const LENGTH: u16 = 2_170;

#[test]
fn a_card_fills_the_frame() {
    let mut frame = Box::new(Frame::new());
    for model in [Model::A1990, Model::A2141] {
        let shape = Shape::of(model);
        frame.start(shape);
        for card in Card::ALL {
            card.draw(&mut frame);
            for (x, y) in (0..shape.length).flat_map(|x| [(x, 0), (x, 31), (x, WIDTH - 1)]) {
                assert_eq!(frame.get(x, y), Some(card.pixel(x, y, shape.length)));
            }
        }
    }
}

#[test]
fn thirds_are_red_green_and_blue() {
    let colours = [0, 723, 724, 1_447, 1_448, 2_169].map(|along| Card::Thirds.pixel(along, 30, LENGTH));
    assert_eq!(colours, [RED, RED, GREEN, GREEN, BLUE, BLUE]);
}

#[test]
fn the_gradient_goes_from_black_to_white() {
    assert_eq!(Card::Gradient.pixel(0, 0, LENGTH), BLACK);
    assert_eq!(Card::Gradient.pixel(LENGTH - 1, 0, LENGTH), WHITE);
    assert!((1..LENGTH).all(|along| Card::Gradient.pixel(along, 0, LENGTH) >= Card::Gradient.pixel(along - 1, 0, LENGTH)));
}

#[test]
fn checks_alternate_both_ways() {
    let colours = [(0, 0), (9, 9), (10, 0), (0, 10), (10, 10)].map(|(a, b)| Card::Checks.pixel(a, b, LENGTH));
    assert_eq!(colours, [WHITE, WHITE, BLACK, BLACK, WHITE]);
}

#[test]
fn the_ruler_marks_hundreds_and_edges() {
    let colours =
        [(500, 5), (100, 5), (101, 5), (101, 0), (101, 59)].map(|(a, b)| Card::Ruler.pixel(a, b, LENGTH));
    assert_eq!(colours, [RED, WHITE, BLACK, GREEN, BLUE]);
}
