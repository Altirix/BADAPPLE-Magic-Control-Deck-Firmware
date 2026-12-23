//! The charger, the gauge, the PD controllers and the rules for them, on simulated chips.

use deck_core::{
    bq25792::{ADDRESS, Bq25792, Cells, ChargeState, Error, Part, Watchdog},
    ch224q::{self, Ch224q, Source, Voltage},
    gauge::{self, Gauge},
    power::{self, Cutoff, Pack, PackFault, StartUp},
    selftest::{Outcome, PowerBus, Reason, Tally, check_battery, check_charger},
};
use deck_sim::{Bus, BusError, Charger, Clock, FOREVER, Memory};
use embassy_futures::block_on;
use proptest::prelude::*;

const GAUGE_FULL: [(u8, u16); 5] =
    [(0x09, 12_950), (0x0A, 0xFF38), (0x0D, 97), (0x14, 3_000), (0x15, 13_050)];

fn board(
    cells: u8,
    vbat_mv: u16,
    vsys_mv: u16,
    vbus_mv: u16,
) -> (Bus, std::rc::Rc<std::cell::RefCell<Charger>>) {
    let bus = Bus::new();
    let chip = bus.add(ADDRESS, Charger::new(cells, vbat_mv, vsys_mv, vbus_mv));
    (bus, chip)
}

#[test]
fn reads_the_part_and_the_cell_count() {
    for (count, cells) in [(1, Cells::One), (2, Cells::Two), (3, Cells::Three), (4, Cells::Four)] {
        let (bus, chip) = board(count, 0, 0, 0);
        let mut charger = Bq25792::new(bus);
        assert_eq!(block_on(charger.part()), Ok(Part::Bq25792));
        assert_eq!(block_on(charger.cells()), Ok(cells));
        chip.borrow_mut().set(0x48, 0b0001_1000);
        assert_eq!(block_on(charger.part()), Ok(Part::Bq25798));
        chip.borrow_mut().set(0x48, 0);
        assert_eq!(block_on(charger.part()), Err(Error::WrongPart(0)));
    }
}

#[test]
fn measures_and_turns_the_converter_off_again() {
    let (bus, chip) = board(3, 11_400, 11_550, 20_000);
    chip.borrow_mut().set_word(0x33, 0xFF9C);
    let readings = block_on(Bq25792::new(bus).measure(&mut Clock::default())).unwrap();
    assert_eq!((readings.vbat_mv, readings.vsys_mv, readings.vbus_mv), (11_400, 11_550, 20_000));
    assert_eq!(readings.ibat_ma, -100);
    assert_eq!(chip.borrow().get(0x2E) & 0x80, 0);
    assert_eq!(chip.borrow().get(0x14), 0x16, "the discharge sensing is off again");
}

#[test]
fn a_hung_converter_times_out_and_is_turned_off() {
    let (bus, chip) = board(3, 11_400, 11_550, 0);
    chip.borrow_mut().adc_polls = FOREVER;
    let mut clock = Clock::default();
    assert_eq!(block_on(Bq25792::new(bus).measure(&mut clock)), Err(Error::AdcTimeout));
    assert_eq!(chip.borrow().get(0x2E), 0);
    assert_eq!(clock.waited_ns, 300_000_000);
}

#[test]
fn decodes_the_status() {
    let (bus, chip) = board(3, 11_400, 11_550, 20_000);
    let mut charger = Bq25792::new(bus);
    let codes = [
        (0, ChargeState::Idle),
        (1, ChargeState::Charging),
        (3, ChargeState::Charging),
        (4, ChargeState::Finishing),
        (5, ChargeState::Reserved),
        (6, ChargeState::Finishing),
        (7, ChargeState::Done),
    ];
    for (code, state) in codes {
        chip.borrow_mut().set(0x1C, code << 5);
        assert_eq!(block_on(charger.status()).unwrap().charge, state);
    }
    let status = block_on(charger.status()).unwrap();
    assert!(status.vbus_present && status.power_good && !status.watchdog_expired && !status.has_fault());
    // IBAT_REG_STAT is no fault, a battery over-voltage is.
    chip.borrow_mut().set(0x20, 0x80);
    assert!(!block_on(charger.status()).unwrap().has_fault());
    chip.borrow_mut().set(0x20, 0x20);
    assert!(block_on(charger.status()).unwrap().has_fault());
    chip.borrow_mut().set(0x20, 0);
    chip.borrow_mut().set(0x21, 0x04);
    chip.borrow_mut().set(0x1B, 0x20);
    let status = block_on(charger.status()).unwrap();
    assert!(status.has_fault() && status.watchdog_expired && !status.vbus_present && !status.power_good);
}

