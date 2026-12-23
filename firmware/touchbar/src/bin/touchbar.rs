//! The Touch Bar controller's program: it shows the bar, passes touches on to it, and tells the nRF52840 what they
//! do. It runs its initialisation tests at every start and gives the results to the nRF52840 when asked.
#![no_std]
#![no_main]

use deck_core::{
    bar::{Action, Bar, Light, Reel, state::State},
    keyboard::keymap::Command,
    link::{FromTouchBar, Link, PROTOCOL, ToTouchBar},
    panel::Shape,
    selftest::Model,
    touch::Contact,
};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_rp::uart::{self, BufferedUart};
use embassy_sync::{blocking_mutex::raw::ThreadModeRawMutex, channel::Channel, signal::Signal};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use fw_touchbar::{
    board,
    checks::{self, Results},
    display::Display,
    film,
    touch::{Error, Touch},
    update::Updates,
};
use panic_probe as _;
use static_cell::ConstStaticCell;

type ToCore = Link<BufferedUart, FromTouchBar, ToTouchBar>;

/// How often the bar is looked at when nothing else happens: for its clocks, and for the pauses between presses.
const TICK: Duration = Duration::from_millis(10);
/// The same while a film plays: drawing it takes most of the time there is.
const FILM_TICK: Duration = Duration::from_millis(1);
/// The pause before the touch panel gets another chance.
const TOUCH_RETRY: Duration = Duration::from_secs(5);
/// How long the touch panel waits to hear which model it is on, so that it does not start with the wrong firmware.
const MODEL_WAIT: Duration = Duration::from_secs(3);

/// What the fingers did.
static CONTACTS: Channel<ThreadModeRawMutex, Contact, 32> = Channel::new();
/// The model, when the core has said which it is or has changed its mind.
static MODEL: Signal<ThreadModeRawMutex, Model> = Signal::new();

/// The film, and its last pictures.
static REEL: ConstStaticCell<Reel<'static>> = ConstStaticCell::new(Reel::new());

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let mut board = board::start();
    defmt::info!("touch bar {}", env!("CARGO_PKG_VERSION"));

    let updates = Updates::new(board.flash, board.watchdog);
    // The core says which bar it is with its first message. Until then it is the longer one.
    let model = Model::A1990;
    let mut display = Display::start(board.display, Shape::of(model)).await;
    let results = checks::run(&mut board.panel_bus, &mut display, board.touch_detect).await;
    for (check, outcome) in results {
        defmt::info!("{}: {}", check, outcome);
    }

    if let Ok(task) = touch(Touch::new(board.touch, model)) {
        spawner.spawn(task);
    } else {
        defmt::error!("no room for the touch task");
    }

    let reel = REEL.take();
    let film = film::find().ok();
    defmt::info!("film: {} pictures", film.map_or(0, |film| film.pictures()));
    reel.load(film);

    let mut program = Program {
        link: ToCore::new(board.link),
        display,
        bar: Bar::new(Shape::of(model).length),
        reel,
        light: None,
        model: None,
        brightness: State::START.brightness,
        results,
        updates,
        is_updating: false,
    };
    let mut result = program.link.send(FromTouchBar::Hello { protocol: PROTOCOL }).await;
    loop {
        if let Err(error) = result {
            defmt::warn!("link: {}", error);
            Timer::after_millis(10).await;
        }
        result = program.step().await;
    }
}

/// Reads the touch panel. Reading must not be cancelled, so it has a task of its own.
#[embassy_executor::task]
async fn touch(mut touch: Touch) {
    if let Ok(model) = with_timeout(MODEL_WAIT, MODEL.wait()).await {
        touch.fit(model);
    }
    loop {
        let error = follow(&mut touch).await;
        defmt::error!("touch panel: {}", error);
        // Only another model's firmware would change these.
        if matches!(error, Error::NoFirmware | Error::BadFirmware) {
            touch.fit(MODEL.wait().await);
        } else {
            Timer::after(TOUCH_RETRY).await;
        }
    }
}

/// Starts the touch panel and passes on what it says, until it fails.
async fn follow(touch: &mut Touch) -> Error {
    let mut contacts = touch.start().await;
    loop {
        match contacts {
            Ok(contacts) => {
                for contact in contacts {
                    CONTACTS.send(contact).await;
                }
            }
            Err(error) => return error,
        }
        contacts = match select(touch.wait(), MODEL.wait()).await {
            Either::First(Ok(())) => touch.read().await,
            Either::First(Err(error)) => Err(error),
            Either::Second(model) => {
                touch.fit(model);
                touch.start().await
            }
        };
    }
}

