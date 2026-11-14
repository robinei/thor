//! What the outside is kept up to date with. After an event and the steps that follow it,
//! [`crate::State::wanted`] says what the outside should have as things are now ([`Wanted`]), and [`Sent`]
//! compares that with what it was last sent and sends what differs, in a fixed order. An event that
//! leaves the outside in an unknown state, such as the UI starting, has some of it sent again
//! ([`Resend`]).

use crate::Compositor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::bottom::touch::TouchLayout;
use crate::device_view::controllers::Player;
use crate::effect::{Effect, Watch};
use crate::idle::Stage;
use crate::keymap::screens::Keymapping;
use crate::library_view::files::{Browse, BrowseCommand};
use crate::library_view::{LibraryView, ShownList};
use crate::lights::Lit;
use crate::out::Out;
use crate::settings::{Scrolling, Values};
use crate::{Levels, PadRoute, Running, Thread};

/// What the outside should have as things are now. It is built after every event, so it holds
/// references and small values only.
pub(crate) struct Wanted<'a> {
    pub(crate) library_view: &'a LibraryView,
    /// What the Library shows while metadata is being fetched (see [`LibraryView::fetch_first`]).
    pub(crate) fetch_view: Option<ShownList>,
    /// The open browsed folder and its directory (see [`LibraryView::browsed`]), and whether hidden files are
    /// listed.
    pub(crate) browsed: Option<(&'a Arc<str>, &'a Path)>,
    pub(crate) hidden: bool,
    /// The running entries, whose files are in use (see [`LibraryView::in_use`]).
    pub(crate) running: &'a [Running],
    /// How far idle has gone, and the levels, for the screens' brightness while dimmed.
    pub(crate) stage: Stage,
    pub(crate) levels: &'a Levels,
    /// Whether the second screen is dimmed by itself (see [`crate::State::bottom_dimmed`]), which dims
    /// its backlight alone.
    pub(crate) bottom_dimmed: bool,
    /// The top screen in the headroom mode (see [`crate::State::headroom_wanted`]).
    pub(crate) headroom: bool,
    /// The entry whose settings the hardware is to have, and those settings (see
    /// [`crate::State::hardware_settings`]): the entry waited for to come in front, else the program in force.
    pub(crate) program: Option<&'a Arc<str>>,
    pub(crate) settings: Values,
    /// The main screen's refresh rate in Hz: the running refresh rate calibration's, else that of the
    /// settings applied: their Refresh, or under a frame rate cap one it divides (see
    /// [`crate::presentation::modes::DisplayModes::refresh_for`]).
    pub(crate) refresh: u16,
    /// Which way two fingers scroll: the program in force's.
    pub(crate) scrolling: Scrolling,
    /// The bottom screen is on (see [`crate::State::bottom_off`]).
    pub(crate) bottom_on: bool,
    /// ClamShell's view is on the bottom screen, and that screen is on and not dark.
    pub(crate) bottom_seen: bool,
    /// What the open tab watches.
    pub(crate) tab: Option<Watch>,
    /// The UI is up (see [`crate::Event::Start`]).
    pub(crate) ui_up: bool,
    /// The account is to be read for itself (see [`crate::setup::Setup::reads_account`]).
    pub(crate) account: bool,
    /// The built-in app in front, by [`clamshell_library::BuiltinApp::index`]; what it watches is read
    /// while it is seen (see [`crate::builtin_apps`]), as a tab's is.
    pub(crate) apps: [bool; clamshell_library::BuiltinApp::ALL.len()],
    /// Each player's keymap in force (see [`Keymapping::version_of`]), up to how many players there are,
    /// and the keymaps they are taken from.
    pub(crate) keymaps: [Option<(u16, u64)>; Player::MOST],
    pub(crate) keymapping: &'a Keymapping,
    /// Where the pad goes.
    pub(crate) route: PadRoute,
    pub(crate) pad_activity: bool,
    /// The virtual touchpad's size and resolution (see [`crate::presentation::Presentation::touchpad`]).
    pub(crate) touchpad: Option<TouchLayout>,
    /// What the stick lights show (see [`crate::State::lights_shown`]).
    pub(crate) lights: [Lit; 2],
}

