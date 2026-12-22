//! The pictures for trying the display.

use deck_core::{
    panel::{LENGTH, WIDTH, packet},
    test_card::Card,
};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];

#[test]
fn every_line_of_every_card_fits_a_packet() {
    for card in Card::ALL {
        for along in 0..LENGTH {
            let line = card.line(along);
            assert_eq!(line[0], 0x3C);
            assert_eq!(line[1..4], card.pixel(along, 0));
            assert_eq!(line[178..], card.pixel(along, WIDTH - 1));
            assert!(packet(&line).is_some());
        }
    }
}

#[test]
fn thirds_are_red_green_and_blue() {
    let colours = [0, 723, 724, 1_447, 1_448, 2_169].map(|along| Card::Thirds.pixel(along, 30));
    assert_eq!(colours, [RED, RED, GREEN, GREEN, BLUE, BLUE]);
}

#[test]
fn the_gradient_goes_from_black_to_white() {
    assert_eq!(Card::Gradient.pixel(0, 0), BLACK);
    assert_eq!(Card::Gradient.pixel(LENGTH - 1, 0), WHITE);
    assert!((1..LENGTH).all(|along| Card::Gradient.pixel(along, 0) >= Card::Gradient.pixel(along - 1, 0)));
}

#[test]
fn checks_alternate_both_ways() {
    let colours = [(0, 0), (9, 9), (10, 0), (0, 10), (10, 10)].map(|(a, b)| Card::Checks.pixel(a, b));
    assert_eq!(colours, [WHITE, WHITE, BLACK, BLACK, WHITE]);
}

#[test]
fn the_ruler_marks_hundreds_and_edges() {
    let colours = [(500, 5), (100, 5), (101, 5), (101, 0), (101, 59)].map(|(a, b)| Card::Ruler.pixel(a, b));
    assert_eq!(colours, [RED, WHITE, BLACK, GREEN, GREEN]);
}
