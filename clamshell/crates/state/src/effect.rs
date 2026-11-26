//! What goes out: what the state asks the outside world to do ([`Effect`]).

use std::sync::Arc;

use clamshell_library::Launch;

use crate::bottom::keyboard::Stroke;
use crate::levels::{Share, Sound};
use crate::nav::pad::PadRoute;
use crate::radios::bluetooth;
use crate::radios::wifi;
use crate::session::launch_unit::LaunchUnit;
use crate::settings::Values;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Start this entry, by its launch command or Steam id and its file, with these settings. Its
    /// environment is [`crate::settings::launch_env`] of the settings and `tile_env`, the Env tile's
    /// variables for it; the settings are for that alone, the hardware gets its settings by
    /// [`Effect::Apply`]. It runs in its own unit and in its own group.
    Launch {
        entry: Arc<str>,
        unit: LaunchUnit,
        settings: Values,
        tile_env: Vec<(String, String)>,
        launch: Launch,
    },
    /// The settings the hardware is to have changed (see [`crate::State::hardware_settings`]). They are
    /// the entry's (`entry`) whose window is waited for to come in front, or the running entry's in
    /// force, or the global ones while nothing runs, including when an entry ends. Apply them now.
    Apply {
        entry: Option<Arc<str>>,
        settings: Values,
    },
    /// A player's keymap in force changed, and the pad remaps that player's input by it. It is the game's
    /// own keymap or the one for all games. The Default keymap has id 0 and no bindings.
    Keymap(crate::device_view::controllers::Player, crate::keymap::Keymap),
    /// Write one of ClamShell's files.
    Save(Save),
    /// The fingers pointing in one touch frame, for the virtual touchpad.
    Touchpad(Vec<crate::bottom::touch::Contact>),
    /// Make the virtual touchpad the second screen's size and resolution, or none while they aren't
    /// known. It is made before any finger, since libinput takes a moment to see a new device.
    SizeTouchpad(Option<crate::bottom::touch::TouchLayout>),
    /// Where the controller's input goes now.
    PadRoute(PadRoute),
    /// Report the first game-pad input while the top window lacks keyboard focus.
    PadActivity(bool),
    /// Open the gyro's stream (true) or close it (false). It is open only while a keymap uses it (see
    /// [`crate::sync`]), since a stream that runs wakes the device hundreds of times a second. The pad
    /// thread also opens it by itself for a calibration ([`Effect::CalibrateGyro`]).
    Gyro(bool),
    /// Let the controllers that can report slowly do so (true), or at their full rate again (false). It is
    /// true while the screens are off (see [`crate::sync`]): the Thor's built-in controller reports 125
    /// times a second, at rest too, which keeps its CPUs from their deepest idle; slowed, a button still
    /// wakes the screens.
    PadIdle(bool),
    /// End an entry's slice, which holds all its launches. Normally it is stopped: systemd asks its
    /// processes to end, then kills what is left after its timeout. With `force` it is killed at once.
    EndRun {
        key: String,
        force: bool,
    },
    /// Run one of a runner's commands: `stop`, for an entry that runs in another program's processes, or
    /// `pause` or `resume` (see [`crate::session::background`]).
    RunnerCommand(Vec<String>),
    /// Ask a launcher running without a window to show one, by its command for it
    /// (`launchers::show_command`), which hands the request to the running launcher. It is not waited
    /// for or ended: a launcher still starting may hold it until it is up.
    ShowLauncher(Vec<String>),
    /// Run a runner's `awake` command, which says whether its app on screen keeps the screen on. The
    /// answer comes back as [`crate::idle::IdleEvent::KeptAwake`].
    AskAwake(Vec<String>),
    /// Freeze or thaw an entry's slice, which holds all its launches' processes (see
    /// [`crate::session::background`]).
    Freeze {
        slice: String,
        frozen: bool,
    },
    /// Find an icon for `entry`, which was found by its window and has no desktop file, by looking up its
    /// app id in the icon themes (see [`crate::Reading::Icon`]).
    FindIcon {
        entry: Arc<str>,
        app_id: String,
    },
    /// Adopt a program not started by ClamShell, found by its tray icon. Its process and the ones it
    /// started are moved into `unit`'s scope, in the entry's slice, as a launch of that entry. Not
    /// used for a program run by a systemd service, which belongs to the service.
    Adopt {
        unit: LaunchUnit,
        pid: u32,
    },
    /// Ask processes to end (SIGTERM), or kill them with `force`. This is for a program not started by
    /// ClamShell: one found by its tray icon and not moved into a scope of ours, or one in the battery
    /// tab's list.
    EndProcesses {
        pids: Vec<u32>,
        force: bool,
    },
    /// Ask the tray thread to show a program or to click an entry in its menu.
    Tray(crate::session::tray::TrayCommand),
    /// Write these lines to the control socket of entry `key`'s launch (see [`crate::session::enqueue`]).
    Enqueue {
        key: String,
        lines: Vec<String>,
    },
    /// Tell the browse thread a folder to list and watch, or the files in use.
    Browse(crate::library_view::files::BrowseCommand),
    /// A file operation, for the files thread.
    Files(crate::library_view::files::FileOp),
    /// Run one of ClamShell's own tools from the Tools tab. `rescan` reads the library again. `refetch`
    /// tries again for metadata that wasn't found, then rescans.
    Tool(clamshell_library::Tool),
    /// Write library.json as this, then read the library again (the Library's edit mode).
    WriteLibrary(std::sync::Arc<clamshell_library::config::Config>),
    /// The entries the Library shows, the selected one first. Fetch their metadata before the rest.
    FetchFirst(Vec<Arc<str>>),
    /// Read where mpv left the video `file` of `entry` when it stopped playing. The answer comes back as
    /// [`crate::LaunchEvent::Position`].
    ReadPosition {
        entry: Arc<str>,
        file: std::path::PathBuf,
    },
    /// Record a play (clamshell-system's `store`).
    RecordPlay {
        entry: Arc<str>,
        start: u64,
        duration: u64,
    },
    /// Set the output volume and mute, an app's volume and mute, or the output. Readings name `number` as
    /// the last command carried out once it has been (see [`crate::levels::Levels`]).
    Sound {
        sound: Sound,
        number: u64,
    },
    /// Set the screens' brightness. Each backlight is set to `level` times its share, the second screen's
    /// (the profile's bottom backlight) to `bottom` times its share, which is `level` but while that screen
    /// is dimmed alone. All are 0-100, and a backlight without a share counts as 100. With `headroom` (see
    /// [`crate::State::headroom_wanted`]) the top screen's backlight is driven brighter than its level and
    /// the picture drawn dimmer to match, and the thread reports each step as [`crate::Reading::Headroom`].
    Brightness {
        level: u8,
        bottom: u8,
        shares: Vec<Share>,
        headroom: bool,
    },
    /// What the stick lights show, left then right (see [`crate::lights`]). Sent when it changes, and
    /// again after sleep, which turns them off.
    Lights([crate::lights::Lit; 2]),
    Wifi(wifi::Command),
    Bluetooth(bluetooth::Command),
    /// Start (true) or stop reading something for a tab while it is open.
    Watch(Watch, bool),
    /// Sleep, for idle in the device's session. Suspends, then hibernates where the system can.
    Sleep,
    /// What the Power tab's Sleep, Restart or Shut down asks of logind, in the device's session (see
    /// [`crate::power`]): sleep at once, as [`Effect::Sleep`] does without asking whether the machine is
    /// busy; reboot; power off. A refusal comes back as [`crate::Event::PowerFailed`].
    Power(crate::power::PowerAct),
    /// Ask the account helper to do something (see [`crate::setup::account`]). A change is reported and
    /// the account is then read again.
    Account(crate::setup::account::AccountCommand),
    /// Set the system's time zone by its tzdata name. The time zones are read again afterwards.
    SetTimeZone(String),
    /// Turn network time (NTP) on or off. The time is read again afterwards.
    SetNtp(bool),
    /// Step one field of the system's clock, in local time. A month on from the 31st lands on the last
    /// day of that month. The time is read again afterwards.
    StepClock(crate::status::time::ClockField, i8),
    /// A program's notification closed, for the reason given: emit `NotificationClosed` on the bus (see
    /// [`crate::notifications`]).
    NotificationClosed {
        id: u32,
        reason: crate::notifications::CloseReason,
    },
    /// An app's file chooser answered (see [`crate::portal`]): the paths chosen, none if the pick was
    /// cancelled.
    FileChosen {
        request: u32,
        paths: Vec<std::path::PathBuf>,
    },
    /// A program's notification was tapped: emit `ActionInvoked` with its default action's key.
    ActionInvoked {
        id: u32,
        key: Arc<str>,
    },
    /// Calibrate the gyro from its next second of readings, with the device held still. The result comes
    /// back as [`crate::Event::GyroCalibrated`].
    CalibrateGyro,
    /// Calibrate the sticks and triggers, on the pad thread (`clamshell_system`'s `input::pad::calibrator`). Progress
    /// and the end come back as [`crate::Event::Calibration`].
    CalibrateController,
    /// How many players there are and the players by controller key, for the pad thread, sent when they
    /// change (see
    /// [`crate::device_view::controllers`]).
    Players(crate::device_view::controllers::Players),
    /// Calibrate the top screen's refresh rate with thor-panel-calibration. The end comes back as
    /// [`crate::Event::RefreshCalibrated`].
    CalibrateRefresh,
    /// Read the installed graphics component versions again.
    ReadInstalled,
    /// What the compositor carries out itself. The system's dispatcher passes it by.
    Compositor(Compositor),
}

