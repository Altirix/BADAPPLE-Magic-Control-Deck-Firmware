//! The core board's initialisation tests.
//!
//! They run once, in the order the board comes up, and then everything that has a sensor is printed as it is
//! touched. Charging stays off, the haptic boost stays off, and no port is asked for another voltage.
#![no_std]
#![no_main]

use deck_core::{
    applespi::{Command, Event},
    ch224q::Ch224q,
    gauge::Gauge,
    keyboard::matrix::{Contacts, Matrix},
    link::{FromTouchBar, PROTOCOL, ToTouchBar},
    power::{Pack, StartUp},
    selftest::{self, ChargerFindings, Model, Outcome, PowerBus, Reason, Tally},
};
use defmt::{error, info, warn};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_futures::join::join4;
use embassy_nrf::{
    gpio::{Input, Output},
    pac,
    radio::ieee802154::Radio,
};
use embassy_sync::mutex::Mutex;
use embassy_time::{Delay, Duration, Timer, with_timeout};
use fw_core::{
    board::{Board, Irqs, LinkPort},
    i2c::{Device, PdBuses, Port, SharedBus},
    link::{self, Link},
    trackpad::Trackpad,
};
use fw_nrf::{Supply, checks, radio};
use panic_probe as _;
use static_cell::StaticCell;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    // One test at a time: no other tasks.
    let _: Spawner = spawner;
    static BUS: StaticCell<SharedBus> = StaticCell::new();

    let mut board = Board::new(fw_nrf::start(Supply::External));
    let mut tally = Tally::default();
    board.led.set_high();
    info!(
        "core self-test {}, reset reasons {=u32:b}",
        env!("CARGO_PKG_VERSION"),
        fw_nrf::take_reset_reasons().0
    );

    let (outcome, ppm) = checks::clocks().await;
    report(&mut tally, "clocks", outcome);
    info!("  the RC oscillator is {} ppm fast", ppm);
    report(&mut tally, "DC/DC converters off", checks::converters_off());
    let (outcome, mv) = checks::supply(board.adc, Irqs).await;
    report(&mut tally, "3.3 V supply", outcome);
    info!("  {} mV", mv);

    report(&mut tally, "power button at rest", at_rest(board.button.is_high()));
    report(&mut tally, "charger interrupt at rest", at_rest(board.charger_int.is_high()));
    let mut idle = board.power_bus.is_idle().await;
    if !idle {
        warn!("  the power bus is stuck, trying to free it");
        board.power_bus.free().await;
        idle = board.power_bus.is_idle().await;
    }
    report(&mut tally, "power bus at rest", at_rest(idle));

    let bus = BUS.init(Mutex::new(board.power_bus));
    let mut device = Device::new(bus);
    let (outcome, findings) = selftest::check_charger(device.clone(), &mut Delay).await;
    report(&mut tally, "charger", outcome);
    info!("  {}", findings);
    let (outcome, gauge) = selftest::check_battery(device.clone(), &findings).await;
    report(&mut tally, "battery", outcome);
    info!("  gauge: {}", gauge);
    check_ports(&mut tally, &mut board.pd, &findings).await;

    let usb = pac::POWER.usbregstatus().read().vbusdetect();
    report(&mut tally, "USB power on right port A", if usb { Outcome::Pass } else { Outcome::Absent });
    let mut transceiver = Radio::new(board.radio, Irqs);
    let (outcome, range) = radio::ping(&mut transceiver).await;
    report(&mut tally, "radio, with the dongle", outcome);
    info!("  {}", range);

    let found = start_up(&device, &findings).await;
    if found.is_none_or(|found| found.pack().is_none()) {
        error!("the battery and the charger's settings don't fit: the rails stay off ({})", found);
        report(&mut tally, "everything behind the rails", Outcome::Skipped);
        finish(&tally, &mut board.led).await;
        return;
    }

    board.rails.peripherals_on().await;
    let model = PowerBus::scan(&mut device).await.model();
    report(&mut tally, "keyboard expanders", model.map_or_else(Outcome::Fail, |_| Outcome::Pass));
    info!("  this is an {}", model);
    let mut matrix = Matrix::new(Device::new(bus), Device::new(bus));
    if model == Ok(Model::A2141) {
        report(&mut tally, "keyboard matrix, no key pressed", selftest::check_matrix(&mut matrix).await);
    }
    let mut trackpad = Trackpad::open(board.trackpad).await;
    report(&mut tally, "trackpad", check_trackpad(&mut trackpad).await);

    board.rails.touch_bar_on().await;
    check_touch_bar(&mut tally, board.link).await;

    finish(&tally, &mut board.led).await;
    info!("press keys, touch the trackpad, press the power button: each is printed");
    join4(
        print_trackpad(&mut trackpad),
        print_matrix(&mut matrix, model == Ok(Model::A2141)),
        print_button(&mut board.button),
        blink(&mut board.led),
    )
    .await;
}

fn report(tally: &mut Tally, name: &str, outcome: Outcome) {
    tally.add(outcome);
    match outcome {
        Outcome::Pass => info!("PASS    {}", name),
        Outcome::Fail(reason) => error!("FAIL    {}: {}", name, reason),
        Outcome::Absent => warn!("ABSENT  {}", name),
        Outcome::Skipped => warn!("SKIPPED {}", name),
    }
}

const fn at_rest(high: bool) -> Outcome {
    if high { Outcome::Pass } else { Outcome::Fail(Reason::LineLevel) }
}

