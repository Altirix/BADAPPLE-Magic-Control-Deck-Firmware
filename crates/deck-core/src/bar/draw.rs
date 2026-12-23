//! From a view to pixels.

use core::ops::Range;

use super::{
    Canvas, HEIGHT,
    art::{Art, Icon, LETTERS, PIXELS},
    screens::{Item, Place, View},
};

/// A colour: red, green, blue.
pub type Colour = [u8; 3];

const BLACK: Colour = [0; 3];
const MARK: Colour = [161, 161, 170];
/// Radius of an item's corners.
const RADIUS: u16 = 10;
/// Between an icon and the text after it, and from an end to what sits there.
const SPACE: u16 = 12;
const PADDING: u16 = 24;

/// Draws a part of the bar: black, and every item that reaches into it.
pub(super) fn paint(canvas: &mut impl Canvas, view: &View, part: Range<u16>) {
    for x in part.clone() {
        for y in 0..HEIGHT {
            canvas.set(x, y, BLACK);
        }
    }
    for item in view {
        let (start, end) = item.place();
        if start < part.end && part.start < end {
            ground(canvas, item);
            content(canvas, item);
        }
    }
}

fn ground(canvas: &mut impl Canvas, item: &Item) {
    for along in 0..item.width {
        let colour = item.colour_at(along);
        let from_side = along.min(item.width.saturating_sub(along).saturating_sub(1));
        for y in 0..HEIGHT {
            let from_edge = y.min(HEIGHT.saturating_sub(y).saturating_sub(1));
            let shade = mix(BLACK, colour, corner(from_side, from_edge));
            canvas.set(item.x.saturating_add(along), y, shade);
        }
    }
}

/// How much of a pixel a round corner covers, 0 to 255, counted on a grid of 4 by 4 points.
fn corner(from_side: u16, from_edge: u16) -> u8 {
    if from_side >= RADIUS || from_edge >= RADIUS {
        return u8::MAX;
    }
    // In eighths of a pixel, from the centre of the corner's circle to a point.
    let distance = |pixel: u16, point: u16| {
        let place = pixel.saturating_mul(8).saturating_add(point.saturating_mul(2)).saturating_add(1);
        u32::from(RADIUS.saturating_mul(8).saturating_sub(place)).saturating_pow(2)
    };
    let points = (0..16_u16).filter(|point| {
        let sum = distance(from_side, point % 4).saturating_add(distance(from_edge, point / 4));
        sum <= u32::from(RADIUS.saturating_mul(8)).saturating_pow(2)
    });
    u8::try_from(points.count().saturating_mul(16)).unwrap_or(u8::MAX)
}

fn content(canvas: &mut impl Canvas, item: &Item) {
    let icon = item.icon.map(Icon::art);
    let between = if icon.is_some() && !item.text.is_empty() { SPACE } else { 0 };
    let wide = letters(&item.text).chain(icon).fold(between, |sum: u16, art| sum.saturating_add(art.advance));
    let mut x = match item.place {
        Place::Middle => item.width.saturating_sub(wide) / 2,
        Place::Left | Place::Ends { .. } => PADDING,
    };
    if let Some(icon) = icon {
        picture(canvas, item, x, icon);
        x = x.saturating_add(icon.advance).saturating_add(between);
    }
    for letter in letters(&item.text) {
        picture(canvas, item, x, letter);
        x = x.saturating_add(letter.advance);
    }
    if let Place::Ends { last, marks } = item.place {
        let last = last.art();
        picture(canvas, item, item.width.saturating_sub(PADDING).saturating_sub(last.advance), last);
        if marks {
            scale(canvas, item);
        }
    }
}

/// The marks on a slider that has no level: low in the middle, where it rests.
fn scale(canvas: &mut impl Canvas, item: &Item) {
    let apart = item.width.saturating_sub(180) / 7;
    for number in 0..7_u16 {
        let x = apart.saturating_mul(number).saturating_add(90).saturating_add(apart / 2);
        let half = number.abs_diff(3).saturating_mul(2).saturating_add(6);
        for x in x..x.saturating_add(3) {
            for y in (HEIGHT / 2).saturating_sub(half)..(HEIGHT / 2).saturating_add(half) {
                canvas.set(item.x.saturating_add(x), y, MARK);
            }
        }
    }
}

/// The pictures of a text. What the font lacks becomes a question mark.
fn letters(text: &str) -> impl Iterator<Item = Art> + '_ {
    let art = |code: u8| LETTERS.get(usize::from(code.checked_sub(b' ')?)).copied();
    text.chars().filter_map(move |letter| u8::try_from(letter).ok().and_then(art).or_else(|| art(b'?')))
}

/// Draws a letter or an icon that starts `x` along the item.
fn picture(canvas: &mut impl Canvas, item: &Item, x: u16, art: Art) {
    let width = usize::from(art.width);
    let rows = PIXELS.get(art.start..).unwrap_or_default().chunks_exact(width.max(1));
    for (y, row) in (art.top..).zip(rows.take(usize::from(art.height))) {
        for (along, &cover) in (x.saturating_add(art.left)..item.width).zip(row) {
            if cover > 0 {
                let colour = mix(item.colour_at(along), item.ink, cover);
                canvas.set(item.x.saturating_add(along), y, colour);
            }
        }
    }
}

/// Goes from one colour to another, 0 to 255.
fn mix(from: Colour, to: Colour, amount: u8) -> Colour {
    let [red, green, blue] = from;
    let [to_red, to_green, to_blue] = to;
    let one = |from: u8, to: u8| {
        let (to, from) = (u16::from(to), u16::from(from));
        let sum = to.saturating_mul(u16::from(amount));
        let sum = sum.saturating_add(from.saturating_mul(u16::from(u8::MAX.saturating_sub(amount))));
        u8::try_from(sum.saturating_add(127) / 255).unwrap_or(u8::MAX)
    };
    [one(red, to_red), one(green, to_green), one(blue, to_blue)]
}