/// The effects the compositor carries out itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Compositor {
    /// A key of the on-screen keyboard down for the focused app, with its modifiers. It is held until
    /// [`Compositor::KeyUp`]; again while held, it is the same key repeating.
    Key(Stroke),
    /// The key is let go.
    KeyUp(crate::bottom::keyboard::Key),
    /// Ask these windows to close, as their own close buttons would.
    Close(Vec<i64>),
    /// The screens' power, sent when it changes and when it is to be set again (the same value twice
    /// means set it again). `top` is whether the screens are on, which idle turns off together; `bottom`
    /// is whether the second screen is on while they are (see [`crate::State::bottom_off`]).
    Outputs { top: bool, bottom: bool },
    /// The main screen's refresh rate in Hz, where 0 means the rate it had at start. It follows the
    /// settings in force, and a launch's settings from the moment it starts, so the rate changes before
    /// the game's window shows.
    Refresh(u16),
    /// Which way two fingers scroll on a touchpad: the program in force's
    /// ([`crate::settings::Setting::Scrolling`]). The compositor starts with it natural.
    Scrolling(crate::settings::Scrolling),
    /// Save both screens to a file. The result comes back as [`crate::Event::Screenshot`].
    Screenshot,
    /// Export the in-process compositor's bounded window-event ring.
    DumpWindowEvents(std::path::PathBuf),
    /// End ClamShell.
    Quit,
}