/// What the outside was last sent.
#[derive(Debug)]
pub(crate) struct Sent {
    /// What the Library showed when the entries it shows were last asked for first.
    fetch_view: Option<ShownList>,
    /// The folder listed and watched, or None to send it again.
    browsing: Option<Option<Browse>>,
    /// A hash of the files in use (see [`BrowseCommand::InUse`]), 0 for none, or None to send them again.
    in_use: Option<u64>,
    /// The idle stage the screens were last set for.
    stage: Stage,
    /// The brightness last sent, its level, the second screen's, the shares and the headroom mode, or None
    /// if none was (see [`Levels::wanted_brightnesses`]).
    brightness: Option<(u8, u8, Vec<crate::levels::Share>, bool)>,
    /// Whether a brightness was ever sent: ClamShell has set the backlights, so what they read is no
    /// longer the brightness (see [`Levels::read`]). A restart of the brightness thread keeps it.
    brightness_touched: bool,
    /// The program in force and its settings as they were applied last, or None to apply them again.
    applied: Option<(Option<Arc<str>>, Values)>,
    /// The screens' power as `Compositor::Outputs` has it (whether they are on, and the bottom one while
    /// they are), or None to set it again.
    outputs: Option<(bool, bool)>,
    /// The main screen's refresh rate.
    refresh: u16,
    /// Which way two fingers scroll, as the compositor has it: it starts natural.
    scrolling: Scrolling,
    /// Each watch as its threads have it (by [`Watch::ALL`]'s order): on or off as last sent, or as they
    /// start once started again.
    watches: [bool; Watch::ALL.len()],
    /// Each player's keymap in force as last sent to the pad, by its id and version, or None to send it
    /// again (a player past the count is sent nothing, and so is sent its keymap once it is back).
    keymaps: [Option<(u16, u64)>; Player::MOST],
    /// The keymaps sent, to check that the id and version stand for them.
    #[cfg(debug_assertions)]
    keymaps_sent: [Option<crate::keymap::Keymap>; Player::MOST],
    /// Where the pad was last sent, or None to send it again.
    route: Option<PadRoute>,
    /// Whether the pad tells of activity, or None to send it again.
    pad_activity: Option<bool>,
    /// Whether the gyro's stream was last wanted open, or None to send it again.
    gyro: Option<bool>,
    /// Whether the controllers were last let report slowly, or None to send it again.
    pad_idle: Option<bool>,
    /// The virtual touchpad's layout, or None to send it again.
    touchpad: Option<Option<TouchLayout>>,
    /// What the stick lights were last set to, or None to set them again.
    lights: Option<[Lit; 2]>,
}

impl Default for Sent {
    /// As at start: the bottom screen on and the bar's status watched. The settings in force are taken as
    /// applied by [`Sent::new`].
    fn default() -> Sent {
        Sent {
            fetch_view: None,
            browsing: Some(None),
            in_use: Some(0),
            stage: Stage::Awake,
            brightness: None,
            brightness_touched: false,
            applied: None,
            outputs: Some((true, true)),
            refresh: 0,
            scrolling: Scrolling::Natural,
            watches: Watch::ALL.map(Watch::on_at_start),
            keymaps: [None; Player::MOST],
            #[cfg(debug_assertions)]
            keymaps_sent: Default::default(),
            route: None,
            pad_activity: Some(false),
            // The pad thread starts with the gyro closed.
            gyro: Some(false),
            // The pad thread sets each controller it takes to its full rate until told otherwise.
            pad_idle: Some(false),
            touchpad: Some(None),
            lights: None,
        }
    }
}

/// Why the outside is to be sent something again, whatever it was last sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resend {
    /// The library was read again or fetching started or stopped: the Library's entries shown are asked for
    /// first again.
    FetchFirst,
    /// Back from sleep, which may have reset what the settings set, such as frequency caps and cores, and
    /// turned the stick lights off: they are set again.
    Resumed,
    /// A system thread was started again after a panic (see [`crate::Thread`]): what it had been sent is
    /// sent again.
    Restarted(Thread),
}

