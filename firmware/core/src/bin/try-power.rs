//! Tries the supply: prints the charger's, the battery's and the ports' readings every second. It switches nothing on.
//! Plug chargers in and out, one port at a time.
#![no_std]
#![no_main]

use deck_core::{battery::Limits, bq25792::Bq25792, ch224q::Ch224q, gauge::Gauge, power::Pack};
use defmt::{error, info};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_time::{Delay, Timer};
use fw_core::{
    bench,
    board::Board,
    i2c::{Device, Port},
    settings,
};
use fw_nrf::Supply;
use panic_probe as _;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let _: Spawner = spawner;
    let mut board = Board::new(fw_nrf::start(Supply::External));
    let bus = bench::share(board.power_bus).await;
    let mut charger = Bq25792::new(Device::new(bus));
    let mut gauge = Gauge::new(Device::new(bus));
    loop {
        info!("----");
        match charger.cells().await {
            Ok(cells) => info!("cell count from the resistor: {}", cells),
            Err(problem) => error!("charger: {}", problem),
        }
        let mut input = false;
        match charger.measure(&mut Delay).await {
            Ok(now) => info!("{}", now),
            Err(problem) => error!("measuring: {}", problem),
        }
        match charger.status().await {
            Ok(status) => {
                input = status.vbus_present;
                info!("{}", status);
            }
            Err(problem) => error!("status: {}", problem),
        }
        let readings = gauge.read().await.ok();
        info!("Apple pack: {}", readings);
        if let Ok(pack) = charger.cells().await.map(|cells| Pack::identify(cells, readings.as_ref())) {
            match pack {
                Ok(pack) => info!("{}: {}", pack, Limits::new(pack, readings.as_ref(), &settings::OWN_PACK)),
                Err(problem) => error!("battery: {}", problem),
            }
        }
        // The ports' controllers are off without power on the input, and must not be fed through their pins.
        if input {
            for port in Port::ALL {
                info!("{}: {}", port, Ch224q::new(board.pd.port(port)).source().await.ok());
            }
        }
        board.led.toggle();
        Timer::after_secs(1).await;
    }
}