#[test]
fn writes_the_limits_in_the_chips_units() {
    let (bus, chip) = board(3, 11_400, 11_550, 20_000);
    let mut charger = Bq25792::new(bus);
    block_on(charger.set_charge_voltage(Cells::Three, 13_050)).unwrap();
    block_on(charger.set_charge_current(1_500)).unwrap();
    block_on(charger.set_input_voltage_limit(4_800)).unwrap();
    block_on(charger.set_input_current_limit(2_360)).unwrap();
    let chip = chip.borrow();
    assert_eq!(chip.get_word(0x01), 1_305);
    assert_eq!(chip.get_word(0x03), 150);
    assert_eq!(chip.get(0x05), 48);
    assert_eq!(chip.get_word(0x06), 236);
}

#[test]
fn control_bits_leave_their_neighbours_alone() {
    let (bus, chip) = board(3, 11_400, 11_550, 20_000);
    let mut charger = Bq25792::new(bus);
    block_on(charger.set_charging(false)).unwrap();
    assert_eq!(chip.borrow().get(0x0F), 0x82);
    block_on(charger.set_charging(true)).unwrap();
    assert_eq!(chip.borrow().get(0x0F), 0xA2);
    chip.borrow_mut().set(0x10, 0x35);
    let periods = [
        (Watchdog::Disabled, 0x30),
        (Watchdog::Seconds40, 0x35),
        (Watchdog::Seconds80, 0x36),
        (Watchdog::Seconds160, 0x37),
    ];
    for (period, register) in periods {
        block_on(charger.set_watchdog(period)).unwrap();
        assert_eq!(chip.borrow().get(0x10), register);
        block_on(charger.feed_watchdog()).unwrap();
        assert_eq!(chip.borrow().get(0x10), register);
    }
    chip.borrow_mut().set(0x11, 0xFF);
    block_on(charger.disable_auto_detection()).unwrap();
    assert_eq!(chip.borrow().get(0x11), 0x3F);
}

proptest! {
    #[test]
    fn never_writes_a_limit_outside_the_boards(mv: u16, ma: u16) {
        let (bus, chip) = board(3, 11_400, 11_550, 20_000);
        let mut charger = Bq25792::new(bus);
        let voltage = block_on(charger.set_charge_voltage(Cells::Three, mv));
        prop_assert_eq!(voltage.is_ok(), (10_800..=13_050).contains(&mv));
        let one_cell = block_on(charger.set_charge_voltage(Cells::Four, mv));
        prop_assert_eq!(one_cell, Err(Error::OutOfRange));
        let input = block_on(charger.set_input_voltage_limit(mv));
        prop_assert_eq!(input.is_ok(), (4_600..=20_000).contains(&mv));
        let current = block_on(charger.set_input_current_limit(ma));
        prop_assert_eq!(current.is_ok(), (100..=3_300).contains(&ma));
        let charge = block_on(charger.set_charge_current(ma));
        prop_assert_eq!(charge.is_ok(), (50..=3_000).contains(&ma));
        prop_assert!(chip.borrow().get_word(0x01) <= 1_305);
        prop_assert!(chip.borrow().get_word(0x06) <= 330);
    }

    #[test]
    fn input_limits_stay_within_the_board(max_ma: u16, vbus_mv: u16, sources in 0_usize..5) {
        let limit = power::input_current_limit([Source::PowerDelivery { max_ma }, Source::Brick]);
        prop_assert!((100..=1_500).contains(&limit));
        prop_assert!((4_800..=18_000).contains(&power::input_voltage_limit(vbus_mv, sources)));
    }
}