/// The tests are over. The LED stays on if one failed.
async fn finish(tally: &Tally, led: &mut Output<'static>) {
    info!("{} passed, {} failed, {} not run", tally.passed, tally.failed, tally.not_run);
    if tally.failed == 0 {
        led.set_low();
    }
    Timer::after_millis(100).await;
}

async fn start_up(device: &Device, findings: &ChargerFindings) -> Option<StartUp> {
    let gauge = Gauge::new(device.clone()).read().await.ok();
    let pack = Pack::identify(findings.cells?, gauge.as_ref());
    Some(StartUp::decide(pack, findings.measurements?.vbat_mv))
}

async fn check_ports(tally: &mut Tally, pd: &mut PdBuses, findings: &ChargerFindings) {
    // The controllers run from the ports: with no power there, this would feed them through their pins.
    if findings.measurements.is_none_or(|now| now.vbus_mv < 4_000) {
        report(tally, "USB-PD controllers", Outcome::Skipped);
        return;
    }
    for port in Port::ALL {
        let source = Ch224q::new(pd.port(port)).source().await.ok();
        info!("  {}: {}", port, source);
        report(tally, "USB-PD controller", if source.is_some() { Outcome::Pass } else { Outcome::Absent });
    }
}

async fn check_trackpad(trackpad: &mut Trackpad) -> Outcome {
    if let Err(error) = trackpad.send(Command::Identify).await {
        info!("  {}", error);
        return Outcome::Absent;
    }
    for _ in 0..10 {
        if with_timeout(Duration::from_millis(500), trackpad.wait()).await.is_err() {
            return Outcome::Fail(Reason::Timeout);
        }
        match trackpad.read().await {
            Ok(Event::Identity { model, flags }) => {
                info!("  model {}, flags {=u8:x}", model, flags);
                return match trackpad.send(Command::EnableMultitouch).await {
                    Ok(()) => Outcome::Pass,
                    Err(_) => Outcome::Fail(Reason::WrongAnswer),
                };
            }
            Ok(event) => info!("  {}", event),
            Err(error) => warn!("  {}", error),
        }
    }
    Outcome::Fail(Reason::WrongAnswer)
}

async fn check_touch_bar(tally: &mut Tally, port: LinkPort) {
    let mut link = link::open(port);
    let outcome = match greet(&mut link).await {
        // Also what a controller without firmware looks like.
        None => Outcome::Absent,
        Some(PROTOCOL) => Outcome::Pass,
        Some(_) => Outcome::Fail(Reason::WrongAnswer),
    };
    report(tally, "Touch Bar link", outcome);
    if outcome != Outcome::Pass {
        return;
    }
    if let Err(error) = link.send(ToTouchBar::SelfTest).await {
        warn!("  {}", error);
    }
    loop {
        match with_timeout(Duration::from_secs(5), link.receive()).await {
            Ok(Ok(FromTouchBar::Check { check, outcome })) => {
                info!("  {}", check);
                report(tally, "Touch Bar", outcome);
            }
            Ok(Ok(FromTouchBar::SelfTestDone)) => return,
            Ok(Ok(FromTouchBar::Hello { .. } | FromTouchBar::Key { .. })) => {}
            Ok(Err(error)) => warn!("  {}", error),
            Err(_) => return report(tally, "Touch Bar results", Outcome::Fail(Reason::Timeout)),
        }
    }
}

/// Says hello until the Touch Bar answers with its protocol. It first runs its own tests, for a few seconds.
async fn greet(link: &mut Link) -> Option<u8> {
    for _ in 0..30 {
        if let Err(error) = link.send(ToTouchBar::Hello { protocol: PROTOCOL }).await {
            warn!("  {}", error);
        }
        if let Ok(Ok(FromTouchBar::Hello { protocol })) =
            with_timeout(Duration::from_millis(300), link.receive()).await
        {
            return Some(protocol);
        }
    }
    None
}

async fn print_trackpad(trackpad: &mut Trackpad) {
    loop {
        trackpad.wait().await;
        match trackpad.read().await {
            Ok(event) => info!("trackpad: {}", event),
            Err(error) => {
                warn!("trackpad: {}", error);
                Timer::after_millis(200).await;
            }
        }
    }
}

/// Prints the crossing of every key pressed: what `A2141_LAYOUT` is to be filled in from.
async fn print_matrix(matrix: &mut Matrix<Device>, fitted: bool) {
    if !fitted {
        return;
    }
    let mut before = Contacts::OPEN;
    loop {
        match matrix.scan().await {
            Ok(now) if now != before => {
                for (y, x) in now.closed() {
                    info!("key: A2141_LAYOUT[{}][{}]", y, x);
                }
                info!("key: modifiers {=u8:03b}", now.modifiers);
                before = now;
            }
            Ok(_) => {}
            Err(error) => warn!("keyboard: {}", error),
        }
        Timer::after_millis(20).await;
    }
}

async fn print_button(button: &mut Input<'static>) {
    loop {
        button.wait_for_low().await;
        info!("power button pressed");
        Timer::after_millis(20).await;
        button.wait_for_high().await;
        info!("power button released");
        Timer::after_millis(20).await;
    }
}

async fn blink(led: &mut Output<'static>) {
    loop {
        Timer::after_millis(900).await;
        led.toggle();
        Timer::after_millis(100).await;
        led.toggle();
    }
}
