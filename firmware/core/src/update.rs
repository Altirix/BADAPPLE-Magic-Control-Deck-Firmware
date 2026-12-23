//! Takes new firmware for this chip and for the Touch Bar's controller.

use deck_core::{
    deck::Input,
    update::{Answer, Part, Permission, Relay, Request},
};
use embassy_sync::{blocking_mutex::raw::ThreadModeRawMutex, channel::Channel, signal::Signal};
use embassy_time::{Duration, with_timeout};
use fw_nrf::{bluetooth::SharedFlash, update::Updates};

use crate::app;

/// How long the Touch Bar's controller may take for one page, or to look at a whole image.
pub const TOUCH_BAR_PATIENCE: Duration = Duration::from_secs(5);

/// When the power button was last pressed briefly, in ms.
pub static PRESSED: Signal<ThreadModeRawMutex, u64> = Signal::new();
/// For the Touch Bar's controller, and whether it will answer.
pub static TO_TOUCH_BAR: Channel<ThreadModeRawMutex, (Request, bool), 1> = Channel::new();
/// Its answer.
pub static FROM_TOUCH_BAR: Signal<ThreadModeRawMutex, Answer> = Signal::new();

/// Over the serial link, by way of its task.
struct SerialLink;

impl Relay for SerialLink {
    async fn pass(&mut self, request: Request, due: bool) -> Option<Answer> {
        FROM_TOUCH_BAR.reset();
        TO_TOUCH_BAR.send((request, due)).await;
        if due { with_timeout(TOUCH_BAR_PATIENCE, FROM_TOUCH_BAR.wait()).await.ok() } else { None }
    }
}

/// Takes updates, once someone pressed the power button for them.
#[embassy_executor::task]
pub async fn run(flash: &'static SharedFlash) -> ! {
    Updates::new(Part::Core, flash, SerialLink, Permission::Asked(None))
        .run(|| PRESSED.try_take(), |percent| app::handle(Input::Updating(percent)))
        .await
}