impl Sent {
    /// Forgets what was sent for `why`, so that it is sent again.
    pub(crate) fn resend(&mut self, why: Resend) {
        match why {
            Resend::FetchFirst => self.fetch_view = None,
            Resend::Resumed => (self.applied, self.lights) = (None, None),
            Resend::Restarted(thread) => match thread {
                // The rumble's strength comes with the settings applied.
                Thread::Pad => {
                    (self.keymaps, self.route, self.pad_activity, self.gyro, self.pad_idle, self.applied) =
                        ([None; Player::MOST], None, None, None, None, None);
                }
                Thread::Tuning => self.applied = None,
                // The readers start with their watches as at start, which are then sent as they are wanted.
                // (The system thread reads the time and the account as their views open.)
                Thread::Mixer | Thread::Battery | Thread::Metrics | Thread::Status | Thread::Clock | Thread::Wifi | Thread::Bluetooth | Thread::System => {
                    for (watch, sent) in Watch::ALL.into_iter().zip(&mut self.watches) {
                        if watch.threads().contains(&thread) {
                            *sent = watch.on_at_start();
                        }
                    }
                }
                Thread::Browse => (self.browsing, self.in_use) = (None, None),
                // The thread holds nothing; the backlights keep their level. Sent again if ClamShell set one.
                Thread::Brightness => self.brightness = None,
                Thread::Touchpad => self.touchpad = None,
                Thread::Lights => self.lights = None,
                // Nothing of theirs is kept here to send again (each is named, so that a new thread is
                // thought about).
                Thread::PadDevices
                | Thread::BluetoothConnect
                | Thread::Tray
                | Thread::Sound
                | Thread::Store
                | Thread::Launcher
                | Thread::Icons
                | Thread::Files
                | Thread::Freezer
                | Thread::Units
                | Thread::InputWatch
                | Thread::Clipboard
                | Thread::Sleep
                | Thread::Rescan
                | Thread::Notifications
                | Thread::Portal
                | Thread::Control
                | Thread::Processes
                | Thread::Account => {}
            },
        }
    }

    /// As at start: only what the outside starts with counts as sent. The settings in force were applied
    /// as the system started (its wiring applies the global ones); the pad has no keymap or route, the
    /// compositor runs at the screen's own rate (0), and the stick lights are as something else left them.
    pub(crate) fn new(w: &Wanted) -> Sent {
        Sent { applied: Some((w.program.cloned(), w.settings)), ..Sent::default() }
    }

    /// Sends what differs from `w`, in this order. The screens go off before the device sleeps. Nothing
    /// outside depends on the settings coming before the keymap. The keymap comes before the route: when a game comes in front, the pad thread then
    /// takes the game's keymap while it doesn't have the pad yet, and on getting it presses what that
    /// keymap makes of the buttons held, rather than entering the game with the old keymap and swapping
    /// it there (see the system crate's `PadRouter::set_route` and `set_keymap`).
    pub(crate) fn sync(&mut self, w: &Wanted, out: &mut Out) {
        self.fetch_first(w, out);
        self.browse(w, out);
        self.idle(w, out);
        self.settings(w, out);
        self.refresh(w, out);
        self.scrolling(w, out);
        self.watches(w, out);
        self.keymaps(w, out);
        self.pad_route(w, out);
        self.gyro(w, out);
        self.touchpad(w, out);
        self.lights(w, out);
    }

    /// While metadata is being fetched and what the Library shows has changed, asks for the shown entries'
    /// metadata first.
    fn fetch_first(&mut self, w: &Wanted, out: &mut Out) {
        let Some(view) = w.fetch_view else {
            return;
        };
        if self.fetch_view == Some(view) {
            return;
        }
        self.fetch_view = Some(view);
        let mut ids = Vec::new();
        w.library_view.in_view(&mut ids);
        out.effects.push(Effect::FetchFirst(ids));
    }

    /// The open browsed folder is listed and watched when it becomes the open one, and the watch is
    /// dropped when there is none. The files in use are told when they change.
    fn browse(&mut self, w: &Wanted, out: &mut Out) {
        let open = w.browsed.map(|(folder, dir)| (folder, dir, w.hidden));
        if self.browsing.as_ref().map(|b| b.as_ref().map(|b| (&b.folder, b.dir.as_path(), b.hidden))) != Some(open) {
            let browsing = open.map(|(folder, dir, hidden)| Browse { folder: folder.clone(), dir: dir.to_path_buf(), hidden });
            out.effects.push(Effect::Browse(BrowseCommand::Open(browsing.clone())));
            self.browsing = Some(browsing);
        }
        // Compared by a hash, so that nothing is collected while they stay the same.
        let in_use = w.library_view.in_use(w.running);
        let mut hasher = std::hash::DefaultHasher::new();
        let mut any = false;
        for path in in_use.clone() {
            std::hash::Hash::hash(path, &mut hasher);
            any = true;
        }
        let hash = if any { std::hash::Hasher::finish(&hasher) } else { 0 };
        if self.in_use.replace(hash) != Some(hash) {
            out.effects.push(Effect::Browse(BrowseCommand::InUse(in_use.map(PathBuf::from).collect())));
        }
    }

