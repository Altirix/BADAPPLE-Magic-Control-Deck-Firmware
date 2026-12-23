//! From a view to pixels.
//!
//! The bar is drawn column by column, which is also how the display takes it. Each column is made of the pieces of
//! [`Glass`], then flat shapes, then letters and icons, and last the [`Lens`], which bends what is under it.

use core::ops::Range;

use heapless::Vec;

use super::{
    Canvas, HEIGHT,
    art::{Art, Icon, LENS, LETTERS, PILL, PIXELS},
    motion::Scene,
    screens::{AMBER, GAP, INK, Item, Mark, Place, Share, View},
};

/// A colour: red, green, blue.
pub type Colour = [u8; 3];
/// One column of the bar's pixels, from the top down.
pub type Column = [Colour; ROWS];

/// [`HEIGHT`] as a length.
const ROWS: usize = 60;
const _: () = assert!(ROWS == 60 && HEIGHT == 60, "a column is as high as the bar");
const MIDDLE: u16 = HEIGHT / 2;

const BLACK: Colour = [0; 3];
/// The glass itself.
const BODY: Colour = [27, 27, 30];
/// How much a white piece of glass covers, and lines and marks on the glass.
const WHITE: u8 = 219;
const FAINT: u8 = 41;
const HALF: u8 = 128;
const SELECTED: u8 = 61;
const TRACK: Colour = [200, 200, 206];
const KNOB: Colour = [246, 248, 252];

/// Columns of a piece of glass's end in [`PILL`]. The last one is its straight part.
const PILL_END: u16 = 27;
/// The same for [`LENS`], where the shadow comes first.
const LENS_END: u16 = 30;
pub(super) const SHADOW: u16 = 14;
/// How far the lens bends at most, in columns.
const BEND: i32 = 21;

/// Between an icon and the text after it, and from an end to what sits there.
const SPACE: u16 = 12;
const PADDING: u16 = 28;
const SLIDER_PADDING: u16 = 22;
/// From a slider's end to its track, and to the middle of its knob.
const TO_TRACK: u16 = 72;
pub(super) const TO_KNOB: u16 = 92;

/// One piece of glass, which one or more items share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Glass {
    pub(super) x: u16,
    pub(super) width: u16,
    /// How far it is filled from the left, and in which colour.
    pub(super) level: (u16, Colour),
    pub(super) is_white: bool,
    /// It is not part of a screen, and stays when that changes.
    pub(super) stays: bool,
}

pub(super) type Glasses = Vec<Glass, 20>;

/// The glass under a view.
pub(super) fn glasses(view: &View) -> Glasses {
    let mut glasses = Glasses::new();
    for item in view {
        let (_, end) = item.place();
        match glasses.last_mut() {
            Some(last) if item.glass != Share::Own => last.width = end.saturating_sub(last.x),
            _ => {
                let glass = Glass {
                    x: item.x,
                    width: item.width,
                    level: item.fill,
                    is_white: item.mark == Mark::White,
                    stays: item.stays,
                };
                let added = glasses.push(glass);
                debug_assert!(added.is_ok(), "there is no more glass than items");
            }
        }
    }
    glasses
}

/// The glass under a finger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Lens {
    pub(super) x: u16,
    pub(super) width: u16,
    /// How far it is there, 0 to 255.
    pub(super) amount: u8,
}

impl Lens {
    /// Where it changes the picture.
    pub(super) const fn reach(self) -> (u16, u16) {
        let end = self.x.saturating_add(self.width).saturating_add(SHADOW);
        (self.x.saturating_sub(SHADOW), end)
    }
}

/// A flat shape on the glass, its ends round or straight.
#[derive(Clone, Copy, Debug)]
struct Shape {
    x: u16,
    width: u16,
    /// Its middle, and from there to its edge.
    y: u16,
    half: u16,
    is_round: bool,
    colour: Colour,
    amount: u8,
}

impl Shape {
    const fn bar(x: u16, width: u16, half: u16, colour: Colour, amount: u8) -> Self {
        Self { x, width, y: MIDDLE, half, is_round: true, colour, amount }
    }