#[test]
fn the_weakest_source_sets_the_input_current() {
    let laptop_charger = Source::PowerDelivery { max_ma: 3_000 };
    assert_eq!(power::input_current_limit([]), 500);
    assert_eq!(power::input_current_limit([laptop_charger]), 2_360);
    assert_eq!(power::input_current_limit([laptop_charger, Source::Brick]), 1_500);
    assert_eq!(power::input_current_limit([laptop_charger, Source::Unknown]), 500);
    assert_eq!(power::input_voltage_limit(20_000, 1), 18_000);
    assert_eq!(power::input_voltage_limit(20_000, 2), 4_800);
    assert_eq!(power::input_voltage_limit(5_100, 1), 4_800);
    assert_eq!(power::input_voltage_limit(9_000, 1), 8_100);
}

#[test]
fn reads_the_gauge() {
    let bus = Bus::new();
    bus.add(gauge::ADDRESS, Memory::of_words(&GAUGE_FULL));
    let readings = block_on(Gauge::new(bus.clone()).read()).unwrap();
    assert_eq!((readings.voltage_mv, readings.current_ma, readings.percent), (12_950, -200, 97));
    assert_eq!((readings.wanted_current_ma, readings.wanted_voltage_mv), (3_000, 13_050));
    bus.add(gauge::ADDRESS, Memory::of_words(&[(0x0D, 40_000)]));
    assert_eq!(block_on(Gauge::new(bus).read()).unwrap().percent, 100);
}

#[test]
fn reads_what_is_plugged_into_a_port() {
    let port = |bytes: &[(u8, u8)]| {
        let bus = Bus::new();
        bus.add(ch224q::ADDRESS, Memory::of_bytes(bytes));
        block_on(Ch224q::new(bus).source())
    };
    assert_eq!(port(&[(0x09, 0x08), (0x50, 60)]), Ok(Source::PowerDelivery { max_ma: 3_000 }));
    assert_eq!(port(&[(0x09, 0x01)]), Ok(Source::Brick));
    assert_eq!(port(&[(0x09, 0x04)]), Ok(Source::Brick));
    assert_eq!(port(&[]), Ok(Source::Unknown));
    assert_eq!(block_on(Ch224q::new(Bus::new()).source()), Err(BusError::NoAnswer));
}

#[test]
fn never_asks_a_port_for_more_than_20_v() {
    let bus = Bus::new();
    let chip = bus.add(ch224q::ADDRESS, Memory::of_bytes(&[]));
    let mut port = Ch224q::new(bus);
    for voltage in [Voltage::V5, Voltage::V9, Voltage::V12, Voltage::V15, Voltage::V20] {
        block_on(port.request(voltage)).unwrap();
    }
    let codes: Vec<_> = (0..=4).map(|code| (0x0A, vec![code])).collect();
    assert_eq!(chip.borrow().writes, codes);
}

const fn gauge_wanting(wanted_voltage_mv: u16) -> gauge::Readings {
    gauge::Readings {
        voltage_mv: 11_400,
        current_ma: 0,
        percent: 50,
        wanted_current_ma: 3_000,
        wanted_voltage_mv,
        temperature_dc: Some(250),
        full_mah: Some(7_000),
        minutes_to_empty: Some(120),
        minutes_to_full: Some(60),
        alarms: gauge::Alarms::from_status(0),
    }
}

