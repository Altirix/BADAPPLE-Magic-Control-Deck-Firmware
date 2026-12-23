//! Draws every screen of the Touch Bar into `target/bar.bmp`, one under the other.
//!
//! ```powershell
//! cargo run -p deck-core --example bar
//! ```

use std::{fs, io, path::Path};

use deck_core::{
    bar::{Bar, Canvas, Colour, Column, Contact, HEIGHT, Phase, screens::Screen, state::State},
    deck::{Battery, Charge, Host, Pairing},
    keyboard::keymap::Layer,
    link::DeckState,
    selftest::Model,
};

const LENGTH: u16 = 2_170;
const SPACE: usize = 12;

struct Picture(Vec<Vec<Colour>>);

impl Canvas for Picture {
    fn column(&mut self, x: u16, column: &Column) {
        for (row, colour) in self.0.iter_mut().zip(column) {
            if let Some(pixel) = row.get_mut(usize::from(x)) {
                *pixel = *colour;
            }
        }
    }
}

fn main() -> io::Result<()> {
    let battery = Battery {
        percent: Some(64),
        charge: Charge::Discharging,
        voltage_mv: 11_600,
        current_ma: -250,
        input_mv: 0,
        minutes: Some(1_080),
    };
    let charging = Battery {
        charge: Charge::Charging,
        current_ma: 1_000,
        input_mv: 20_000,
        minutes: Some(155),
        ..battery
    };
    let deck =
        DeckState { key_light: 96, battery: Some(battery), host: Some(Host::Dongle), ..State::START.deck };
    let on_charger = DeckState { battery: Some(charging), ..deck };

    let mut rows = Vec::new();
    let mut add = |length, deck, change: fn(&mut Bar)| {
        let mut bar = Bar::new(length);
        bar.deck(deck, 0);
        change(&mut bar);
        rows.extend(draw(&mut bar));
    };
    add(LENGTH, deck, |_| {});
    add(2_008, DeckState { model: Model::A2141, ..deck }, |_| {});
    add(LENGTH, DeckState { layer: Layer::Fn, media_row: true, ..deck }, |_| {});
    add(LENGTH, DeckState { layer: Layer::Numbers, ..deck }, |_| {});
    add(LENGTH, DeckState { caps_lock: true, ..on_charger }, |_| {});
    add(LENGTH, deck, |bar| bar.show(Screen::Menu));
    add(LENGTH, deck, |bar| bar.show(Screen::Media));
    add(LENGTH, deck, |bar| bar.show(Screen::Shortcuts));
    add(LENGTH, deck, |bar| bar.show(Screen::Timer));
    add(LENGTH, deck, |bar| bar.show(Screen::Deck));
    add(LENGTH, deck, |bar| bar.show(Screen::Battery));
    add(LENGTH, on_charger, |bar| bar.show(Screen::Battery));
    add(LENGTH, DeckState { battery: Some(Battery { percent: Some(8), ..battery }), ..deck }, |_| {});
    for pairing in [
        Pairing::Open(Host::Bluetooth),
        Pairing::Open(Host::Dongle),
        Pairing::Passkey { typed: 3 },
        Pairing::Passkey { typed: 6 },
    ] {
        add(LENGTH, DeckState { pairing: Some(pairing), ..deck }, |_| {});
    }
    add(LENGTH, deck, |bar| bar.updating(Some(62), 0));

    // A finger on a key, on both kinds of slider and on a note, and a screen on its way to another.
    for (screen, x) in
        [(Screen::Keys, 490), (Screen::Media, 1_250), (Screen::Deck, 1_150), (Screen::Battery, 1_890)]
    {
        let mut bar = Bar::new(LENGTH);
        bar.deck(deck, 0);
        bar.show(screen);
        bar.touch(Contact { id: 0, x, y: 30, phase: Phase::Down }, 0);
        draw(&mut bar);
        bar.redraw();
        rows.extend(draw_at(&mut bar, 1_000));
    }
    let mut bar = Bar::new(LENGTH);
    bar.deck(deck, 0);
    draw(&mut bar);
    bar.show(Screen::Media);
    for time in [0, 50, 100, 150, 200] {
        bar.redraw();
        rows.extend(draw_at(&mut bar, time));
    }

    let mut bar = Bar::new(LENGTH);
    bar.deck(deck, 0);
    bar.deck(on_charger, 0);
    rows.extend(draw(&mut bar));

    fs::create_dir_all("target")?;
    fs::write(Path::new("target/bar.bmp"), bitmap(&rows))
}

/// Draws a bar, with some room under it.
fn draw(bar: &mut Bar) -> Vec<Vec<Colour>> {
    draw_at(bar, 0)
}

fn draw_at(bar: &mut Bar, now: u64) -> Vec<Vec<Colour>> {
    let mut picture = Picture(vec![vec![[0; 3]; usize::from(LENGTH)]; usize::from(HEIGHT)]);
    bar.draw(&mut picture, now);
    picture.0.extend(vec![vec![[70, 70, 74]; usize::from(LENGTH)]; SPACE]);
    picture.0
}

/// A 24-bit Windows bitmap, rows from the top down.
fn bitmap(rows: &[Vec<Colour>]) -> Vec<u8> {
    let padding = usize::from(LENGTH) % 4;
    let mut pixels = Vec::new();
    for row in rows {
        pixels.extend(row.iter().flat_map(|[red, green, blue]| [*blue, *green, *red]));
        pixels.resize(pixels.len().saturating_add(padding), 0);
    }
    let height = i32::try_from(rows.len()).unwrap_or(0).saturating_neg();
    let size = u32::try_from(pixels.len()).unwrap_or(0);
    let mut file = b"BM".to_vec();
    for value in [size.saturating_add(54), 0, 54, 40, u32::from(LENGTH)] {
        file.extend(value.to_le_bytes());
    }
    file.extend(height.to_le_bytes());
    file.extend([1, 0, 24, 0]);
    for value in [0, size, 0, 0, 0, 0] {
        file.extend(value.to_le_bytes());
    }
    file.extend(pixels);
    file
}
