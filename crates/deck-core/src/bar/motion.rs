//! What moves on the bar: the lens under the finger, and the glass from one screen to the next.
//!
//! Everything is worked out from the time that has passed, so it looks the same however often the bar is drawn.

use core::ops::Range;

use super::{
    draw::{self, Glass, Glasses, Lens, TO_KNOB},
    screens::{Item, Place, Role, View},
};

/// A change of screens goes in steps, which leaves the display the time to show each.
const STEP_MS: u64 = 50;
/// How far the glass is after each step, in parts of 256: fast at first, then slower.
const STEPS: [u16; 5] = [108, 180, 224, 247, 255];
/// How much of the new screen's text shows then.
const FRESH: [u8; 5] = [0, 0, 51, 136, 221];

/// The lens over a slider's knob, and over anything that is wider than the widest lens.
const KNOB_WIDTH: u16 = 88;
const WIDEST: u16 = 324;
const ON_WIDE: u16 = 160;
/// The parts of a pixel, and of the lens's amount, that motion is counted in.
const PARTS: i32 = 256;
const FULL: i32 = 255 * PARTS;
/// How far a new lens has come when it is first drawn.
const FIRST_MS: u64 = 16;
/// After this long at the latest, a movement is over.
const LONGEST_MS: u64 = 400;

/// Everything the bar shows at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Scene {
    pub(super) view: View,
    pub(super) glasses: Glasses,
    /// How much of the text of a new screen shows, 0 to 255.
    pub(super) fresh: u8,
    pub(super) lens: Option<Lens>,
}

impl Scene {
    /// The part of the bar in which this scene differs from an older one.
    pub(super) fn difference(&self, old: &Self, length: u16) -> Option<Range<u16>> {
        let mut changed = Changed(None);
        for (one, other) in [(self, old), (old, self)] {
            let is_fresh = |item: &&Item| self.fresh != old.fresh && !item.stays;
            for item in one.view.iter().filter(|item| is_fresh(item) || !other.view.contains(item)) {
                changed.add(item.reach());
            }
            for glass in one.glasses.iter().filter(|glass| !other.glasses.contains(glass)) {
                changed.add((glass.x, glass.x.saturating_add(glass.width)));
            }
        }
        if self.lens != old.lens {
            for lens in [self.lens, old.lens].iter().flatten() {
                changed.add(lens.reach());
            }
        } else if let (Some(lens), Some(range)) = (self.lens, &changed.0) {
            // It bends what changed under it.
            let (start, end) = lens.reach();
            if start < range.end && range.start < end {
                changed.add((start, end));
            }
        }
        changed.0.map(|range| range.start..range.end.min(length))
    }
}

struct Changed(Option<Range<u16>>);

impl Changed {
    fn add(&mut self, (start, end): (u16, u16)) {
        let range = self.0.take();
        self.0 = Some(range.map_or(start..end, |range| range.start.min(start)..range.end.max(end)));
    }
}

/// The lens on its way.
#[derive(Clone, Copy, Debug)]
struct Moving {
    /// The item it belongs to.
    on: (u16, u16),
    /// Its middle, its width and its amount, in [`PARTS`].
    middle: i32,
    width: i32,
    amount: i32,
}

impl Moving {
    fn lens(&self) -> Lens {
        let start = self.middle.saturating_sub(self.width / 2) / PARTS;
        Lens {
            x: whole(start),
            width: whole(self.width / PARTS),
            amount: u8::try_from(self.amount / PARTS).unwrap_or(u8::MAX),
        }
    }
}

fn whole(value: i32) -> u16 {
    u16::try_from(value).unwrap_or(0)
}

/// Where a finger is on the bar.
#[derive(Clone, Copy, Debug)]
pub(super) struct Touched {
    pub(super) role: Role,
    pub(super) place: (u16, u16),
    pub(super) x: u16,
}

/// The state of what moves.
#[derive(Clone, Debug, Default)]
pub(super) struct Motion {
    lens: Option<Moving>,
    /// Where the lens was last worked out for.
    at: u64,
    /// The glass the bar has, or is on its way to.
    settled: Option<Glasses>,
    /// Where it comes from, and since when.
    from: Option<(Glasses, u64)>,
}

impl Motion {
    /// The scene for a view, now.
    pub(super) fn scene(&mut self, mut view: View, touched: Option<Touched>, now: u64) -> Scene {
        let passed = now.saturating_sub(self.at);
        self.at = now;
        self.follow(&view, touched, passed);
        let lens = self.lens.map(|lens| lens.lens());
        if let (Some(moving), Some(lens)) = (self.lens, lens) {
            // The lens takes the place of the knob it is on, once it has come to that slider.
            let middle = whole(moving.middle / PARTS);
            for item in view.iter_mut().filter(|item| item.place() == moving.on) {
                let (start, end) = item.place();
                let way = start.saturating_add(TO_KNOB)..=end.saturating_sub(TO_KNOB);
                if let Place::Slider { knob, grip, .. } = &mut item.place
                    && way.contains(&middle)
                {
                    *knob = middle.saturating_sub(start);
                    *grip = lens.amount;
                }
            }
        }
        let (glasses, fresh) = self.change(draw::glasses(&view), now);
        Scene { view, glasses, fresh, lens }
    }

