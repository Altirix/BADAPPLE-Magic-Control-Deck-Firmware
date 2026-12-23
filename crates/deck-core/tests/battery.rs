//! The battery's limits: how fast it is charged, how hard it is worked, and what stops either.

use deck_core::{
    battery::{ChargeGuard, Hold, Limits, Load, LoadGuard, OwnPack, discharge_ma, runs_from_input},
    bq25792::{Bq25792, Cells, ChargeState, Measurements, Status},
    deck::Charge,
    gauge::{self, Alarms, Gauge, Readings},
    power::{self, Cutoff, Pack, PackFault},
};
use deck_sim::{Bus, Charger, Memory};
use embassy_futures::block_on;
use proptest::prelude::*;

const APPLE: Pack = Pack::Apple { charge_mv: 13_050 };
const ONE: Pack = Pack::Own(Cells::One);
const THREE: Pack = Pack::Own(Cells::Three);
const UNKNOWN: OwnPack = OwnPack { capacity_mah: None, max_charge_ma: None, max_discharge_ma: None };

const fn gauge() -> Readings {
    Readings {
        voltage_mv: 11_400,
        current_ma: 0,
        percent: 50,
        wanted_current_ma: 6_000,
        wanted_voltage_mv: 13_050,
        temperature_dc: Some(250),
        full_mah: Some(5_000),
        minutes_to_empty: Some(120),
        minutes_to_full: Some(60),
        alarms: Alarms::from_status(0),
    }
}

const fn at(temperature_dc: i16) -> Readings {
    Readings { temperature_dc: Some(temperature_dc), ..gauge() }
}

const PLUGGED_IN: Status = Status {
    vbus_present: true,
    power_good: true,
    watchdog_expired: false,
    charge: ChargeState::Charging,
    timer_expired: false,
    faults_0: 0,
    faults_1: 0,
};

const fn drawing(ma: i16, vbat_mv: u16) -> Measurements {
    Measurements { vbus_mv: 0, vbat_mv, vsys_mv: vbat_mv, ibat_ma: ma.saturating_neg() }
}

fn limits(pack: Pack, own: OwnPack) -> (u16, u16, u16) {
    let limits = Limits::new(pack, Some(&gauge()), &own);
    (limits.charge, limits.cool_charge, limits.discharge)
}

#[test]
fn the_limits_follow_the_pack() {
    assert_eq!(limits(APPLE, UNKNOWN), (2_500, 1_000, 3_000));
    let silent = Limits::new(APPLE, None, &UNKNOWN);
    assert_eq!((silent.charge, silent.cool_charge, silent.discharge), (1_000, 400, 2_000));
    assert_eq!(limits(ONE, UNKNOWN), (500, 200, 1_000));
    let sized = OwnPack { capacity_mah: Some(5_000), ..UNKNOWN };
    assert_eq!(limits(ONE, sized), (2_500, 1_000, 3_000));
    let from_data_sheet =
        OwnPack { capacity_mah: Some(2_000), max_charge_ma: Some(300), max_discharge_ma: Some(1_500) };
    assert_eq!(limits(THREE, from_data_sheet), (300, 300, 1_500));
}

proptest! {
    #[test]
    fn no_pack_is_worked_harder_than_the_board_allows(
        capacity_mah: Option<u16>, max_charge_ma: Option<u16>, max_discharge_ma: Option<u16>,
        full_mah: Option<u16>, wanted_current_ma: u16, temperature_dc: Option<i16>, status: u16,
    ) {
        let own = OwnPack { capacity_mah, max_charge_ma, max_discharge_ma };
        let gauge = Readings {
            full_mah, wanted_current_ma, temperature_dc, alarms: Alarms::from_status(status), ..gauge()
        };
        for pack in [APPLE, ONE, THREE] {
            let limits = Limits::new(pack, Some(&gauge), &own);
            prop_assert!((50..=3_000).contains(&limits.charge));
            prop_assert!((50..=limits.charge).contains(&limits.cool_charge));
            prop_assert!(limits.discharge <= 3_000);
            if let Ok(ma) = ChargeGuard::default().update(pack, limits, Some(&gauge), PLUGGED_IN) {
                prop_assert!((50..=limits.charge).contains(&ma));
                prop_assert!(pack != APPLE || ma <= wanted_current_ma);
                prop_assert!(pack != APPLE || temperature_dc.is_none_or(|dc| (0..=450).contains(&dc)));
            }
        }
    }

    #[test]
    fn a_heavier_load_never_raises_the_level(draws in prop::collection::vec(1_001_i16.., 1..40)) {
        let limits = Limits::new(THREE, None, &UNKNOWN);
        let mut guard = LoadGuard::default();
        let mut before = Load::Normal;
        for ma in draws {
            let level = guard.update(Cells::Three, limits, drawing(ma, 11_400), None, false);
            prop_assert!(level >= before);
            before = level;
        }
    }
}