    /// The screens for the idle stage: the brightness (dimmed while dimmed or darker), the screens' power
    /// (see [`Sent::outputs`]), the controllers' rate (see [`Sent::pad_idle`]), and the device sleeps.
    fn idle(&mut self, w: &Wanted, out: &mut Out) {
        let was = std::mem::replace(&mut self.stage, w.stage);
        self.brightness(w, out);
        self.outputs(w, out);
        self.pad_idle(w, out);
        if was != w.stage && w.stage == Stage::Asleep {
            out.effects.push(Effect::Sleep);
        }
    }

    /// The screens' brightness when it differs from what was sent: the levels, the shares, or the headroom
    /// mode. The second screen is dimmed with the main one, or by itself. The headroom mode sets the
    /// backlights even before ClamShell has, at the level read (it needs the brightness to drive the top's
    /// above).
    fn brightness(&mut self, w: &Wanted, out: &mut Out) {
        let touched = self.brightness_touched || w.headroom;
        let Some((level, bottom)) = w.levels.wanted_brightnesses(w.stage >= Stage::Dimmed, w.bottom_dimmed, touched) else {
            return;
        };
        let shares = &w.levels.brightness().shares;
        if self
            .brightness
            .as_ref()
            .is_some_and(|(sent, sent_bottom, sent_shares, headroom)| (*sent, *sent_bottom, *headroom) == (level, bottom, w.headroom) && sent_shares == shares)
        {
            return;
        }
        self.brightness = Some((level, bottom, shares.clone(), w.headroom));
        self.brightness_touched = true;
        out.effects.push(w.levels.brightness_at(level, bottom, w.headroom));
    }

    /// Whether ClamShell has set the backlights (see [`Sent::brightness_touched`]).
    pub(crate) fn brightness_touched(&self) -> bool {
        self.brightness_touched
    }

    /// The screens are on while idle hasn't turned them off, and the bottom one as it is set (see
    /// [`crate::State::bottom_off`]), when either changes. The UI tells a change of the bottom one alone from
    /// idle by what it was sent last.
    fn outputs(&mut self, w: &Wanted, out: &mut Out) {
        let outputs = (w.stage < Stage::Off, w.bottom_on);
        if self.outputs.replace(outputs) != Some(outputs) {
            out.effects.push(Effect::Compositor(Compositor::Outputs { top: outputs.0, bottom: outputs.1 }));
        }
    }

    /// The settings are applied when the entry they are for changes, and when they change. This is the
    /// only way the hardware gets them: a launch's own carry only what its environment takes.
    fn settings(&mut self, w: &Wanted, out: &mut Out) {
        if self.applied.as_ref().is_some_and(|(program, settings)| program.as_ref() == w.program && *settings == w.settings) {
            return;
        }
        self.applied = Some((w.program.cloned(), w.settings));
        out.effects.push(Effect::Apply { entry: w.program.cloned(), settings: w.settings });
    }

    /// Which way two fingers scroll (see [`Wanted::scrolling`]).
    fn scrolling(&mut self, w: &Wanted, out: &mut Out) {
        if w.scrolling != self.scrolling {
            self.scrolling = w.scrolling;
            out.effects.push(Effect::Compositor(Compositor::Scrolling(w.scrolling)));
        }
    }

    /// The main screen's refresh rate (see [`Wanted::refresh`]).
    fn refresh(&mut self, w: &Wanted, out: &mut Out) {
        if w.refresh != self.refresh {
            self.refresh = w.refresh;
            out.effects.push(Effect::Compositor(Compositor::Refresh(w.refresh)));
        }
    }

    /// The bar's status is watched while the screens are on; the account while it is to be read for itself,
    /// with the UI up; and what the open tab or the app in front watches while it can be seen and the UI is
    /// up (see [`crate::builtin_apps`]).
    fn watches(&mut self, w: &Wanted, out: &mut Out) {
        let screens_off = w.stage >= Stage::Off;
        let seen = w.ui_up && w.bottom_seen && !screens_off;
        let by_app = |watch: Watch| {
            clamshell_library::BuiltinApp::ALL
                .into_iter()
                .any(|app| w.apps.get(app.index()).copied().unwrap_or(false) && crate::builtin_apps::definition(app).watches.contains(&watch))
        };
        let wanted = |watch: Watch| match watch {
            Watch::Status => !screens_off,
            Watch::Account => w.ui_up && (w.account || (!screens_off && by_app(watch))),
            tab => (seen && w.tab == Some(tab)) || (w.ui_up && !screens_off && by_app(tab)),
        };
        // The bar's status and the account first, then the tab's: the one left off before the one opened on.
        let order = [Watch::Status, Watch::Account].into_iter().map(|watch| (watch, None));
        let tabs = |on: bool| Watch::ALL.into_iter().filter(|watch| !matches!(watch, Watch::Status | Watch::Account)).map(move |watch| (watch, Some(on)));
        for (watch, only) in order.chain(tabs(false)).chain(tabs(true)) {
            let on = wanted(watch);
            let Some(sent) = self.watches.get_mut(watch as usize) else { continue };
            if *sent != on && only.is_none_or(|only| only == on) {
                *sent = on;
                out.effects.push(Effect::Watch(watch, on));
            }
        }
    }

