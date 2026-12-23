//! What is packed plays back the same.
#![expect(clippy::arithmetic_side_effects, reason = "a test may panic")]

use deck_core::film::{Film, HEADER, HEIGHT, NoFilm, Picture, Player, WIDTH};
use make_film::{Packer, picture};
use proptest::prelude::*;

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
    // Unpacked it is 1,200 bytes a picture.
    assert!(film.len() < 200 * 40, "{} bytes", film.len());

    let opened = Film::open(&film).expect("a good film");
    assert_eq!((opened.pictures(), opened.rate()), (200, 15));
    let mut player = Player::new();
    player.load(Some(opened));
    for picture in pictures.iter().chain(&pictures) {
        assert_eq!(player.next_picture(), picture);
    }
}

#[test]
fn pixels_are_where_they_were() {
    let mut brightness = vec![0; 4_800];
    for (place, value) in [(0, 255), (80 * 7 + 79, 170), (80 * 59 + 3, 85), (1, 40), (2, 44)] {
        brightness[place] = value;
    }
    let mut picture = picture(&brightness);
    assert_eq!([(0, 0), (79, 7), (3, 59), (1, 0), (2, 0)].map(|(x, y)| picture.grey(x, y)), [3, 2, 1, 0, 1]);
    assert_eq!((picture.grey(80, 0), picture.grey(0, 60)), (0, 0));
    assert_eq!(picture.column(3).last(), Some(1));
    assert_eq!(picture.column(0).next(), Some(3));
    picture.set(0, 0, 2);
    picture.set(80, 60, 3);
    assert_eq!(picture.grey(0, 0), 2);
}

#[test]
fn a_player_can_start_again_or_have_no_film() {
    let film = pack(&[ball(20), ball(21), ball(22)]);
    let mut player = Player::default();
    assert_eq!(player.next_picture(), &Picture::BLACK);
    player.load(Film::open(&film).ok());
    player.next_picture();
    assert_eq!(player.next_picture(), &ball(21));
    player.rewind();
    assert_eq!(player.next_picture(), &ball(20));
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
    fn any_pictures_come_back(noise in prop::collection::vec(prop::collection::vec(0_u8..=255, 4_800), 1..4), repeats in 1_usize..4) {
        let pictures: Vec<_> =
            noise.iter().flat_map(|noise| std::iter::repeat_n(picture(noise), repeats)).collect();
        let film = pack(&pictures);
        let mut player = Player::new();
        player.load(Film::open(&film).ok());
        for picture in &pictures {
            prop_assert_eq!(player.next_picture(), picture);
        }
    }
}
