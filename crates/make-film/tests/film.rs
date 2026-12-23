//! What is packed plays back the same.
#![expect(clippy::arithmetic_side_effects, clippy::indexing_slicing, reason = "a test may panic")]

use deck_core::film::{Film, HEADER, HEIGHT, NoFilm, Picture, Player, WIDTH};
use make_film::{Packer, picture};
use proptest::prelude::*;

const ROW: u128 = (1 << 80) - 1;

fn pack(pictures: &[Picture]) -> Vec<u8> {
    let mut packer = Packer::default();
    for picture in pictures {
        packer.add(picture);
    }
    packer.finish(15)
}

/// A white ball that crosses the picture.
fn ball(at: i32) -> Picture {
    let mut grey = Vec::new();
    for y in 0..i32::from(HEIGHT) {
        for x in 0..i32::from(WIDTH) {
            let is_inside = (x - at % 80).pow(2) + (y - 30).pow(2) < 300;
            grey.push(if is_inside { 235 } else { 16 });
        }
    }
    picture(&grey)
}

#[test]
fn a_moving_shape_packs_small_and_plays_in_a_loop() {
    let pictures: Vec<_> = (0..200).map(ball).collect();
    let film = pack(&pictures);
    // Unpacked it is 600 bytes a picture.
    assert!(film.len() < 200 * 40, "{} bytes", film.len());

    let opened = Film::open(&film).expect("a good film");
    assert_eq!((opened.pictures(), opened.rate()), (200, 15));
    let mut player = Player::new(opened);
    for picture in pictures.iter().chain(&pictures) {
        assert_eq!(player.next_picture(), picture);
    }
}

#[test]
fn pixels_are_where_they_were() {
    let mut grey = vec![0; 4_800];
    grey[0] = 255;
    grey[80 * 7 + 79] = 128;
    grey[80 * 59 + 3] = 127;
    let picture = picture(&grey);
    assert!(picture.is_white(0, 0) && picture.is_white(79, 7));
    assert!(!picture.is_white(3, 59) && !picture.is_white(1, 0));
    assert!(!picture.is_white(200, 0) && !picture.is_white(0, 60));
}

#[test]
fn what_is_not_a_film_is_refused() {
    let film = pack(&[ball(20), ball(21)]);
    assert!(Film::open(&film).is_ok());
    let mut followed = film.clone();
    followed.extend([0xFF; 9]);
    assert_eq!(Film::open(&followed), Film::open(&film));

    assert_eq!(Film::open(&[0xFF; 4_096]), Err(NoFilm), "empty flash");
    assert_eq!(Film::open(&film[..HEADER - 1]), Err(NoFilm));
    assert_eq!(Film::open(&film[..film.len() - 1]), Err(NoFilm));
    assert_eq!(Film::open(&pack(&[])), Err(NoFilm), "no pictures");
    for place in [0, 9, 13, HEADER + 4] {
        let mut damaged = film.clone();
        damaged[place] ^= 0x10;
        assert_eq!(Film::open(&damaged), Err(NoFilm), "byte {place}");
    }
}

proptest! {
    /// Noise is the hardest to pack, and brings out the coder's carries.
    #[test]
    fn any_pictures_come_back(rows in prop::collection::vec(prop::collection::vec(any::<u128>(), 60), 1..6), repeats in 1_usize..4) {
        let mut pictures = Vec::new();
        for rows in &rows {
            let mut picture = Picture::BLACK;
            for (row, bits) in picture.0.iter_mut().zip(rows) {
                *row = bits & ROW;
            }
            pictures.extend(std::iter::repeat_n(picture, repeats));
        }
        let film = pack(&pictures);
        let mut player = Player::new(Film::open(&film).expect("a good film"));
        for picture in &pictures {
            prop_assert_eq!(player.next_picture(), picture);
        }
    }
}