#[test]
fn the_temperature_sets_the_charge_rate() {
    let limits = Limits::new(APPLE, Some(&gauge()), &UNKNOWN);
    let mut guard = ChargeGuard::default();
    let rounds = [
        (250, Ok(2_500)),
        (100, Ok(2_500)),
        (99, Ok(1_000)),
        (0, Ok(1_000)),
        (-1, Err(Hold::Cold)),
        (29, Err(Hold::Cold)),
        (30, Ok(1_000)),
        (450, Ok(2_500)),
        (451, Err(Hold::Hot)),
        (421, Err(Hold::Hot)),
        (420, Ok(2_500)),
    ];
    for (dc, expected) in rounds {
        assert_eq!(guard.update(APPLE, limits, Some(&at(dc)), PLUGGED_IN), expected, "{dc}");
    }
    let unknown = Readings { temperature_dc: None, ..gauge() };
    assert_eq!(guard.update(APPLE, limits, Some(&unknown), PLUGGED_IN), Ok(1_000));
}

#[test]
fn an_apple_pack_has_the_last_word() {
    let limits = Limits::new(APPLE, Some(&gauge()), &UNKNOWN);
    let ask =
        |readings: Option<&Readings>| ChargeGuard::default().update(APPLE, limits, readings, PLUGGED_IN);
    assert_eq!(ask(Some(&Readings { wanted_current_ma: 700, ..gauge() })), Ok(700));
    assert_eq!(ask(Some(&Readings { wanted_current_ma: 0, ..gauge() })), Err(Hold::PackAsks));
    for alarm in [0x8000, 0x4000, 0x1000] {
        let readings = Readings { alarms: Alarms::from_status(alarm), ..gauge() };
        assert_eq!(ask(Some(&readings)), Err(Hold::PackAsks));
    }
    assert_eq!(ask(None), Err(Hold::GaugeSilent));
}

#[test]
fn an_apple_pack_is_not_charged_past_the_voltage_it_asks_for() {
    let limits = Limits::new(APPLE, Some(&gauge()), &UNKNOWN);
    let ask = |voltage_mv, wanted_voltage_mv| {
        let readings = Readings { voltage_mv, wanted_voltage_mv, ..gauge() };
        ChargeGuard::default().update(APPLE, limits, Some(&readings), PLUGGED_IN)
    };
    assert_eq!(ask(11_400, 0), Err(Hold::PackAsks), "it wants no charge at all");
    assert_eq!(ask(10_000, 10_799), Err(Hold::PackAsks));
    assert_eq!(ask(12_400, 12_300), Ok(2_500));
    assert_eq!(ask(12_401, 12_300), Err(Hold::PackAsks));
    assert_eq!(ask(13_100, u16::MAX), Ok(2_500));
}

#[test]
fn an_own_pack_is_charged_without_a_gauge() {
    let limits = Limits::new(ONE, None, &UNKNOWN);
    assert_eq!(ChargeGuard::default().update(ONE, limits, None, PLUGGED_IN), Ok(500));
}

#[test]
fn a_silent_gauge_does_not_turn_an_apple_pack_into_an_own_one() {
    assert_eq!(Pack::identify_again(None, Cells::Three, None), Ok(THREE));
    assert_eq!(Pack::identify_again(Some(APPLE), Cells::Three, None), Ok(APPLE));
    assert_eq!(Pack::identify_again(Some(THREE), Cells::Three, Some(&gauge())), Ok(APPLE));
    assert_eq!(Pack::identify_again(Some(APPLE), Cells::One, None), Ok(ONE));
    let wrong = Err(PackFault::WrongProgResistor);
    assert_eq!(Pack::identify_again(Some(APPLE), Cells::One, Some(&gauge())), wrong);
}

#[test]
fn a_charger_fault_must_stay_away_before_charging_goes_on() {
    let limits = Limits::new(THREE, None, &UNKNOWN);
    let mut guard = ChargeGuard::default();
    let shut_down = Status { faults_1: 0x04, ..PLUGGED_IN };
    assert_eq!(guard.update(THREE, limits, None, shut_down), Err(Hold::ChargerFault));
    for _ in 0..4 {
        assert_eq!(guard.update(THREE, limits, None, PLUGGED_IN), Err(Hold::ChargerFault));
    }
    assert_eq!(guard.update(THREE, limits, None, PLUGGED_IN), Ok(500));
    // Battery over-voltage is the charger's own business.
    let over_voltage = Status { faults_0: 0x20, ..PLUGGED_IN };
    assert_eq!(guard.update(THREE, limits, None, over_voltage), Ok(500));
}

