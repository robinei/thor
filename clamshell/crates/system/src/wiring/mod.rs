//! Starting the system threads, and gathering the handles that the state's effects go to ([`Handles`]).
//! Both are about the same set of threads, so they are kept together.

mod handles;
mod settings;

use std::io;
use std::path::PathBuf;

use clamshell_state::settings::Values;

pub use handles::Handles;
pub(crate) use settings::Tuning;

use crate::Sink;
use crate::audio::{mixer, sound};
use crate::display::brightness::{self, Backlights};
use crate::input::{pad, touchpad};
use crate::launch::{freezer, launcher, units};
use crate::library::meta::cache::Cache;
use crate::library::{self, Sources, meta};
use crate::network::{bluetooth, wifi};
use crate::os::evdev::device::DeviceSpec;
use crate::os::worker::Worker;
use crate::paths::Paths;
use crate::power::tuning;
use crate::readings::{battery, metrics, status};
use crate::store::{Store, Writer};
use crate::time::clock;

/// What the threads are told about the environment, from the binary's `Env`.
pub struct Config {
    pub profile: clamshell_device::DeviceProfile,
    /// The controller.
    pub gamepad: DeviceSpec,
    /// Saved input configuration, read before entering the compositor.
    pub calibrations: clamshell_state::device_view::calibration::Calibrations,
    pub players: clamshell_state::device_view::controllers::Players,
    /// Whether ClamShell is the device's own session, in which case it takes the hardware keys.
    pub device_session: bool,
    /// The compositor's socket, for the clipboard.
    pub clipboard_display: PathBuf,
    /// The compositor's displays (`WAYLAND_DISPLAY`, `DISPLAY`), for launches.
    pub displays: Vec<(String, String)>,
    /// The backlights' folder: /sys/class/backlight, or a stand-in.
    pub backlights: PathBuf,
    /// How the charge limit is held, if not as detected (see `power::tuning::spawn`).
    pub charge_limit: Option<String>,
    /// The headroom mode's tuning (see [`HeadroomTuning`]).
    pub headroom: HeadroomTuning,
}

/// The headroom mode's tuning: how far the top screen's backlight goes above the brightness, and how its
/// steps meet the picture's.
pub use crate::display::brightness::Tuning as HeadroomTuning;

/// A thread with commands, or a stand-in that takes none if it couldn't be started.
fn started<C>(name: &'static str, result: io::Result<Worker<C>>) -> Worker<C> {
    result.unwrap_or_else(|e| {
        log::error!("{name} thread: {e}");
        Worker::gone(name)
    })
}

/// A thread without commands. Only its failure to start is worth logging.
fn log_failed_start(name: &str, result: io::Result<()>) {
    if let Err(e) = result {
        log::error!("{name} thread: {e}");
    }
}

/// What a read of the library does first (see [`rescanner`]).
#[derive(Debug)]
pub(crate) enum Rescan {
    Read,
    /// The metadata misses forgotten, so that they are fetched again.
    Refetch,
    /// library.json written as this, from the Library's edit mode.
    Write(std::sync::Arc<clamshell_library::config::Config>),
}

/// The Tools tab's rescan, the library's first read at start, and its read after an edit. On a thread of
/// its own, which takes them in the order asked, so that writes of library.json land in order: it does
/// what `Rescan` says first, reads the library and sends it (as written, after a write), and fetches what
/// the library wants. A plain read waiting behind others is covered by the read that ends each of them,
/// so it is left out ([`covered`]).
fn rescanner<S: Sink + Clone>(sources: Sources, paths: Paths, queue: meta::Queue, sink: S) -> Worker<Rescan> {
    let spawned = Worker::spawn(clamshell_state::Thread::Rescan.name(), move |commands: &std::sync::mpsc::Receiver<Rescan>| {
        while let Ok(first) = commands.recv() {
            for command in covered(std::iter::once(first).chain(commands.try_iter()).collect()) {
                if !rescan(command, &sources, &paths, &queue, &sink) {
                    return;
                }
            }
        }
    });
    spawned.unwrap_or_else(|e| {
        log::error!("rescan: couldn't start: {e}");
        Worker::gone(clamshell_state::Thread::Rescan.name())
    })
}

/// The commands waiting, but each plain read that another command follows: every command ends with a
/// read of the library, which serves it too. Writes and refetches are kept, in order: each write's read
/// is counted by the state (see `LibraryWritten`).
fn covered(waiting: Vec<Rescan>) -> Vec<Rescan> {
    let last = waiting.len().saturating_sub(1);
    waiting.into_iter().enumerate().filter(|(i, c)| !matches!(c, Rescan::Read) || *i == last).map(|(_, c)| c).collect()
}