    fn draw(&self, column: &mut Column, x: u16) {
        let Some(along) = x.checked_sub(self.x).filter(|along| *along < self.width) else { return };
        // Half its height here, in 32 parts to a pixel: at a round end from four places inside the column.
        let from_end = along.min(self.width.saturating_sub(along).saturating_sub(1));
        let half = if self.is_round && from_end < self.half {
            let radius = u32::from(self.half).saturating_mul(8);
            let place = u32::from(from_end).saturating_mul(8);
            [1, 3, 5, 7].iter().fold(0, |sum: u32, point| {
                let away = radius.saturating_sub(place).saturating_sub(*point);
                sum.saturating_add(radius.pow(2).saturating_sub(away.pow(2)).isqrt())
            })
        } else {
            u32::from(self.half).saturating_mul(32)
        };
        let rows = self.y.saturating_sub(self.half)..self.y.saturating_add(self.half);
        for (y, pixel) in (0_u16..).zip(column).skip(usize::from(rows.start)).take(rows.len()) {
            let away = y.saturating_mul(2).saturating_add(1).abs_diff(self.y.saturating_mul(2));
            let inside = half.saturating_add(16).saturating_sub(u32::from(away).saturating_mul(16)).min(32);
            if inside > 0 {
                let cover = u32::from(self.amount).saturating_mul(inside) / 32;
                *pixel = mix(*pixel, self.colour, u8::try_from(cover).unwrap_or(u8::MAX));
            }
        }
    }
}

/// A letter or an icon in its place.
#[derive(Clone, Copy, Debug)]
struct Sign {
    /// Its first column.
    x: u16,
    art: Art,
    ink: Colour,
    amount: u8,
}

impl Sign {
    fn draw(&self, column: &mut Column, x: u16) {
        let Some(along) = x.checked_sub(self.x).filter(|along| *along < self.art.width) else { return };
        let height = usize::from(self.art.height);
        let start = self.art.start.saturating_add(usize::from(along).saturating_mul(height));
        let covers = PIXELS.get(start..).unwrap_or_default().iter().take(height);
        for (pixel, &cover) in column.iter_mut().skip(usize::from(self.art.top)).zip(covers) {
            if cover > 0 {
                *pixel = mix(*pixel, self.ink, part_of(cover, self.amount));
            }
        }
    }
}

/// How far a column of glass is filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filled {
    Not,
    Partly,
    Whole,
}

/// Draws columns of a scene, without its lens.
struct Painter<'a> {
    glasses: &'a Glasses,
    shapes: Vec<Shape, 40>,
    /// From left to right.
    signs: Vec<Sign, 128>,
    /// The last straight column of glass: the next one is mostly the same.
    last: Option<(Glass, Filled, Column)>,
}

impl<'a> Painter<'a> {
    fn new(scene: &'a Scene) -> Self {
        let mut painter = Self { glasses: &scene.glasses, shapes: Vec::new(), signs: Vec::new(), last: None };
        for item in &scene.view {
            let amount = if item.stays { u8::MAX } else { scene.fresh };
            if amount > 0 {
                painter.shapes(item, amount);
                painter.signs(item, amount);
            }
        }
        painter
    }

    fn shape(&mut self, shape: Shape) {
        let added = self.shapes.push(shape);
        debug_assert!(added.is_ok(), "the shapes of every screen fit");
    }

    fn shapes(&mut self, item: &Item, amount: u8) {
        if item.glass == Share::Divided {
            let x = item.x.saturating_sub(GAP / 2).saturating_sub(1);
            let line = Shape::bar(x, 2, 11, INK, part_of(FAINT, amount));
            self.shape(Shape { is_round: false, ..line });
        }
        if item.mark == Mark::Selected {
            let (x, width) = (item.x.saturating_add(4), item.width.saturating_sub(8));
            self.shape(Shape::bar(x, width, 23, INK, part_of(SELECTED, amount)));
        }
        match item.place {
            Place::Middle | Place::Left => {}
            Place::Dots { filled } => {
                for dot in 0..6_u16 {
                    // In two groups of three, as the computer shows them.
                    let middle = dot.saturating_mul(68).saturating_add(if dot > 2 { 78 } else { 62 });
                    let (radius, cover) = if dot < u16::from(filled) { (10, u8::MAX) } else { (7, 77) };
                    let x = item.x.saturating_add(middle).saturating_sub(radius);
                    self.shape(Shape::bar(x, radius.saturating_mul(2), radius, INK, part_of(cover, amount)));
                }
            }
            Place::Slider { has_level, knob, grip, .. } => {
                let start = item.x.saturating_add(TO_TRACK);
                let length = item.width.saturating_sub(TO_TRACK.saturating_mul(2));
                self.shape(Shape::bar(start, length, 5, INK, part_of(FAINT, amount)));
                let knob = item.x.saturating_add(knob);
                if has_level {
                    let length = knob.saturating_sub(start);
                    self.shape(Shape::bar(start, length, 5, TRACK, amount));
                } else {
                    let apart = length.saturating_sub(34) / 8;
                    for mark in 0..9_u16 {
                        let x = start.saturating_add(16).saturating_add(apart.saturating_mul(mark));
                        let mark = Shape::bar(x, 2, 3, INK, part_of(HALF, amount));
                        self.shape(Shape { y: 47, is_round: false, ..mark });
                    }
                }
                let cover = part_of(u8::MAX.saturating_sub(grip), amount);
                self.shape(Shape::bar(knob.saturating_sub(30), 60, 19, KNOB, cover));
            }
        }
    }