#[test]
fn a_charge_that_took_too_long_needs_a_replug() {
    let limits = Limits::new(THREE, None, &UNKNOWN);
    let mut guard = ChargeGuard::default();
    let expired = Status { timer_expired: true, ..PLUGGED_IN };
    assert_eq!(guard.update(THREE, limits, None, expired), Err(Hold::TookTooLong));
    assert_eq!(guard.update(THREE, limits, None, PLUGGED_IN), Err(Hold::TookTooLong));
    let unplugged = Status { vbus_present: false, ..PLUGGED_IN };
    assert_eq!(guard.update(THREE, limits, None, unplugged), Ok(500));
    assert_eq!(guard.update(THREE, limits, None, PLUGGED_IN), Ok(500));
}

#[test]
fn only_real_trouble_is_shown_as_trouble() {
    assert!(!Hold::Cold.is_trouble() && !Hold::PackAsks.is_trouble());
    for hold in [Hold::Hot, Hold::GaugeSilent, Hold::ChargerFault, Hold::TookTooLong] {
        assert!(hold.is_trouble());
    }
}

/// Runs the guard with the same readings for some rounds.
fn hold(guard: &mut LoadGuard, rounds: usize, now: Measurements, gauge: Option<&Readings>) -> Load {
    let limits = Limits::new(THREE, None, &UNKNOWN);
    (0..rounds).fold(Load::Normal, |_, _| guard.update(Cells::Three, limits, now, gauge, false))
}

#[test]
fn too_much_current_cuts_the_load_step_by_step() {
    let mut guard = LoadGuard::default();
    assert_eq!(hold(&mut guard, 50, drawing(1_000, 11_400), None), Load::Normal);
    assert_eq!(hold(&mut guard, 1, drawing(1_001, 11_400), None), Load::Normal);
    assert_eq!(hold(&mut guard, 1, drawing(1_001, 11_400), None), Load::Reduced);
    assert_eq!(hold(&mut guard, 2, drawing(1_001, 11_400), None), Load::Minimal);
    // A little over the limit with everything off is as good as it gets; far over it is not.
    assert_eq!(hold(&mut guard, 50, drawing(1_500, 11_400), None), Load::Minimal);
    assert_eq!(hold(&mut guard, 2, drawing(1_501, 11_400), None), Load::Minimal);
    assert_eq!(hold(&mut guard, 1, drawing(1_501, 11_400), None), Load::Off);
    assert_eq!(hold(&mut guard, 100, drawing(0, 11_400), None), Load::Off);
}

#[test]
fn the_load_comes_back_one_step_a_minute() {
    let mut guard = LoadGuard::default();
    hold(&mut guard, 4, drawing(1_100, 11_400), None);
    // Between 80 % and the limit nothing changes.
    assert_eq!(hold(&mut guard, 100, drawing(801, 11_400), None), Load::Minimal);
    assert_eq!(hold(&mut guard, 29, drawing(800, 11_400), None), Load::Minimal);
    assert_eq!(hold(&mut guard, 1, drawing(800, 11_400), None), Load::Reduced);
    assert_eq!(hold(&mut guard, 30, drawing(800, 11_400), None), Load::Normal);
}

#[test]
fn a_hot_pack_cuts_the_load() {
    let now = drawing(0, 11_400);
    let mut guard = LoadGuard::default();
    assert_eq!(hold(&mut guard, 1, now, Some(&at(499))), Load::Normal);
    assert_eq!(hold(&mut guard, 1, now, Some(&at(500))), Load::Reduced);
    assert_eq!(hold(&mut guard, 100, now, Some(&at(460))), Load::Reduced, "not cool enough yet");
    assert_eq!(hold(&mut guard, 1, now, Some(&at(550))), Load::Minimal);
    assert_eq!(hold(&mut guard, 100, now, Some(&at(599))), Load::Minimal);
    assert_eq!(hold(&mut guard, 3, now, Some(&at(600))), Load::Off);
}