/// Carries out one command: what it says, then the library read and sent, and its metadata fetched.
/// False once the UI is gone.
fn rescan(command: Rescan, sources: &Sources, paths: &Paths, queue: &meta::Queue, sink: &(impl Sink + Clone)) -> bool {
    let wrote = matches!(command, Rescan::Write(_));
    match command {
        Rescan::Read => {}
        Rescan::Refetch => {
            if let Some(art) = paths.art.as_deref() {
                log::info!("rescan: {} misses forgotten", Cache::open(art).forget_misses());
            }
        }
        // A failed write leaves the file as it was, and what is read shows that.
        Rescan::Write(config) => match library::write(sources, &config) {
            Ok(()) => log::info!("library.json written"),
            Err(e) => {
                log::error!("library.json not written: {e}");
                if sink.send(clamshell_state::Event::NotSaved("library.json")).is_err() {
                    return false;
                }
            }
        },
    }
    let loaded = library::load(sources);
    log::info!("rescan: {} entries", loaded.library.entries().len());
    let library = Box::new(loaded.library);
    let event = if wrote { clamshell_state::Event::LibraryWritten(library) } else { clamshell_state::Event::Library(library) };
    if sink.send(event).is_err() {
        return false;
    }
    if let Some(art) = paths.art.clone() {
        meta::spawn(meta::Fetch { wanted: loaded.wanted, keys: Some(loaded.keys), art }, queue, sink.clone());
    }
    true
}

/// Starts every system thread, sending to `sink`, and applies the global settings, which are in force
/// until a game brings its own. `layout` is the touch layout the UI keeps up to date. The library is read
/// on a thread, as the Tools tab's rescan reads it, and sent with what its metadata fetch finds.
pub fn start<S: Sink + Clone>(env: &Config, paths: &Paths, sources: &Sources, global: &Values, sink: S) -> Handles {
    let backlights = Backlights::new(env.backlights.clone(), env.profile);
    // The last sound command carried out, which the status and mixer threads read with the sound.
    let carried = crate::audio::sound::Carried::default();
    if !paths.has_user_systemd() {
        log::error!("no systemd user manager: ClamShell needs one to run apps and games (as services of their own)");
    }
    crate::os::worker::on_restart(restarts_told(sink.clone()));
    let clock = started("clock", clock::spawn(sink.clone()));
    let status = started("status", status::spawn(backlights.clone(), carried.clone(), sink.clone()));
    let metrics = started("metrics", metrics::spawn(sink.clone()));
    let fetching = meta::Queue::default();
    let rescan = rescanner(sources.clone(), paths.clone(), fetching.clone(), sink.clone());
    rescan.send(Rescan::Read);
    let touchpad = started("touchpad", touchpad::spawn());
    // Watch input on every device for idle, and the hardware keys in the device's own session.
    log_failed_start("input watch", crate::input::watch::spawn(env.device_session, env.profile.controls.power_key, sink.clone()));
    log_failed_start("units", units::spawn(sink.clone()));
    // Games start from the launcher, each on a thread of its own, so several start side by side. Plays
    // go to the database.
    let launcher = started(
        "launcher",
        launcher::spawn(
            launcher::Config {
                watch_later: paths.watch_later.clone(),
                fex: paths.fex.clone(),
                sockets: paths.sockets.clone(),
                displays: env.displays.clone(),
                home: paths.home.clone(),
            },
            sink.clone(),
        ),
    );
    // The controller is grabbed for good, with a virtual Xbox pad for games.
    let pad_taken = pad::Taken::new(paths.grabbed.clone());
    let pad = started("pad", pad::spawn(env.gamepad.clone(), env.profile.controls, env.profile.sensor_hub, pad_taken.clone(), sink.clone()));
    // Use the same startup snapshot as the state, without reading storage on this thread.
    pad.send(pad::Command::Calibrations(env.calibrations.clone()));
    pad.send(pad::Command::Players(env.players.clone()));
    // Sleep waits for the pad to close the gyro's stream.
    log_failed_start("sleep", crate::power::sleep::spawn_hold(pad.clone()));
    let battery = started("battery", battery::spawn(sink.clone()));
    let mixer = started("mixer", mixer::spawn(backlights.clone(), carried.clone(), sink.clone()));
    let bluetooth = started("bluetooth", bluetooth::spawn(sink.clone()));
    let tray = started("tray", crate::session::tray::spawn(paths.data_dirs.clone(), sink.clone()));
    let notifications = started("notifications", crate::session::notifications::spawn(sink.clone()));
    let portal = started("portal", crate::session::portal::spawn(sink.clone()));
    log_failed_start("clipboard", crate::session::clipboard::spawn(paths.own_runtime.as_deref(), Some(env.clipboard_display.clone()), sink.clone()));
    let icons = started("icons", crate::session::icons::spawn(paths.data_dirs.clone(), sink.clone()));
    let system = started(
        "system",
        crate::errands::spawn(paths.screenshots.clone(), env.profile.refresh_calibration.map(|calibration| calibration.program), sink.clone()),
    );
    // The lengths and frames of browsed videos are read by the metadata threads, as for scanned ones.
    let probe: Box<dyn Fn(Vec<meta::Wanted>) + Send> = {
        let (queue, sink, art) = (fetching.clone(), sink.clone(), paths.art.clone());
        Box::new(move |wanted| {
            if let Some(art) = art.clone() {
                meta::spawn(meta::Fetch { wanted, keys: None, art }, &queue, sink.clone());
            }
        })
    };
    let browsing = crate::files::browse::Browsing {
        config: sources.config.clone(),
        home: sources.home.clone(),
        art: paths.art.clone(),
        probe,
        cache: paths.art.as_deref().and_then(std::path::Path::parent).map(std::path::PathBuf::from),
        runtime: paths.own_runtime.clone(),
    };
    let browse = started("browse", crate::files::browse::spawn_browse(browsing, sink.clone()));
    let files = started("files", crate::files::ops::spawn_ops(paths.data_home.clone(), sink.clone()));
    let wifi = started("wifi", wifi::spawn(sink.clone()));
    let tuning = Tuning { hardware: started("tuning", tuning::spawn(env.profile.charge, env.charge_limit.clone())), pad: pad.clone() };
    tuning.apply(global);
    let brightness = started("brightness", brightness::spawn(backlights, env.headroom, sink.clone()));
    let store = paths.state_dir.as_deref().and_then(|dir| Writer::spawn(Store::open(dir), sink).map_err(|e| log::error!("store thread: {e}")).ok());
    Handles {
        paths: paths.clone(),
        store,
        fetching,
        rescan,
        touchpad,
        mixer,
        wifi,
        bluetooth,
        tray,
        notifications,
        portal,
        metrics,
        status,
        clock,
        icons,
        battery,
        pad,
        pad_taken,
        launcher,
        processes: started("processes", launcher::spawn_processes()),
        freezer: started("freezer", freezer::spawn()),
        sound: started("sound", sound::spawn(carried)),
        system,
        brightness,
        lights: crate::lights::Lights::start(PathBuf::from("/sys"), env.profile.lights),
        tuning,
        browse,
        files,
    }
}