#[test]
fn identifies_the_pack() {
    let apple = |charge_mv| Ok(Pack::Apple { charge_mv });
    assert_eq!(Pack::identify(Cells::Three, Some(&gauge_wanting(13_050))), apple(13_050));
    // Less is up to the pack: old or hot, it asks for less. More than 13.05 V never.
    assert_eq!(Pack::identify(Cells::Three, Some(&gauge_wanting(12_300))), apple(12_300));
    assert_eq!(Pack::identify(Cells::Three, Some(&gauge_wanting(u16::MAX))), apple(13_050));
    assert_eq!(Pack::identify(Cells::Three, Some(&gauge_wanting(0))), apple(10_800));
    for cells in [Cells::One, Cells::Two, Cells::Three] {
        assert_eq!(Pack::identify(cells, None), Ok(Pack::Own(cells)));
    }
    let wrong = Err(PackFault::WrongProgResistor);
    assert_eq!(Pack::identify(Cells::One, Some(&gauge_wanting(13_050))), wrong);
    assert_eq!(Pack::identify(Cells::Four, None), wrong);
}

#[test]
fn knows_what_each_pack_needs() {
    let apple = Pack::Apple { charge_mv: 13_050 };
    assert_eq!(apple.cells(), Cells::Three);
    assert!(!apple.needs_haptic_boost() && !Pack::Own(Cells::Three).needs_haptic_boost());
    assert!(Pack::Own(Cells::One).needs_haptic_boost() && Pack::Own(Cells::Two).needs_haptic_boost());
    // A full one is at 13,050 mV, give or take what the charger is off by.
    for (mv, good) in [(7_499, false), (7_500, true), (13_051, true), (13_350, true), (13_351, false)] {
        assert_eq!(apple.check_voltage(mv).is_ok(), good, "{mv} mV");
    }
    for (mv, good) in [(2_499, false), (2_500, true), (4_350, true), (4_351, false)] {
        assert_eq!(Pack::Own(Cells::One).check_voltage(mv).is_ok(), good, "{mv} mV");
    }
}

#[test]
fn an_apple_pack_gets_its_charge_voltage_first() {
    let (bus, chip) = board(3, 12_900, 13_100, 20_000);
    let mut charger = Bq25792::new(bus);
    let pack = Pack::Apple { charge_mv: 13_050 };
    block_on(power::configure_charger(&mut charger, pack, 500, Watchdog::Seconds40)).unwrap();
    {
        let chip = chip.borrow();
        assert_eq!(chip.written.first(), Some(&0x01));
        assert_eq!(chip.get_word(0x01), 1_305);
        assert!(!chip.charging_enabled());
        assert_eq!((chip.get(0x05), chip.get_word(0x06)), (48, 50));
        assert_eq!(chip.get(0x11) & 0x40, 0);
        assert_eq!(chip.get(0x0E), 0x3F, "24 h");
    }
    block_on(power::check_pack(&mut charger, &mut Clock::default(), pack)).unwrap().unwrap();
    assert!(chip.borrow().charging_enabled());
}

#[test]
fn an_own_pack_keeps_the_chargers_default_voltage() {
    let (bus, chip) = board(2, 7_600, 7_800, 5_000);
    let mut charger = Bq25792::new(bus);
    block_on(power::configure_charger(&mut charger, Pack::Own(Cells::Two), 500, Watchdog::Seconds40))
        .unwrap();
    assert!(!chip.borrow().written.contains(&0x01));
    assert_eq!(chip.borrow().get_word(0x03), 50, "500 mA, not the charger's own 2 A");
    assert_eq!(chip.borrow().get(0x0E), 0x3D, "12 h");
}

#[test]
fn a_pack_that_does_not_fit_is_not_charged() {
    // A 1S cell on a board strapped for three.
    let (bus, chip) = board(3, 3_900, 9_200, 20_000);
    let mut charger = Bq25792::new(bus);
    let pack = Pack::Own(Cells::Three);
    let verdict = block_on(power::check_pack(&mut charger, &mut Clock::default(), pack)).unwrap();
    assert_eq!(verdict, Err(PackFault::VoltageOutOfRange));
    assert!(!chip.borrow().charging_enabled());
}