    fn signs(&mut self, item: &Item, amount: u8) {
        let icon = item.icon.map(Icon::art);
        let between = if icon.is_some() && !item.text.is_empty() { SPACE } else { 0 };
        let wide = letters(&item.text).chain(icon).fold(between, |sum, art| sum.saturating_add(art.advance));
        let (_, end) = item.place();
        let mut x = item.x.saturating_add(match item.place {
            Place::Middle | Place::Dots { .. } => item.width.saturating_sub(wide) / 2,
            Place::Left => PADDING,
            Place::Slider { .. } => SLIDER_PADDING,
        });
        let mut add = |x: u16, art: Art, ink| {
            let x = x.saturating_add(art.left);
            // What does not fit is left out.
            if x.saturating_add(art.width) <= end {
                let added = self.signs.push(Sign { x, art, ink, amount });
                debug_assert!(added.is_ok(), "the letters of every screen fit");
            }
        };
        if let Some(icon) = icon {
            add(x, icon, if item.mark == Mark::Alarming { AMBER } else { item.ink });
            x = x.saturating_add(icon.advance).saturating_add(between);
        }
        for letter in letters(&item.text) {
            add(x, letter, item.ink);
            x = x.saturating_add(letter.advance);
        }
        if let Place::Slider { last, .. } = item.place {
            let last = last.art();
            add(end.saturating_sub(SLIDER_PADDING).saturating_sub(last.advance), last, item.ink);
        }
    }

    fn column(&mut self, x: u16) -> Column {
        let mut column = self.ground(x);
        for shape in &self.shapes {
            shape.draw(&mut column, x);
        }
        // No letter reaches further than under the next one.
        let next = self.signs.partition_point(|sign| sign.x <= x);
        for sign in self.signs.get(next.saturating_sub(2)..next).unwrap_or_default() {
            sign.draw(&mut column, x);
        }
        column
    }

    fn ground(&mut self, x: u16) -> Column {
        let mut column = [BLACK; ROWS];
        let mut under = self
            .glasses
            .iter()
            .filter(|glass| x.checked_sub(glass.x).is_some_and(|along| along < glass.width));
        let Some(&glass) = under.next() else { return column };
        let along = x.saturating_sub(glass.x);
        let filled = glass.filled(along);
        let is_plain = glass.end_distance(along) == PILL_END && filled != Filled::Partly;
        match self.last {
            Some((last, last_filled, last_column)) if is_plain && last == glass && last_filled == filled => {
                column = last_column;
            }
            _ => {
                glass.draw(&mut column, along);
                if is_plain {
                    self.last = Some((glass, filled, column));
                }
            }
        }
        // While a screen changes, pieces of glass move through each other.
        for glass in under {
            glass.draw(&mut column, x.saturating_sub(glass.x));
        }
        column
    }
}

impl Glass {
    /// How far it is to the nearer end, as far as that matters.
    fn end_distance(&self, along: u16) -> u16 {
        along.min(self.width.saturating_sub(along).saturating_sub(1)).min(PILL_END)
    }

    const fn filled(&self, along: u16) -> Filled {
        let (level, _) = self.level;
        if along >= level.saturating_add(3) || level == 0 {
            Filled::Not
        } else if along < level {
            Filled::Whole
        } else {
            Filled::Partly
        }
    }