/// What is told of a thread started again after a panic: the state, as [`clamshell_state::Event::Restarted`],
/// so that it sends the thread again what it lost.
fn restarts_told<S: Sink>(sink: S) -> impl Fn(&'static str) + Send + 'static {
    move |name| match clamshell_state::Thread::named(name) {
        Some(thread) => drop(sink.send(clamshell_state::Event::Restarted(thread))),
        None => log::warn!("{name}: started again, unknown to the state"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    /// A read waiting behind another command is left out, since that command's own read serves it;
    /// writes and refetches stay, in order, and the last read stays.
    #[test]
    fn reads_waiting_behind_others_are_one() {
        use super::{Rescan, covered};
        let write = || Rescan::Write(std::sync::Arc::default());
        let kinds = |c: Vec<Rescan>| covered(c).into_iter().map(|c| format!("{c:?}").chars().take(4).collect::<String>()).collect::<Vec<_>>();
        assert_eq!(kinds(vec![Rescan::Read, Rescan::Read, Rescan::Read]), ["Read"]);
        assert_eq!(kinds(vec![Rescan::Read, write(), Rescan::Read, Rescan::Refetch, write()]), ["Writ", "Refe", "Writ"]);
        assert_eq!(kinds(vec![write(), Rescan::Read]), ["Writ", "Read"]);
    }

    use clamshell_state::{Event, Thread};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// A thread that panics is started again and the state is told, by the thread's name. The hook is
    /// global and only this test sets it; other tests' threads that panic are named so that the state
    /// doesn't know them, and are only logged.
    #[test]
    fn a_thread_started_again_after_a_panic_tells_the_state() {
        let (tx, rx) = mpsc::channel();
        crate::os::worker::on_restart(super::restarts_told(tx));
        let (ran, runs) = mpsc::channel();
        let worker = crate::os::worker::Worker::spawn("wifi", move |commands: &mpsc::Receiver<u8>| {
            ran.send(()).unwrap();
            if commands.recv() == Ok(1) {
                panic!("the first command panics");
            }
        })
        .unwrap();
        runs.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.send(1);
        assert_eq!(runs.recv_timeout(Duration::from_secs(5)), Ok(()), "started again");
        let deadline = Instant::now() + Duration::from_secs(5);
        let told = std::iter::from_fn(|| rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok())
            .find(|e| matches!(e, Event::Restarted(Thread::Wifi)));
        assert!(told.is_some(), "the state is told");
    }
}
