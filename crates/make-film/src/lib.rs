//! Packs pictures into the film that `deck_core::film` plays.

use deck_core::film::{CRC, HEADER, HEIGHT, LOW_RANGE, MAGIC, Model, Picture, WIDTH, learn, split, walk};

/// Packs pictures one by one.
#[derive(Debug)]
pub struct Packer {
    model: Model,
    last: Picture,
    pictures: u32,
    low: u64,
    range: u32,
    /// The last byte below 255, which a carry can still change, and how many of 255 follow it.
    held: Option<u8>,
    full: usize,
    packed: Vec<u8>,
}

impl Default for Packer {
    fn default() -> Self {
        Self::new()
    }
}

impl Packer {
    /// Before the first picture.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            model: Model::new(),
            last: Picture::BLACK,
            pictures: 0,
            low: 0,
            range: u32::MAX,
            held: None,
            full: 0,
            packed: Vec::new(),
        }
    }

    /// Adds a picture.
    pub fn add(&mut self, picture: &Picture) {
        let mut model = std::mem::take(&mut self.model);
        let last = self.last;
        self.last = walk(&mut model, &last, |chance, layer, x, y| {
            let is_set = picture.grey(x, y) >> layer & 1 == 1;
            let zero = split(self.range, *chance);
            if is_set {
                self.low = self.low.saturating_add(u64::from(zero));
                self.range = self.range.saturating_sub(zero);
            } else {
                self.range = zero;
            }
            learn(chance, is_set);
            while self.range < LOW_RANGE {
                self.range <<= 8;
                self.shift();
            }
            is_set
        });
        self.model = model;
        self.pictures = self.pictures.saturating_add(1);
    }

    /// Moves the top byte out, once no carry can change it any more.
    fn shift(&mut self) {
        let [_, _, _, top, carry, ..] = self.low.to_le_bytes();
        if top == u8::MAX && carry == 0 {
            self.full = self.full.saturating_add(1);
        } else {
            if let Some(held) = self.held {
                self.packed.push(held.wrapping_add(carry));
            }
            let full = std::mem::take(&mut self.full);
            self.packed.extend(std::iter::repeat_n(u8::MAX.wrapping_add(carry), full));
            self.held = Some(top);
        }
        self.low = (self.low & 0x00FF_FFFF) << 8;
    }

    /// The finished film, for this many pictures a second.
    #[must_use]
    pub fn finish(mut self, rate: u32) -> Vec<u8> {
        for _ in 0..5 {
            self.shift();
        }
        while self.packed.last() == Some(&0) {
            self.packed.pop();
        }
        let length = u32::try_from(self.packed.len()).unwrap_or(u32::MAX);
        let mut film = Vec::with_capacity(self.packed.len().saturating_add(HEADER));
        film.extend(MAGIC);
        for word in [self.pictures, length, CRC.checksum(&self.packed), rate] {
            film.extend(word.to_le_bytes());
        }
        film.extend(self.packed);
        film
    }
}

/// A picture from its pixels' brightness, row by row.
#[must_use]
pub fn picture(brightness: &[u8]) -> Picture {
    let mut picture = Picture::BLACK;
    for (y, row) in (0..HEIGHT).zip(brightness.chunks(usize::from(WIDTH))) {
        for (x, brightness) in (0..WIDTH).zip(row) {
            // The middles of the four greys are 0, 85, 170 and 255.
            picture.set(x, y, (brightness / 2).saturating_add(21) / 43);
        }
    }
    picture
}