#[test]
fn a_bus_failure_at_any_point_never_leaves_charging_on() {
    let pack = Pack::Apple { charge_mv: 13_050 };
    for transfers in 1..12 {
        let (bus, chip) = board(3, 12_000, 12_200, 20_000);
        chip.borrow_mut().set(0x0F, 0x82);
        bus.fail_after(transfers);
        let mut charger = Bq25792::new(bus.clone());
        let result = block_on(power::configure_charger(&mut charger, pack, 500, Watchdog::Seconds40));
        assert_eq!(result, Err(Error::Bus(BusError::Injected)), "after {transfers}");
        assert!(!chip.borrow().charging_enabled());
        bus.repair();
        block_on(power::configure_charger(&mut charger, pack, 500, Watchdog::Seconds40)).unwrap();
    }
}

#[test]
fn the_charger_stays_quiet_while_the_deck_is_off() {
    let (bus, chip) = board(3, 12_000, 12_200, 20_000);
    let mut charger = Bq25792::new(bus.clone());
    let pack = Pack::Own(Cells::Three);
    block_on(power::configure_charger(&mut charger, pack, 500, Watchdog::Seconds40)).unwrap();
    block_on(power::check_pack(&mut charger, &mut Clock::default(), pack)).unwrap().unwrap();
    block_on(charger.set_input_current_limit(2_360)).unwrap();
    block_on(power::park_charger(&mut charger)).unwrap();
    assert!(!chip.borrow().charging_enabled());
    assert_eq!(chip.borrow().get(0x10) & 0x07, 0, "its watchdog would start the deck again");
    assert_eq!((chip.borrow().get(0x05), chip.borrow().get_word(0x06)), (48, 50));
    bus.fail_after(0);
    assert_eq!(block_on(power::park_charger(&mut charger)), Err(Error::Bus(BusError::Injected)));
}

#[test]
fn the_cutoff_needs_several_low_samples_and_latches() {
    let mut cutoff = Cutoff::default();
    for mv in [3_440, 3_440, 3_440, 3_460, 3_440, 3_440, 3_440] {
        assert!(!cutoff.sample(Cells::One, mv, false));
    }
    assert!(cutoff.sample(Cells::One, 3_449, false));
    // The unloaded cell recovers: still off, until there is power.
    assert!(cutoff.sample(Cells::One, 3_900, false));
    assert!(!cutoff.sample(Cells::One, 3_400, true));
    assert!(!cutoff.sample(Cells::One, 3_400, false));
    // Three cells: three times the voltage.
    let mut cutoff = Cutoff::default();
    assert!(!(0..10).any(|_| cutoff.sample(Cells::Three, 10_350, false)));
    assert!((0..4).any(|_| cutoff.sample(Cells::Three, 10_349, false)));
}

#[test]
fn the_charger_test_tells_the_faults_apart() {
    let test = |cells, vsys_mv, change: fn(&mut Charger)| {
        let (bus, chip) = board(cells, 11_400, vsys_mv, 0);
        change(&mut chip.borrow_mut());
        block_on(check_charger(bus, &mut Clock::default()))
    };
    let (outcome, found) = test(3, 11_500, |_| {});
    assert_eq!((outcome, found.cells), (Outcome::Pass, Some(Cells::Three)));
    assert_eq!(found.measurements.unwrap().vsys_mv, 11_500);
    assert_eq!(test(3, 3_000, |_| {}).0, Outcome::Fail(Reason::OutOfRange));
    assert_eq!(test(4, 14_000, |_| {}).0, Outcome::Fail(Reason::OutOfRange));
    assert_eq!(test(3, 11_500, |chip| chip.set(0x48, 0)).0, Outcome::Fail(Reason::WrongAnswer));
    assert_eq!(test(3, 11_500, |chip| chip.set(0x21, 0x80)).0, Outcome::Fail(Reason::PartFault));
    assert_eq!(test(3, 11_500, |chip| chip.adc_polls = FOREVER).0, Outcome::Fail(Reason::Timeout));
    let absent = block_on(check_charger(Bus::new(), &mut Clock::default()));
    assert_eq!(absent.0, Outcome::Fail(Reason::NoAnswer));
}