    /// Moves the lens to the finger, or lets it go.
    fn follow(&mut self, view: &View, touched: Option<Touched>, mut passed: u64) {
        let touched = touched.and_then(|touched| {
            let item = view.iter().find(|item| item.place() == touched.place && item.role == touched.role)?;
            (item.role != Role::Nothing).then_some((item, touched.x))
        });
        let (goal, amount) = if let Some((item, x)) = touched {
            (Some(lens_on(item, Some(x))), FULL)
        } else {
            // On a slider it goes back to where the knob rests.
            let on = self.lens.map(|lens| lens.on);
            let slider = view.iter().find(|item| Some(item.place()) == on && item.is_slider());
            (slider.map(|item| lens_on(item, None)), 0)
        };
        if let (None, Some((item, x))) = (&self.lens, touched) {
            // It begins now, not when the bar was last drawn, and on a slider where the knob is.
            passed = passed.min(FIRST_MS);
            let (middle, width) = lens_on(item, (!item.is_slider()).then_some(x));
            self.lens = Some(Moving { on: item.place(), middle, width, amount: 0 });
        }
        let Some(lens) = &mut self.lens else { return };
        if let Some((item, _)) = touched {
            lens.on = item.place();
        }
        if let Some((middle, width)) = goal {
            lens.middle = eased(lens.middle, middle, passed);
            lens.width = eased(lens.width, width, passed);
        }
        lens.amount = eased(lens.amount, amount, passed);
        if touched.is_none() && lens.amount == 0 {
            self.lens = None;
        }
    }

    /// The glass now, and how much of the text shows on it.
    fn change(&mut self, to: Glasses, now: u64) -> (Glasses, u8) {
        let is_moved = self.settled.as_ref().is_some_and(|settled| {
            !settled
                .iter()
                .map(|glass| (glass.x, glass.width))
                .eq(to.iter().map(|glass| (glass.x, glass.width)))
        });
        if is_moved && let Some(settled) = self.settled.take() {
            let (shown, _) = self.between(&settled, now);
            self.from = Some((shown, now));
        }
        let shown = self.between(&to, now);
        self.settled = Some(to);
        shown
    }

    fn between(&mut self, to: &Glasses, now: u64) -> (Glasses, u8) {
        let Some((from, since)) = &self.from else { return (to.clone(), u8::MAX) };
        let step = usize::try_from(now.saturating_sub(*since) / STEP_MS).unwrap_or(usize::MAX);
        let (Some(&part), Some(&fresh)) = (STEPS.get(step), FRESH.get(step)) else {
            self.from = None;
            return (to.clone(), u8::MAX);
        };
        let mut shown = Glasses::new();
        // Each new piece comes from the old one at the same place in the row.
        let olds = from.iter().filter(|glass| !glass.stays).count();
        let news = to.iter().filter(|glass| !glass.stays).count();
        let pieces = olds.max(news);
        for number in 0..pieces {
            let place = |count: usize| number.saturating_mul(count).checked_div(pieces);
            let old = place(olds).and_then(|place| from.iter().filter(|glass| !glass.stays).nth(place));
            let new = place(news).and_then(|place| to.iter().filter(|glass| !glass.stays).nth(place));
            if let (Some(old), Some(new)) = (old, new) {
                let level = if fresh > 0 { new.level } else { (0, new.level.1) };
                let (x, width) = (part_way(old.x, new.x, part), part_way(old.width, new.width, part));
                let added = shown.push(Glass { x, width, level, ..*new });
                debug_assert!(added.is_ok(), "there are no more pieces than before or after");
            }
        }
        for glass in to.iter().filter(|glass| glass.stays) {
            let added = shown.push(*glass);
            debug_assert!(added.is_ok(), "the pieces that stay fit as well");
        }
        (shown, fresh)
    }
}

/// The middle and the width of a lens on an item, in [`PARTS`].
fn lens_on(item: &Item, finger: Option<u16>) -> (i32, i32) {
    let (start, end) = item.place();
    let within = |x: u16, room: u16| x.min(end.saturating_sub(room)).max(start.saturating_add(room));
    let (middle, width) = match (item.place, finger) {
        // One without a level of its own goes with the finger.
        (Place::Slider { has_level: false, .. }, Some(x)) => (within(x, TO_KNOB), KNOB_WIDTH),
        (Place::Slider { knob, .. }, _) => (start.saturating_add(knob), KNOB_WIDTH),
        (_, Some(x)) if item.width > WIDEST => (within(x, ON_WIDE / 2), ON_WIDE),
        _ => (start.saturating_add(item.width / 2), item.width),
    };
    let parts = |value: u16| i32::from(value).saturating_mul(PARTS);
    (parts(middle), parts(width))
}

/// Gets closer to the goal: by a sixty-fourth of the way with every millisecond, and the last pixel at once.
fn eased(value: i32, goal: i32, passed: u64) -> i32 {
    if passed >= LONGEST_MS {
        return goal;
    }
    (0..passed).fold(value, |value, _| {
        let way = goal.saturating_sub(value);
        if way.abs() < PARTS { goal } else { value.saturating_add(way / 64) }
    })
}

/// Between two places, in parts of 256.
fn part_way(from: u16, to: u16, part: u16) -> u16 {
    let (from, to, part) = (i32::from(from), i32::from(to), i32::from(part));
    whole(from.saturating_add(to.saturating_sub(from).saturating_mul(part) / 256))
}
