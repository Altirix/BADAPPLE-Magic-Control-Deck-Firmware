//! Settings in flash, with the power going at the worst moments.

use deck_core::{
    capacity::Capacity,
    deck::Host,
    settings::{self, Settings},
    store::{Error, RECORD, Store},
};
use deck_sim::Flash;

const fn store(flash: &mut Flash) -> Store<&mut Flash, Settings> {
    Store::new(flash, 0, settings::VERSION)
}

fn light(level: u8) -> Settings {
    Settings { key_light: level, ..Settings::default() }
}

#[test]
fn blank_and_foreign_flash_hold_nothing() {
    for mut flash in [Flash::new(), Flash::used(0), Flash::used(0x5A)] {
        assert_eq!(store(&mut flash).load(), Ok(None));
        store(&mut flash).save(&light(7)).unwrap();
        assert_eq!(store(&mut flash).load(), Ok(Some(light(7))));
    }
}

#[test]
fn the_last_value_counts_and_pages_wear_evenly() {
    let mut flash = Flash::new();
    for round in 0..1_000_u32 {
        let value = light(u8::try_from(round % 251).unwrap());
        store(&mut flash).save(&value).unwrap();
        assert_eq!(store(&mut flash).load(), Ok(Some(value)));
    }
    assert!(flash.erased <= 1_000 / 64 + 1, "{} erases", flash.erased);
}

#[test]
fn every_setting_survives() {
    let mut value = Settings { preferred_host: Some(Host::Dongle), touch_bar_brightness: 1, ..light(2) };
    value.keyboard.media_first = true;
    value.battery_test = Some(Capacity { mah: u16::MAX, minutes: u16::MAX });
    value.haptics.strength = u8::MAX;
    value.haptics.softness = u8::MAX;
    let mut flash = Flash::new();
    store(&mut flash).save(&value).unwrap();
    assert_eq!(store(&mut flash).load(), Ok(Some(value)));
}

#[test]
fn losing_power_leaves_the_old_value_or_the_new_one() {
    // Every fill level of the log, and every step of a save.
    for filled in 1..=130_u8 {
        let mut before = Flash::new();
        for level in 1..=filled {
            store(&mut before).save(&light(level)).unwrap();
        }
        for steps in 0..=17 {
            let mut flash = before.clone();
            flash.lose_power_after(Some(steps));
            let saved = store(&mut flash).save(&light(200));
            flash.lose_power_after(None);
            let now = store(&mut flash).load().unwrap().unwrap();
            assert!(
                now == light(200) || (saved.is_err() && now == light(filled)),
                "{filled} {steps} {now:?}"
            );
            // And it still works afterwards.
            store(&mut flash).save(&light(201)).unwrap();
            assert_eq!(store(&mut flash).load(), Ok(Some(light(201))));
        }
    }
}

#[test]
fn settings_of_another_version_are_dropped() {
    let mut flash = Flash::new();
    store(&mut flash).save(&light(3)).unwrap();
    let mut newer = Store::<_, Settings>::new(&mut flash, 0, settings::VERSION + 1);
    assert_eq!(newer.load(), Ok(None));
    newer.save(&light(4)).unwrap();
    assert_eq!(newer.load(), Ok(Some(light(4))));
}

#[test]
fn a_value_longer_than_a_record_is_refused() {
    let mut flash = Flash::new();
    let mut long = Store::<_, Vec<u8>>::new(&mut flash, 0, 1);
    assert_eq!(long.save(&vec![1; RECORD]), Err(Error::TooLong));
}
