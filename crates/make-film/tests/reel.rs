//! A film on the bar.
#![expect(clippy::arithmetic_side_effects, clippy::indexing_slicing, reason = "a test may panic")]

use deck_core::{
    bar::{
        Action, Bar, Canvas, Column, Contact, Light, OFF_AFTER_MS, Phase, Reel, SECRET_ON_MS, state::State,
    },
    deck::{Battery, Charge, Host, Pairing},
    film::{Film, HEIGHT, PLACE, ROOM, WIDTH},
    keyboard::keymap::Secret,
    link::DeckState,
    update::RP2354A,
};
use make_film::{Packer, picture};

const LENGTH: u16 = 2_170;
const PLAYING: DeckState = DeckState { secret: Some(Secret::BadApple), ..State::START.deck };

struct Glass(Vec<Column>);

impl Canvas for Glass {
    fn column(&mut self, x: u16, column: &Column) {
        self.0[usize::from(x)] = *column;
    }
}

impl Glass {
    fn new(length: u16) -> Self {
        Self(vec![[[1, 2, 3]; 60]; usize::from(length)])
    }

    /// The number of the picture at a place on the bar.
    fn number(&self, x: usize) -> u8 {
        self.0[x][..8].iter().rev().fold(0, |number, pixel| number << 1 | u8::from(pixel[0] == 255))
    }
}

/// A film of 100 pictures at 10 a second. Each shows its number, from 1, in every column, in the first rows' pixels.
fn film() -> Vec<u8> {
    let mut packer = Packer::new();
    for number in 1..=100_u8 {
        let rows = (0..HEIGHT).map(|y| if y < 8 { number >> y & 1 } else { 0 });
        let brightness: Vec<_> = rows.flat_map(|bit| [bit * 255; 80]).collect();
        packer.add(&picture(&brightness));
    }
    packer.finish(10)
}

fn playing() -> Bar {
    let mut bar = Bar::new(LENGTH);
    bar.deck(PLAYING, 0);
    bar
}

fn touch(bar: &mut Bar, phase: Phase, x: u16, now: u64) {
    bar.touch(Contact { id: 0, x, y: 30, phase }, now);
}

#[test]
fn the_newest_picture_is_in_the_middle_and_goes_to_the_finger() {
    let film = film();
    let mut reel = Reel::default();
    reel.load(Film::open(&film).ok());
    let (mut bar, mut glass) = (playing(), Glass::new(LENGTH));

    assert_eq!(bar.draw_with(&mut reel, &mut glass, 0), Some(0..LENGTH));
    assert_eq!((glass.number(1_085), glass.number(1_085 - 80), glass.number(0)), (1, 0, 0));
    assert_eq!(bar.draw_with(&mut reel, &mut glass, 99), None, "not time yet");
    for tenth in 1..40 {
        assert_eq!(bar.draw_with(&mut reel, &mut glass, tenth * 100), Some(0..LENGTH));
    }
    let middle = [1_085, 1_164, 1_165, 1_084, 1_885, 0, 2_169];
    assert_eq!(middle.map(|x| glass.number(x)), [40, 40, 39, 39, 30, 26, 27]);

    touch(&mut bar, Phase::Down, 300, 4_000);
    bar.draw_with(&mut reel, &mut glass, 4_000);
    assert_eq!((glass.number(1_085 - 80), glass.number(1_085)), (41, 40), "one place on");
    bar.draw_with(&mut reel, &mut glass, 6_000);
    assert_eq!((glass.number(300), glass.number(2_169)), (61, 37));
    // No key of the function row is under the finger.
    touch(&mut bar, Phase::Move, 400, 6_000);
    touch(&mut bar, Phase::Up, 400, 6_000);
    assert_eq!(bar.next_action(6_000), None);
}

#[test]
fn a_held_up_film_goes_on_where_it_was() {
    let film = film();
    let mut reel = Reel::new();
    reel.load(Film::open(&film).ok());
    let (mut bar, mut glass) = (playing(), Glass::new(LENGTH));
    bar.draw_with(&mut reel, &mut glass, 0);
    bar.draw_with(&mut reel, &mut glass, 9_000);
    assert_eq!(glass.number(1_085), 2);
    assert_eq!(bar.draw_with(&mut reel, &mut glass, 9_050), None);
    bar.draw_with(&mut reel, &mut glass, 9_100);
    assert_eq!(glass.number(1_085), 3);
}