#[test]
fn the_charger_test_does_not_start_charging() {
    let (bus, chip) = board(3, 11_400, 11_500, 20_000);
    block_on(check_charger(bus, &mut Clock::default()));
    assert_eq!(chip.borrow().written, [0x14, 0x2E, 0x14]);
}

#[test]
fn the_battery_test_compares_the_pack_with_the_resistor() {
    let test = |cells, vbat_mv, with_gauge| {
        let (bus, _chip) = board(cells, vbat_mv, 11_500, 20_000);
        if with_gauge {
            bus.add(gauge::ADDRESS, Memory::of_words(&GAUGE_FULL));
        }
        let (_, found) = block_on(check_charger(bus.clone(), &mut Clock::default()));
        block_on(check_battery(bus, &found)).0
    };
    assert_eq!(test(3, 12_950, true), Outcome::Pass);
    assert_eq!(test(3, 11_400, false), Outcome::Pass);
    assert_eq!(test(3, 0, false), Outcome::Absent);
    assert_eq!(test(3, 3_900, false), Outcome::Fail(Reason::OutOfRange));
    assert_eq!(test(1, 12_950, true), Outcome::Fail(Reason::WrongAnswer));
    let nothing = block_on(check_battery(Bus::new(), &deck_core::selftest::ChargerFindings::default()));
    assert_eq!(nothing, (Outcome::Skipped, None));
}

#[test]
fn an_empty_power_bus_is_reported() {
    assert_eq!(block_on(PowerBus::scan(&mut Bus::new())), PowerBus::default());
    let (mut bus, _chip) = board(3, 0, 0, 0);
    bus.add(gauge::ADDRESS, Memory::of_words(&[]));
    let found = block_on(PowerBus::scan(&mut bus));
    assert!(found.charger && found.gauge && !found.expander_a && !found.expander_b);
}

#[test]
fn the_tally_counts_each_outcome_once() {
    let mut tally = Tally::default();
    for outcome in [Outcome::Pass, Outcome::Fail(Reason::Timeout), Outcome::Absent, Outcome::Skipped] {
        tally.add(outcome);
    }
    assert_eq!((tally.passed, tally.failed, tally.not_run), (1, 1, 2));
}

#[test]
fn start_up_goes_only_as_far_as_the_battery_allows() {
    let own = Pack::Own(Cells::Three);
    let apple = Pack::Apple { charge_mv: 13_050 };
    let out_of_range = StartUp::Halt(PackFault::VoltageOutOfRange);
    assert_eq!(StartUp::decide(Ok(own), 11_000), StartUp::Battery(own));
    assert_eq!(StartUp::decide(Ok(own), 999), StartUp::NoBattery(own));
    assert_eq!(StartUp::decide(Ok(own), 1_000), out_of_range);
    assert_eq!(StartUp::decide(Ok(apple), 0), out_of_range, "its gauge answers, so it is there");
    let wrong = StartUp::decide(Err(PackFault::WrongProgResistor), 11_000);
    assert_eq!(wrong, StartUp::Halt(PackFault::WrongProgResistor));
    assert_eq!((wrong.pack(), StartUp::NoBattery(own).pack()), (None, Some(own)));
}

#[test]
fn a_backwards_pack_is_noticed() {
    assert!(power::is_reversed(Pack::Own(Cells::One), 2_199));
    assert!(!power::is_reversed(Pack::Own(Cells::One), 2_200));
    assert!(!power::is_reversed(Pack::Apple { charge_mv: 13_050 }, 0));
}

#[test]
fn after_a_shutdown_only_a_charger_starts_the_deck() {
    let mut recovered = Cutoff::tripped();
    assert!(recovered.sample(Cells::One, 3_700, false));
    let mut plugged_in = Cutoff::tripped();
    assert!(!plugged_in.sample(Cells::One, 3_300, true));
    assert!(!plugged_in.sample(Cells::One, 3_700, false));
}