    fn draw(&self, column: &mut Column, along: u16) {
        let filled = self.filled(along);
        let (level, colour) = self.level;
        let past = u32::from(along.saturating_sub(level));
        let start = usize::from(self.end_distance(along)).saturating_mul(ROWS).saturating_mul(2);
        let edges = PILL.get(start..).unwrap_or_default().as_chunks().0;
        for ((y, pixel), &[cover, light]) in (0_u32..).zip(column).zip(edges) {
            if cover == 0 {
                continue;
            }
            // Brighter at the top, darker at the bottom.
            let body = BODY.map(|part| shade(part, 1_180_u32.saturating_sub(y.saturating_mul(6))));
            let level = || colour.map(|part| shade(part, 1_080_u32.saturating_sub(y.saturating_mul(8) / 3)));
            let mut glass = match filled {
                Filled::Not => body,
                Filled::Whole => level(),
                Filled::Partly => {
                    // Like a liquid: it stands higher at the edges, by up to two and a half columns.
                    let away = y.saturating_mul(2).saturating_add(1).abs_diff(60);
                    let edge = away.saturating_mul(away).saturating_mul(640) / 3_600;
                    let inside = edge.saturating_sub(past.saturating_mul(256)).min(255);
                    mix(body, level(), u8::try_from(inside).unwrap_or(u8::MAX))
                }
            };
            if self.is_white {
                glass = mix(glass, INK, WHITE);
            }
            *pixel = mix(*pixel, glass.map(|part| part.saturating_add(light)), cover);
        }
    }
}

/// Columns of a scene that the lens needs more than once.
struct Under {
    columns: [Column; Self::ROOM],
    /// Which column each one is.
    places: [Option<u16>; Self::ROOM],
}

impl Under {
    /// More than one column of the lens needs. A column has its fixed place in here.
    const ROOM: usize = 32;

    const fn new() -> Self {
        Self { columns: [[BLACK; ROWS]; Self::ROOM], places: [None; Self::ROOM] }
    }

    fn load(&mut self, painter: &mut Painter<'_>, x: u16) {
        let at = usize::from(x) % Self::ROOM;
        if let (Some(column), Some(place)) = (self.columns.get_mut(at), self.places.get_mut(at))
            && *place != Some(x)
        {
            *column = painter.column(x);
            *place = Some(x);
        }
    }

    /// The colour at a place, in 64 parts to a pixel, mixed from the four pixels around it.
    fn at(&self, x: i32, y: i32) -> [u32; 3] {
        let (x, y) = (x.unsigned_abs(), y.unsigned_abs());
        let column = |x: u32| {
            let at = usize::try_from(x).unwrap_or(0) % Self::ROOM;
            self.columns.get(at).unwrap_or(&[BLACK; ROWS])
        };
        let (left, right) = (column(x / 64), column((x / 64).saturating_add(1)));
        let row = usize::try_from(y / 64).unwrap_or(0);
        let pixel = |column: &Column, row: usize| column.get(row).copied().unwrap_or(BLACK).map(u32::from);
        let two = |from: [u32; 3], to: [u32; 3], part: u32| {
            let ([red, green, blue], [to_red, to_green, to_blue]) = (from, to);
            let one = |from: u32, to: u32| {
                from.wrapping_mul(64_u32.wrapping_sub(part)).wrapping_add(to.wrapping_mul(part))
            };
            [one(red, to_red), one(green, to_green), one(blue, to_blue)]
        };
        let above = two(pixel(left, row), pixel(right, row), x % 64);
        let row = row.saturating_add(1);
        let below = two(pixel(left, row), pixel(right, row), x % 64);
        two(above, below, y % 64).map(|sum| sum / 4_096)
    }
}