/// The pixels of a screenshot ([`Compositor::Screenshot`]), from the compositor to the file the system
/// saves: opaque SDR RGBA8, the top row first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotPixels {
    pub size: (u32, u32),
    pub rgba: Vec<u8>,
}

/// What a tab watches while it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Watch {
    /// The outputs and the apps playing.
    Audio,
    /// The backlights.
    Backlights,
    /// The networks in range (scanned while watched).
    Wifi,
    /// The devices (looked for while watched).
    Bluetooth,
    /// The charge history and the spenders.
    Battery,
    /// The time zone and the ones to choose from.
    Time,
    /// The account (see [`crate::setup::account`]) and the time zone, which the Device view both shows.
    Account,
    /// The system's metrics, read more often while shown.
    Metrics,
    /// The bar's status: battery, Wi-Fi and volume. Watched while the screens are on. While they are off,
    /// only the battery is read now and then, the metrics and Bluetooth not at all, and the clock ticks
    /// every few seconds rather than every second.
    Status,
}

impl Watch {
    /// Every watch, in order (`Watch as usize` is its place).
    pub const ALL: [Watch; 9] =
        [Watch::Audio, Watch::Backlights, Watch::Wifi, Watch::Bluetooth, Watch::Battery, Watch::Time, Watch::Account, Watch::Metrics, Watch::Status];

    /// The system threads it is sent to (see clamshell-system's wiring), which lose it when started again.
    pub fn threads(self) -> &'static [crate::Thread] {
        use crate::Thread;
        match self {
            Watch::Audio | Watch::Backlights => &[Thread::Mixer],
            Watch::Wifi => &[Thread::Wifi],
            Watch::Bluetooth => &[Thread::Bluetooth],
            // The Power tab shows the metrics too.
            Watch::Battery => &[Thread::Battery, Thread::Metrics],
            Watch::Metrics => &[Thread::Metrics],
            Watch::Status => &[Thread::Status, Thread::Metrics, Thread::Bluetooth, Thread::Clock],
            Watch::Time | Watch::Account => &[Thread::System],
        }
    }

    /// Whether a thread it is sent to starts with it on: the bar's status is read from the start.
    pub(crate) fn on_at_start(self) -> bool {
        self == Watch::Status
    }
}

/// What ClamShell stores (clamshell-system's `store`). Each is saved whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Save {
    /// The entries' settings and environment.
    Settings(crate::settings::Settings),
    Keymaps(crate::keymap::Keymaps),
    Curves(crate::curve::Curves),
    /// The sets of stick lights.
    Lights(crate::lights::LightSets),
    /// The favourite entries' ids.
    Favourites(Vec<String>),
    /// Where the Library and the second screen are, to start there next time.
    Resume(crate::Resume),
    /// The screens' brightness, to apply at the next start.
    Brightness(crate::levels::Brightness),
    /// Which programs' windows go to the bottom screen.
    WindowRules(crate::session::below::WindowRules),
    /// The dock's pinned entries' ids, in order.
    Dock(Vec<std::sync::Arc<str>>),
    /// The entries started with ClamShell (see [`crate::session::autostart`]).
    Autostart(Vec<std::sync::Arc<str>>),
    /// Whether clocks use 12-hour format rather than 24-hour.
    TwelveHour(bool),
    /// The first start is over, because Setup was finished with Done. It doesn't show by itself again.
    FirstStartDone,
    /// The controllers' calibrations, by name.
    Calibrations(crate::device_view::calibration::Calibrations),
    /// How many players there are, and every controller seen with its player.
    Controllers(crate::device_view::controllers::Saved),
}
