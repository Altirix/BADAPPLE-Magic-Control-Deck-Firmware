//! The capacity test, on a simulated battery.

use deck_core::{
    battery::{Limits, OwnPack},
    bq25792::{Cells, ChargeState},
    capacity::{Capacity, CapacityTest, Phase, Reading, Stop},
    deck::{Deck, Effect, Input},
    power::{Cutoff, Pack},
    settings::Settings,
};
use proptest::prelude::*;

const ROUND_MS: u64 = 2_000;

const fn plugged_in(charge: ChargeState) -> Reading {
    Reading { now_ms: 0, draw_ma: 0, input_present: true, charge, has_gauge: false }
}

const fn drawing(now_ms: u64, draw_ma: u16) -> Reading {
    Reading { now_ms, draw_ma, input_present: false, charge: ChargeState::Idle, has_gauge: false }
}

/// A test that just started to run the battery down, at time 0.
fn emptying(draw_ma: u16) -> CapacityTest {
    let mut test = CapacityTest::new();
    assert_eq!(test.update(plugged_in(ChargeState::Charging)), Phase::Charging);
    assert_eq!(test.update(plugged_in(ChargeState::Done)), Phase::Full);
    assert_eq!(test.update(drawing(0, draw_ma)), Phase::Emptying(Capacity { mah: 0, minutes: 0 }));
    test
}

#[test]
fn measures_a_simulated_battery_down_to_the_cut_off() {
    // 4200 mAh, 4.2 V full and falling evenly to 3.4 V, under a load that changes with the lights.
    const HOLDS: u64 = 4_200 * 3_600_000;
    let (mut test, mut cutoff) = (emptying(500), Cutoff::default());
    let (mut given, mut now_ms) = (0_u64, 0_u64);
    loop {
        let draw = if (now_ms / 60_000).is_multiple_of(2) { 500 } else { 900 };
        now_ms += ROUND_MS;
        given += u64::from(draw) * ROUND_MS;
        let vbat_mv = u16::try_from(4_200 - 800 * given / HOLDS).unwrap();
        if cutoff.sample(Cells::One, vbat_mv, false) {
            break;
        }
        test.update(drawing(now_ms, draw));
    }
    let found = test.finish().unwrap();
    let expected = given / 3_600_000;
    assert!(u64::from(found.mah).abs_diff(expected) <= 5, "{found:?}, really {expected}");
    assert_eq!(u64::from(found.minutes), (now_ms - ROUND_MS) / 60_000);
}

proptest! {
    #[test]
    fn a_steady_current_adds_up_whatever_the_rhythm(ma in 1_u16..=3_000, gaps in prop::collection::vec(1_u64..=30_000, 1..200)) {
        let mut test = emptying(ma);
        let mut now_ms = 0;
        for gap in gaps {
            now_ms = gap.saturating_add(now_ms);
            test.update(drawing(now_ms, ma));
        }
        let expected = u64::from(ma).saturating_mul(now_ms) / 3_600_000;
        prop_assert_eq!(u64::from(test.finish().unwrap().mah), expected);
    }
}

#[test]
fn only_a_full_battery_starts_the_count() {
    let mut test = CapacityTest::default();
    assert_eq!(test.update(drawing(0, 400)), Phase::Charging);
    // Near full is not full, and a charger may come and go.
    assert_eq!(test.update(plugged_in(ChargeState::Finishing)), Phase::Charging);
    assert_eq!(test.update(drawing(0, 400)), Phase::Charging);
    assert_eq!(test.update(plugged_in(ChargeState::Done)), Phase::Full);
    // It stood for long, and is being topped up.
    assert_eq!(test.update(plugged_in(ChargeState::Charging)), Phase::Charging);
    assert_eq!(test.finish(), None);
}

#[test]
fn a_disturbed_test_gives_no_result() {
    let stopped = |mut test: CapacityTest, now| {
        let phase = test.update(now);
        assert_eq!(test.finish(), None);
        // For good: not even a full battery starts it again.
        assert_eq!(test.update(plugged_in(ChargeState::Done)), phase);
        phase
    };
    assert_eq!(stopped(emptying(400), plugged_in(ChargeState::Charging)), Phase::Stopped(Stop::PluggedIn));
    assert_eq!(stopped(emptying(400), drawing(30_001, 400)), Phase::Stopped(Stop::Gap));
    let gauge = Reading { has_gauge: true, ..plugged_in(ChargeState::Charging) };
    assert_eq!(stopped(CapacityTest::new(), gauge), Phase::Stopped(Stop::HasGauge));
    let mut silent = emptying(400);
    for round in 1..10 {
        assert!(matches!(silent.update(drawing(round * ROUND_MS, 0)), Phase::Emptying(_)));
    }
    assert_eq!(stopped(silent, drawing(10 * ROUND_MS, 0)), Phase::Stopped(Stop::NoCurrent));
}

#[test]
fn the_suggested_limits_are_gentle() {
    let suggested = Capacity { mah: 4_000, minutes: 400 }.suggested_limits();
    let expected =
        OwnPack { capacity_mah: Some(3_600), max_charge_ma: Some(1_000), max_discharge_ma: Some(2_000) };
    assert_eq!(suggested, expected);
    let limits = Limits::new(Pack::Own(Cells::One), None, &suggested);
    assert_eq!((limits.charge, limits.discharge), (1_000, 2_000));
}

#[test]
fn the_result_is_kept_but_changes_nothing_else() {
    let found = Capacity { mah: 4_000, minutes: 400 };
    let mut deck = Deck::new(Settings::default());
    let mut effects = Vec::new();
    deck.handle(0, Input::Tested(found), &mut |effect| effects.push(effect));
    let kept = Settings { battery_test: Some(found), ..Settings::default() };
    assert_eq!(effects, [Effect::Save(kept)]);
}