impl Lens {
    /// Draws a column of the lens over what is there. `length` is the bar's.
    fn draw(self, column: &mut Column, x: u16, painter: &mut Painter<'_>, under: &mut Under, length: u16) {
        let (start, end) = self.reach();
        if self.amount == 0 || !(start..end).contains(&x) {
            return;
        }
        // From the end of the shadow. The bar may end before it does.
        let from_left = x.saturating_add(SHADOW).saturating_sub(self.x);
        let from_right = end.saturating_sub(x).saturating_sub(1);
        let from_end = from_left.min(from_right).min(LENS_END.saturating_add(SHADOW));
        let skip = usize::from(from_end).saturating_mul(ROWS).saturating_mul(5);
        let shape = LENS.get(skip..).unwrap_or_default().as_chunks().0;

        // It makes things larger: a place in it shows one that is nearer to its middle. 64 parts are a pixel.
        let amount = i32::from(self.amount);
        let nearer = 256_i32.saturating_sub(amount.saturating_mul(44) / 255);
        let from_middle = |place: i32, middle: i32| place.saturating_sub(middle).saturating_mul(nearer) / 256;
        let middle =
            i32::from(self.x).saturating_mul(64).saturating_add(i32::from(self.width).saturating_mul(32));
        let place = i32::from(x).saturating_mul(64).saturating_add(32);
        let shown = middle.saturating_add(from_middle(place, middle)).saturating_sub(32);
        let last = i32::from(length).saturating_sub(2).saturating_mul(64);
        let inward = if from_left <= from_right { 1 } else { -1 };
        if from_end >= SHADOW {
            // Only the round ends bend to the side.
            let bend = if from_end < LENS_END.saturating_add(SHADOW) { BEND } else { 0 };
            let (one, two) = (shown, shown.saturating_add(bend.saturating_mul(inward).saturating_mul(64)));
            let (from, to) = (one.min(two).clamp(0, last) / 64, one.max(two).clamp(0, last) / 64);
            for x in from..=to.saturating_add(1) {
                under.load(painter, u16::try_from(x).unwrap_or(0));
            }
        }

        let is_there = u8::try_from(u16::from(self.amount).saturating_mul(8) / 5).unwrap_or(u8::MAX);
        for ((y, pixel), &[cover, light, shadow, side, down]) in (0_i32..).zip(column).zip(shape) {
            *pixel = mix(*pixel, BLACK, part_of(shadow, self.amount));
            if cover == 0 {
                continue;
            }
            let bent = |eighths: u8| i32::from(eighths).saturating_mul(8).saturating_mul(amount) / 255;
            let shown = shown.saturating_add(bent(side).saturating_mul(inward)).clamp(0, last);
            let place = y.saturating_mul(64).saturating_add(32);
            let row = from_middle(place, 1_920).saturating_add(1_888);
            let down = if y < 30 { bent(down) } else { bent(down).saturating_neg() };
            let light = u32::from(part_of(light, self.amount)).saturating_add(16);
            let glass = under.at(shown, row.saturating_add(down).clamp(0, 58 * 64)).map(|part| {
                let bright = (part.saturating_mul(271) / 256).saturating_add(light);
                u8::try_from(bright).unwrap_or(u8::MAX)
            });
            *pixel = mix(*pixel, glass, part_of(cover, is_there));
        }
    }
}

/// Draws a part of a scene. `length` is the bar's.
pub(super) fn paint(canvas: &mut impl Canvas, scene: &Scene, part: Range<u16>, length: u16) {
    let mut painter = Painter::new(scene);
    let mut under = Under::new();
    for x in part {
        let mut column = painter.column(x);
        if let Some(lens) = scene.lens {
            lens.draw(&mut column, x, &mut painter, &mut under, length);
        }
        canvas.column(x, &column);
    }
}

/// The pictures of a text. What the font lacks becomes a question mark.
fn letters(text: &str) -> impl Iterator<Item = Art> + '_ {
    let art = |code: u8| LETTERS.get(usize::from(code.checked_sub(b' ')?)).copied();
    text.chars().filter_map(move |letter| u8::try_from(letter).ok().and_then(art).or_else(|| art(b'?')))
}

/// A colour's part in thousandths.
fn shade(part: u8, thousandths: u32) -> u8 {
    u8::try_from(u32::from(part).saturating_mul(thousandths) / 1_000).unwrap_or(u8::MAX)
}

/// A part of a part, both 0 to 255.
fn part_of(part: u8, amount: u8) -> u8 {
    match (part, amount) {
        (0, _) | (_, 0) => 0,
        (part, u8::MAX) => part,
        _ => mix_one(0, part, amount),
    }
}

/// Goes from one colour to another, 0 to 255.
fn mix(from: Colour, to: Colour, amount: u8) -> Colour {
    match amount {
        0 => from,
        u8::MAX => to,
        _ => {
            let ([red, green, blue], [to_red, to_green, to_blue]) = (from, to);
            [mix_one(red, to_red, amount), mix_one(green, to_green, amount), mix_one(blue, to_blue, amount)]
        }
    }
}

fn mix_one(from: u8, to: u8, amount: u8) -> u8 {
    let amount = u32::from(amount);
    // No sum here is larger than 255 times 255.
    let sum = u32::from(from).wrapping_mul(255_u32.wrapping_sub(amount));
    let sum = sum.wrapping_add(u32::from(to).wrapping_mul(amount));
    u8::try_from(sum.wrapping_add(127) / 255).unwrap_or(u8::MAX)
}