#[test]
fn the_function_keys_come_back_and_the_film_starts_again() {
    let film = film();
    let mut reel = Reel::new();
    reel.load(Film::open(&film).ok());
    let (mut bar, mut glass) = (Bar::new(LENGTH), Glass::new(LENGTH));
    bar.deck(State::START.deck, 0);
    bar.draw_with(&mut reel, &mut glass, 0);
    let keys = glass.0.clone();

    // A key held on the bar is let go when the film starts.
    touch(&mut bar, Phase::Down, 220, 0);
    assert!(matches!(bar.next_action(0), Some(Action::Held(Some(_)))));
    bar.deck(PLAYING, 1_000);
    assert_eq!(bar.next_action(1_000), Some(Action::Held(None)));
    for time in [1_000, 1_100, 1_200] {
        bar.draw_with(&mut reel, &mut glass, time);
    }
    assert_eq!(glass.number(1_085), 3);

    // Pairing goes first, and so does a battery that is nearly empty, until it is tapped.
    bar.deck(DeckState { pairing: Some(Pairing::Open(Host::Bluetooth)), ..PLAYING }, 2_000);
    assert_eq!(bar.secret(2_000), None);
    let battery = Battery {
        percent: Some(8),
        charge: Charge::Discharging,
        voltage_mv: 10_900,
        current_ma: -250,
        input_mv: 0,
        minutes: None,
    };
    bar.deck(DeckState { battery: Some(battery), ..PLAYING }, 2_000);
    assert_eq!(bar.secret(2_000), None);
    touch(&mut bar, Phase::Down, 1_000, 2_000);
    touch(&mut bar, Phase::Up, 1_000, 2_000);
    assert_eq!(bar.secret(2_000), Some(Secret::BadApple));

    bar.deck(State::START.deck, 3_000);
    assert_eq!(bar.draw_with(&mut reel, &mut glass, 5_000), Some(0..LENGTH));
    let is_back = glass.0 == keys;
    assert!(is_back, "the function keys are back");
    bar.deck(PLAYING, 6_000);
    bar.draw_with(&mut reel, &mut glass, 6_000);
    assert_eq!(glass.number(1_085), 1);
}

#[test]
fn without_a_film_the_bar_says_so() {
    let mut reel = Reel::new();
    let (mut bar, mut glass) = (Bar::new(LENGTH), Glass::new(LENGTH));
    bar.deck(State::START.deck, 0);
    bar.draw_with(&mut reel, &mut glass, 0);
    let keys = glass.0.clone();
    bar.deck(PLAYING, 0);
    assert!(bar.draw_with(&mut reel, &mut glass, 1_000).is_some());
    let is_note = glass.0 != keys;
    assert!(is_note, "it tells that there is no film");
    touch(&mut bar, Phase::Down, 220, 1_000);
    assert_eq!(bar.next_action(1_000), None);
}

#[test]
fn a_film_keeps_the_bar_on_for_a_while() {
    let bar = playing();
    assert!(matches!(bar.light(OFF_AFTER_MS + 1), Light::On(level) if bar.light(0) == Light::On(level)));
    assert_eq!(bar.light(SECRET_ON_MS), Light::Off);
}

#[test]
fn both_bars_are_filled() {
    let film = film();
    for length in [LENGTH, 2_008] {
        let mut reel = Reel::new();
        reel.load(Film::open(&film).ok());
        let (mut bar, mut glass) = (Bar::new(length), Glass::new(length));
        bar.deck(PLAYING, 0);
        for tenth in 0..60 {
            bar.draw_with(&mut reel, &mut glass, tenth * 100);
        }
        for x in [0, length - 1] {
            touch(&mut bar, Phase::Down, x, 6_000);
            bar.draw_with(&mut reel, &mut glass, 8_000);
            bar.redraw();
        }
        assert!((0..usize::from(length)).all(|x| glass.number(x) > 0), "{length}");
    }
}

#[test]
fn the_film_is_behind_the_programs() {
    assert_eq!(PLACE, RP2354A.next + RP2354A.next_size());
    assert_eq!((PLACE + ROOM, u32::from(WIDTH)), (0x20_0000, 80));
}
