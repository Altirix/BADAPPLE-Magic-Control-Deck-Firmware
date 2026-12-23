//! Which finger is which from one report to the next, and which of them is a palm or a resting thumb.

use heapless::Vec;

use super::{motion::length, settings::MM};
use crate::applespi::{MAX_FINGERS, Touches};

/// A contact this long is a palm.
const PALM_SIZE: i16 = 1_600;
/// Further than this between two reports is another finger.
const JUMP: i32 = 20 * MM;
/// A thumb rests at least this far below the other fingers.
const THUMB_GAP: i32 = 30 * MM;
/// A resting thumb moves less than this.
const THUMB_TRAVEL: i32 = 3 * MM;

/// A contact with the pad.
#[derive(Clone, Copy, Debug)]
pub(super) struct Contact {
    /// Where it is.
    pub(super) at: (i32, i32),
    /// How far it moved since the last report.
    pub(super) delta: (i32, i32),
    /// Where it landed.
    pub(super) start: (i32, i32),
    /// The furthest it has been from there.
    pub(super) travel: i32,
    /// Force.
    pub(super) pressure: i32,
    /// Once a palm, always a palm.
    palm: bool,
    /// Landed while typing. It counts once it has clearly moved.
    pub(super) doubtful: bool,
    resting: bool,
}

impl Contact {
    /// Whether it is a finger that means something.
    pub(super) const fn counts(&self) -> bool {
        !self.palm && !self.doubtful && !self.resting
    }
}

/// The contacts of the latest report.
#[derive(Clone, Debug, Default)]
pub(super) struct Contacts(Vec<Contact, MAX_FINGERS>);

impl Contacts {
    /// Takes a report. New contacts are doubtful if `typing`, until they have moved by `settle`.
    pub(super) fn update(&mut self, touches: &Touches, typing: bool, settle: i32) {
        let mut before = core::mem::take(&mut self.0);
        for finger in &touches.fingers {
            let at = (i32::from(finger.x), i32::from(finger.y));
            let mut contact = nearest(&before, at).map_or(
                Contact {
                    at,
                    delta: (0, 0),
                    start: at,
                    travel: 0,
                    pressure: 0,
                    palm: false,
                    doubtful: typing,
                    resting: false,
                },
                |index| before.swap_remove(index),
            );
            contact.delta = minus(at, contact.at);
            contact.at = at;
            contact.travel = contact.travel.max(length(minus(at, contact.start)));
            contact.pressure = i32::from(finger.pressure);
            contact.palm |= finger.size >= PALM_SIZE;
            contact.doubtful &= contact.travel < settle;
            // There is room: a report has no more fingers than this holds.
            if self.0.push(contact).is_err() {
                break;
            }
        }
        self.find_thumb();
    }

    fn find_thumb(&mut self) {
        let fingers = || self.0.iter().filter(|contact| !contact.palm);
        let lowest_other = |of: &Contact| {
            fingers().filter(|other| other.at != of.at).map(|other| other.at.1).min().unwrap_or(i32::MIN)
        };
        let resting: Vec<bool, MAX_FINGERS> = self
            .0
            .iter()
            .map(|contact| {
                contact.travel < THUMB_TRAVEL
                    && lowest_other(contact).saturating_sub(contact.at.1) >= THUMB_GAP
            })
            .collect();
        for (contact, resting) in self.0.iter_mut().zip(resting) {
            contact.resting = resting;
        }
    }

    /// The fingers that mean something.
    pub(super) fn fingers(&self) -> impl Iterator<Item = &Contact> + Clone {
        self.0.iter().filter(|contact| contact.counts())
    }

    /// The force of all but the palms.
    pub(super) fn force(&self) -> i32 {
        self.0
            .iter()
            .filter(|contact| !contact.palm)
            .fold(0, |sum: i32, contact| sum.saturating_add(contact.pressure))
    }

    /// The average movement of the fingers.
    pub(super) fn delta(&self) -> (i32, i32) {
        average(self.fingers().map(|finger| finger.delta))
    }

    /// The movement of the finger that moved most.
    pub(super) fn fastest(&self) -> (i32, i32) {
        self.fingers().map(|finger| finger.delta).max_by_key(|delta| length(*delta)).unwrap_or_default()
    }

    /// By how much the fingers moved away from their middle since the last report, on average.
    pub(super) fn spread_change(&self) -> i32 {
        let before = self.fingers().map(|finger| minus(finger.at, finger.delta));
        spread(self.fingers().map(|finger| finger.at)).saturating_sub(spread(before))
    }
}

fn spread(points: impl Iterator<Item = (i32, i32)> + Clone) -> i32 {
    let middle = average(points.clone());
    average(points.map(|point| (length(minus(point, middle)), 0))).0
}

fn nearest(contacts: &[Contact], at: (i32, i32)) -> Option<usize> {
    contacts
        .iter()
        .map(|contact| length(minus(at, contact.at)))
        .enumerate()
        .filter(|(_, distance)| *distance < JUMP)
        .min_by_key(|(_, distance)| *distance)
        .map(|(index, _)| index)
}

pub(super) const fn minus(a: (i32, i32), b: (i32, i32)) -> (i32, i32) {
    (a.0.saturating_sub(b.0), a.1.saturating_sub(b.1))
}

fn average(points: impl Iterator<Item = (i32, i32)>) -> (i32, i32) {
    let (count, sum) = points.fold((0_i32, (0_i32, 0_i32)), |(count, sum), point| {
        (count.saturating_add(1), (sum.0.saturating_add(point.0), sum.1.saturating_add(point.1)))
    });
    (sum.0.checked_div(count).unwrap_or(0), sum.1.checked_div(count).unwrap_or(0))
}
