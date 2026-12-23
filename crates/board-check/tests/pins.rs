//! The firmware's pin tables against the boards.
//!
//! A line of a table reads `name: P0_23 = "LED_STATUS",`. Every such line must match the netlist, and every net
//! of the netlist must be in the table.
#![expect(clippy::unwrap_used, clippy::expect_used, reason = "test helpers may panic: that fails the test")]

use std::{collections::BTreeMap, fs, path::Path};

type Pins = BTreeMap<String, String>;

/// Lands left off the core board and the dongle: tracks run under these pins (hardware `docs/bring-up.md`).
const NO_LAND: [&str; 10] =
    ["P0_04", "P0_08", "P0_10", "P0_12", "P0_13", "P0_17", "P0_22", "P0_29", "P1_06", "P1_15"];
/// Used by the chip itself: the footprints of the crystal that is not fitted, and reset.
const NOT_GPIO: [&str; 3] = ["NRF_XL1", "NRF_XL2", "NRF_RESET_L"];

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn netlist(controller: &str) -> Pins {
    let text = fs::read_to_string(root().join("hardware/pins.json")).unwrap();
    let mut boards: BTreeMap<String, Pins> = serde_json::from_str(&text).unwrap();
    let pins = boards.remove(controller).unwrap();
    let rename = |pin: String| pin.replace('.', "_").replace("GPIO", "PIN_");
    pins.into_iter()
        .filter(|(_, net)| !NOT_GPIO.contains(&net.as_str()))
        .map(|(pin, net)| (rename(pin), net))
        .collect()
}

fn table(source: &str) -> Pins {
    let mut pins = Pins::new();
    for line in source.lines() {
        let Some((left, net)) = line.trim().split_once(" = \"") else { continue };
        let Some((_, pin)) = left.split_once(": ") else { continue };
        if pin.starts_with("P0_") || pin.starts_with("P1_") || pin.starts_with("PIN_") {
            let net = net.split('"').next().unwrap().to_owned();
            assert_eq!(pins.insert(pin.to_owned(), net), None, "{pin} is in the table twice");
        }
    }
    pins
}

fn firmware(controller: &str) -> String {
    let path = root().join("firmware").join(controller).join("src/board.rs");
    fs::read_to_string(&path).expect("every controller has a board.rs")
}

#[test]
fn core_pins_match_the_schematic() {
    assert_eq!(table(&firmware("core")), netlist("core"));
}

#[test]
fn dongle_pins_match_the_schematic() {
    assert_eq!(table(&firmware("dongle")), netlist("dongle"));
}

#[test]
fn touch_bar_pins_match_the_schematic() {
    assert_eq!(table(&firmware("touchbar")), netlist("touchbar"));
}

#[test]
fn pins_without_a_land_are_never_named() {
    for controller in ["core", "dongle", "nrf"] {
        for file in sources(&root().join("firmware").join(controller).join("src")) {
            let text = fs::read_to_string(&file).unwrap();
            for pin in NO_LAND {
                assert!(!text.contains(pin), "{} uses {pin}", file.display());
            }
        }
    }
}

/// The wake-up settings go to the registers by number.
#[test]
fn wake_up_pins_match_the_schematic() {
    let (source, pins) = (firmware("core"), netlist("core"));
    assert!(source.contains("P1.pin_cnf(4)") && pins["P1_04"] == "CHG_INT_L");
    assert!(source.contains("P0.pin_cnf(26)") && pins["P0_26"] == "PWR_BTN_L");
}

#[test]
fn a_panic_stops_charging_on_the_right_pins() {
    let (source, pins) = (firmware("core"), netlist("core"));
    assert!(source.contains("P1.outset().write(|out| out.set_pin(5, true))") && pins["P1_05"] == "CHG_CE_L");
    assert!(source.contains("P1.outclr().write(|out| out.set_pin(2, true))") && pins["P1_02"] == "HAPTIC_EN");
}

fn sources(directory: &Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(sources(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// The change between the display's two modes goes to the registers by number.
#[test]
fn display_lanes_match_the_schematic() {
    let (source, pins) = (firmware("touchbar"), netlist("touchbar"));
    let lanes: [(&str, &[(&str, &str)]); 5] = [
        ("CLOCK_LOW: u32 = 1 << 9;", &[("PIN_9", "DSI_LP_CLK")]),
        ("POSITIVE_LOW: u32 = 1 << 10;", &[("PIN_10", "DSI_LP_D0P")]),
        ("NEGATIVE_LOW: u32 = 1 << 11;", &[("PIN_11", "DSI_LP_D0N")]),
        ("CLOCK_HIGH: [usize; 2] = [12, 13];", &[("PIN_12", "DSI_HS_CLKP"), ("PIN_13", "DSI_HS_CLKN")]),
        ("DATA_HIGH: [usize; 2] = [14, 15];", &[("PIN_14", "DSI_HS_D0P"), ("PIN_15", "DSI_HS_D0N")]),
    ];
    for (line, nets) in lanes {
        assert!(source.contains(line), "{line}");
        assert!(nets.iter().all(|(pin, net)| pins[*pin] == *net), "{line}");
    }
}