    /// The pad gets each player's keymap in force when it changed, player 1's first.
    fn keymaps(&mut self, w: &Wanted, out: &mut Out) {
        for player in Player::ALL {
            let (i, wanted) = (player.index(), w.keymaps.get(player.index()).copied().flatten());
            let Some(sent) = self.keymaps.get_mut(i) else { continue };
            let Some((id, version)) = wanted else {
                *sent = None;
                continue;
            };
            if *sent == Some((id, version)) {
                // Compared in place, since this runs after every event.
                #[cfg(debug_assertions)]
                debug_assert!(
                    self.keymaps_sent.get(i).and_then(Option::as_ref).is_some_and(|k| match w.keymapping.keymaps().get(id) {
                        Some(stored) => k == stored,
                        None => k.id == 0,
                    }),
                    "keymap {id} unchanged by its version"
                );
                continue;
            }
            *sent = Some((id, version));
            let keymap = w.keymapping.in_force(id);
            #[cfg(debug_assertions)]
            if let Some(slot) = self.keymaps_sent.get_mut(i) {
                *slot = Some(keymap.clone());
            }
            out.effects.push(Effect::Keymap(player, keymap));
        }
    }

    /// The pad goes where it is wanted (see [`crate::Pad::reconcile`]).
    fn pad_route(&mut self, w: &Wanted, out: &mut Out) {
        if self.pad_activity.replace(w.pad_activity) != Some(w.pad_activity) {
            out.effects.push(Effect::PadActivity(w.pad_activity));
        }
        if self.route.replace(w.route) != Some(w.route) {
            out.effects.push(Effect::PadRoute(w.route));
        }
    }

    /// The gyro's stream is opened while it is wanted ([`gyro_wanted`]) and closed when it no longer is.
    /// It comes after the keymaps and the route, which are what it follows.
    fn gyro(&mut self, w: &Wanted, out: &mut Out) {
        let on = gyro_wanted(w);
        if self.gyro.replace(on) != Some(on) {
            out.effects.push(Effect::Gyro(on));
        }
    }

    /// The controllers report slowly while the screens are off, and at their full rate while they are on
    /// (see [`Effect::PadIdle`]). It comes after the screens' power and before the device sleeps, so going
    /// off and to sleep in one event, the pad doesn't write to a controller while the system suspends.
    fn pad_idle(&mut self, w: &Wanted, out: &mut Out) {
        let idle = w.stage >= Stage::Off;
        if self.pad_idle.replace(idle) != Some(idle) {
            out.effects.push(Effect::PadIdle(idle));
        }
    }

    /// The stick lights, when what they show changes.
    fn lights(&mut self, w: &Wanted, out: &mut Out) {
        if self.lights.replace(w.lights) != Some(w.lights) {
            out.effects.push(Effect::Lights(w.lights));
        }
    }

    /// The virtual touchpad is made again when the second screen's size or resolution changes.
    fn touchpad(&mut self, w: &Wanted, out: &mut Out) {
        if self.touchpad.replace(w.touchpad) != Some(w.touchpad) {
            out.effects.push(Effect::SizeTouchpad(w.touchpad));
        }
    }
}

/// Whether the gyro's stream is wanted open: the screens are on, and a player's keymap in force uses the
/// gyro (see [`crate::keymap::Keymap::uses_gyro`]) where it reaches the game, which for player 1 is while
/// the game has the pad. The pad thread decides which player the gyro goes with (its controller's), so
/// any player's keymap counts. A calibration isn't counted here: the pad thread opens the gyro for one by
/// itself, as only it knows when the calibration ends.
pub(crate) fn gyro_wanted(w: &Wanted) -> bool {
    w.stage < Stage::Off
        && Player::ALL.into_iter().any(|p| {
            let Some(Some((id, _))) = w.keymaps.get(p.index()) else { return false };
            (p != Player::ONE || w.route == PadRoute::Game) && w.keymapping.keymaps().get(*id).is_some_and(crate::keymap::Keymap::uses_gyro)
        })
}