#[test]
fn a_low_battery_cuts_the_load_unless_plugged_in() {
    let limits = Limits::new(ONE, None, &UNKNOWN);
    let level =
        |cells, vbat_mv, input| LoadGuard::default().update(cells, limits, drawing(0, vbat_mv), None, input);
    assert_eq!(level(Cells::One, 3_700, false), Load::Normal);
    assert_eq!(level(Cells::One, 3_699, false), Load::Reduced);
    assert_eq!(level(Cells::One, 3_549, false), Load::Minimal);
    assert_eq!(level(Cells::One, 3_549, true), Load::Normal);
    assert_eq!(level(Cells::Three, 10_650, false), Load::Normal);
    assert_eq!(level(Cells::Three, 10_649, false), Load::Minimal);
}

#[test]
fn a_source_too_weak_for_the_deck_does_not_hide_a_low_battery() {
    let limits = Limits::new(ONE, None, &UNKNOWN);
    let low = |ma| drawing(ma, 3_400);
    assert!(runs_from_input(true, low(99), None) && !runs_from_input(true, low(100), None));
    assert!(!runs_from_input(false, low(0), None));
    let draining = Readings { current_ma: -300, ..gauge() };
    assert!(!runs_from_input(true, low(0), Some(&draining)));

    assert_eq!(LoadGuard::default().update(Cells::One, limits, low(300), None, true), Load::Minimal);
    let run = |ma| {
        let mut cutoff = Cutoff::default();
        (0..4).any(|_| cutoff.sample(Cells::One, 3_400, runs_from_input(true, low(ma), None)))
    };
    assert!(run(300) && !run(0) && !run(-500));
}

#[test]
fn the_higher_of_the_two_currents_counts() {
    let charging = Readings { current_ma: 900, ..gauge() };
    let discharging = Readings { current_ma: -900, ..gauge() };
    assert_eq!(discharge_ma(drawing(700, 11_400), None), 700);
    assert_eq!(discharge_ma(drawing(700, 11_400), Some(&discharging)), 900);
    assert_eq!(discharge_ma(drawing(-700, 11_400), Some(&charging)), 0);
    assert_eq!(discharge_ma(drawing(i16::MAX, 11_400), None), 32_767);
}

#[test]
fn reads_the_gauges_temperature_capacity_and_alarms() {
    let read = |words: &[(u8, u16)]| {
        let bus = Bus::new();
        bus.add(gauge::ADDRESS, Memory::of_words(words));
        block_on(Gauge::new(bus).read()).unwrap()
    };
    let now = read(&[(0x08, 2_981), (0x10, 7_336), (0x16, 0x48C0)]);
    assert_eq!((now.temperature_dc, now.full_mah), (Some(250), Some(7_336)));
    assert!(now.alarms.stop_charging() && now.alarms.stop_discharging());
    // No answer that makes sense: not known, rather than -273 °C and an empty pack.
    let nothing = read(&[]);
    assert_eq!((nothing.temperature_dc, nothing.full_mah), (None, None));
    assert_eq!(nothing.alarms, Alarms::default());
    assert_eq!(read(&[(0x08, u16::MAX)]).temperature_dc, None);
}

#[test]
fn the_chargers_timers_are_read() {
    let bus = Bus::new();
    let chip = bus.add(deck_core::bq25792::ADDRESS, Charger::new(3, 11_400, 11_500, 20_000));
    let mut charger = Bq25792::new(bus);
    for (register, expired) in [(0x21, false), (0x02, true), (0x04, true), (0x08, true)] {
        chip.borrow_mut().set(0x1E, register);
        assert_eq!(block_on(charger.status()).unwrap().timer_expired, expired);
    }
}

#[test]
fn the_deck_shows_why_it_does_not_charge() {
    let shown = |percent, status, hold| {
        let gauge = Readings { percent, ..gauge() };
        let battery = power::battery(Cells::Three, drawing(0, 11_400), status, Some(&gauge), hold);
        (battery.charge, battery.minutes)
    };
    let idle = Status { charge: ChargeState::Idle, ..PLUGGED_IN };
    assert_eq!(shown(50, PLUGGED_IN, None), (Charge::Charging, Some(60)));
    assert_eq!(shown(50, idle, Some(Hold::Hot)), (Charge::Fault, None));
    assert_eq!(shown(50, idle, Some(Hold::Cold)), (Charge::Paused, None));
    assert_eq!(shown(94, idle, Some(Hold::PackAsks)), (Charge::Paused, None));
    assert_eq!(shown(95, idle, Some(Hold::PackAsks)), (Charge::Full, None));
    let unplugged = Status { vbus_present: false, ..idle };
    assert_eq!(shown(50, unplugged, Some(Hold::Hot)), (Charge::Discharging, Some(120)));
}
