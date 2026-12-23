//! What the core and the dongle share for taking new firmware over USB.

use core::convert::Infallible;

use deck_core::update::{Answer, MAX_PACKET, NRF52840, Part, Permission, Relay, Request, TRIAL_MS, Updater};
use embassy_embedded_hal::flash::partition::Partition;
use embassy_futures::join::join;
use embassy_nrf::usb::{Endpoint, In, Out};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embassy_usb::driver::{Endpoint as _, EndpointIn as _, EndpointOut as _};

use crate::bluetooth::{FlashPart, SharedFlash};

/// The nRF52840's flash.
const FLASH_SIZE: u32 = 0x10_0000;
/// How long the sender may be silent during an update.
const SILENCE: Duration = Duration::from_secs(10);
/// The answer must be on its way before the chip restarts.
const BEFORE_RESTART: Duration = Duration::from_millis(300);

/// From the computer. While it is full, the computer has to wait.
static REQUESTS: Channel<CriticalSectionRawMutex, Request, 4> = Channel::new();
/// To the computer.
static ANSWERS: Channel<CriticalSectionRawMutex, Answer, 2> = Channel::new();

/// The whole flash, addressed from its start.
#[must_use]
pub const fn all_of(flash: &'static SharedFlash) -> FlashPart {
    Partition::new(flash, 0, FLASH_SIZE)
}

/// Takes updates.
#[expect(missing_debug_implementations, reason = "holds the flash, which has no state to print")]
pub struct Updates<R>(Updater<FlashPart, FlashPart, R>);

impl<R: Relay> Updates<R> {
    /// For this program, in this flash.
    #[must_use]
    pub const fn new(part: Part, flash: &'static SharedFlash, relay: R, permission: Permission) -> Self {
        let next = Partition::new(flash, NRF52840.next, NRF52840.next_size());
        let state = Partition::new(flash, NRF52840.state, NRF52840.active.saturating_sub(NRF52840.state));
        Self(Updater::new(part, next, state, relay, permission))
    }

    /// Takes them for good. `allowed` returns the time in ms at which someone last agreed, once for each time, and
    /// `show` gets the progress in percent when it changes.
    pub async fn run(
        mut self,
        mut allowed: impl FnMut() -> Option<u64>,
        mut show: impl FnMut(Option<u8>),
    ) -> ! {
        // Whoever gets this far works. Requests wait meanwhile.
        Timer::at(Instant::from_millis(TRIAL_MS)).await;
        if let Err(problem) = self.0.passed_trial().await {
            defmt::error!("noting that this program works: {}", problem);
        }
        let mut shown = None;
        loop {
            let request = if self.0.percent().is_some() {
                with_timeout(SILENCE, REQUESTS.receive()).await.ok()
            } else {
                Some(REQUESTS.receive().await)
            };
            if let Some(request) = request {
                if let Some(at) = allowed() {
                    self.0.allow(at);
                }
                if let Some(answer) = self.0.handle(request, Instant::now().as_millis()).await {
                    if answer != Answer::Ready {
                        defmt::info!("update: {}", answer);
                    }
                    ANSWERS.send(answer).await;
                }
            } else {
                defmt::warn!("update: the computer is gone");
                self.0.give_up();
            }
            if shown != self.0.percent() {
                shown = self.0.percent();
                show(shown);
            }
            if self.0.must_restart() {
                Timer::after(BEFORE_RESTART).await;
                cortex_m::peripheral::SCB::sys_reset();
            }
        }
    }
}

/// Carries the messages between the computer and [`Updates`].
#[embassy_executor::task]
pub(crate) async fn carry(mut from: Endpoint<'static, Out>, mut to: Endpoint<'static, In>) -> ! {
    let requests = async {
        let mut packet = [0; 64];
        loop {
            from.wait_enabled().await;
            while let Ok(length) = from.read(&mut packet).await {
                if let Some(request) = packet.get(..length).and_then(Request::from_packet) {
                    REQUESTS.send(request).await;
                } else {
                    defmt::warn!("update: a message this firmware doesn't know");
                }
            }
        }
    };
    let answers = async {
        loop {
            let answer: Option<heapless::Vec<u8, MAX_PACKET>> = ANSWERS.receive().await.to_packet();
            // Nobody may be there to read it any more.
            if let Some(answer) = answer
                && !matches!(with_timeout(Duration::from_secs(1), to.write(&answer)).await, Ok(Ok(())))
            {
                defmt::warn!("update: an answer nobody took");
            }
        }
    };
    let (never, _): (_, Infallible) = join(requests, answers).await;
    never
}