struct Program {
    link: ToCore,
    display: Display,
    bar: Bar,
    reel: &'static mut Reel<'static>,
    /// What the display was last told.
    light: Option<Light>,
    /// What the core said. Until then the bar is the longer one.
    model: Option<Model>,
    /// The last brightness the core sent.
    brightness: u8,
    results: Results,
    updates: Updates,
    /// The bar shows how far an update is.
    is_updating: bool,
}

impl Program {
    /// Waits for something to happen and brings the bar up to date.
    async fn step(&mut self) -> Result<(), uart::Error> {
        self.updates.tick().await;
        let tick = if self.bar.secret(now()).is_some() { FILM_TICK } else { TICK };
        // Both can be cancelled without losing anything.
        match select3(self.link.receive(), CONTACTS.receive(), Timer::after(tick)).await {
            Either3::First(message) => self.message(message?).await?,
            Either3::Second(contact) => self.bar.touch(contact, now()),
            Either3::Third(()) => {}
        }
        // The fingers first: drawing takes longer than they do.
        while let Ok(contact) = CONTACTS.try_receive() {
            self.bar.touch(contact, now());
        }
        while let Some(action) = self.bar.next_action(now()) {
            match action {
                Action::Held(press) => self.link.send(FromTouchBar::Held(press)).await?,
                Action::Command(command) => self.link.send(FromTouchBar::Command(command)).await?,
                // The bar has taken it over itself, and `show` tells the display. The core keeps it.
                Action::Brightness(level) => {
                    self.brightness = level;
                    self.link.send(FromTouchBar::Command(Command::BarBrightness(level))).await?;
                }
            }
        }
        self.show().await;
        Ok(())
    }

    /// Shows what changed.
    async fn show(&mut self) {
        // Also in the dark: drawing keeps the bar's clocks going, and one that runs out turns the light on.
        if let Some(changed) = self.bar.draw_with(self.reel, self.display.frame(), now()) {
            self.display.update(changed).await;
        }
        let light = self.bar.light(now());
        if self.light == Some(light) {
            return;
        }
        match light {
            Light::On(level) => {
                self.display.brightness(level);
                if self.light == Some(Light::Off) {
                    self.display.light(true);
                }
            }
            Light::Off => self.display.light(false),
        }
        self.light = Some(light);
    }

    /// Changes to the bar of another model.
    fn fit(&mut self, model: Model) {
        let shape = Shape::of(model);
        self.model = Some(model);
        self.display.reshape(shape);
        self.bar = Bar::new(shape.length);
        self.bar.brightness(self.brightness);
        MODEL.signal(model);
    }

    /// Acts on a message from the core.
    async fn message(&mut self, message: ToTouchBar) -> Result<(), uart::Error> {
        self.updates.heard();
        match message {
            ToTouchBar::Update(request) => {
                if let Some(answer) = self.updates.handle(request).await {
                    self.link.send(FromTouchBar::Update(answer)).await?;
                }
                if self.updates.must_restart() {
                    // The answer must be out before.
                    Timer::after_millis(50).await;
                    self.updates.restart();
                }
                Ok(())
            }
            ToTouchBar::Hello { protocol } => {
                if protocol != PROTOCOL {
                    defmt::error!(
                        "the core speaks protocol {}, this firmware {}: update both",
                        protocol,
                        PROTOCOL
                    );
                }
                self.link.send(FromTouchBar::Hello { protocol: PROTOCOL }).await
            }
            ToTouchBar::Brightness(level) => {
                self.brightness = level;
                self.bar.brightness(level);
                Ok(())
            }
            ToTouchBar::State(state) => {
                if self.model != Some(state.model) {
                    self.fit(state.model);
                }
                self.bar.deck(state, now());
                if state.updating.is_some() || self.is_updating {
                    self.is_updating = state.updating.is_some();
                    self.bar.updating(state.updating, now());
                }
                Ok(())
            }
            ToTouchBar::InUse => {
                self.bar.keep_awake(now());
                Ok(())
            }
            ToTouchBar::SelfTest => {
                for &(check, outcome) in &self.results {
                    self.link.send(FromTouchBar::Check { check, outcome }).await?;
                }
                self.link.send(FromTouchBar::SelfTestDone).await
            }
        }
    }
}

fn now() -> u64 {
    Instant::now().as_millis()
}
