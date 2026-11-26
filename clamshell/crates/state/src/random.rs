//! The randomized event-sequence test. Seeded runs of a few thousand events each, drawn to be valid for
//! the state as it is (ids that exist, taps on what is shown, results only after their requests), with a
//! small model of the outside world (the compositor's windows, systemd's units, the system threads'
//! answers) that follows the effects. After every event the invariants of `docs/state-machines.md`
//! ("Invariants") are checked; a failure prints the seed, the event's number and the events before it.
//!
//! The fixed seeds run with the other tests. More seeds, locally:
//!
//! ```text
//! RANDOM_SEEDS=2000 cargo test -p clamshell-state --release random
//! RANDOM_SEED=1234 RANDOM_EVENTS=20000 cargo test -p clamshell-state random
//! ```
//!
//! `RANDOM_SEEDS=n` runs seeds 1 to n, `RANDOM_SEED=x` that seed alone, and `RANDOM_EVENTS` sets the events
//! per seed. `RANDOM_SETTLED_EVERY=n` checks that settle converged every nth event (see `settled_every`).

use crate::Compositor;
use std::collections::HashMap;
use std::sync::Arc;

use crate::HardwareKey;
use crate::bottom::keyboard::{KeyPos, slot};
use crate::device_view::CalibrationEvent;
use crate::idle::{IdleEvent, Stage};
use crate::keymap::Dir;
use crate::keymap::{Button, Input};
use crate::levels::{Audio, AudioOutput, Stream};
use crate::out::Out;
use crate::profiles::picker::ProfileId;
use crate::radios::bluetooth::{Bluetooth, Device as BtDevice, Kind};
use crate::radios::wifi::{Network, Wifi};
use crate::session::overview::OverviewEvent;
use crate::session::windows::WindowFacts;
use crate::settings::Setting;
use crate::settings::panel::SettingsLevel;
use crate::*;
use crate::{BuiltinApp, Top};

/// The seeds that run with the other tests, and the events in each.
/// (828: a Steam game's window freed by a found program ending, checked after every event.)
const SEEDS: [u64; 10] = [1, 2, 3, 4, 5, 39, 828, 0x5eed, 0xc1a5, 0xdead_beef];
const EVENTS: usize = 4000;

/// SplitMix64: small, seeded, good enough to draw events.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number below `n` (0 for 0).
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }

    /// True one time in `n`.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        items.get(self.below(items.len()))
    }
}

/// The library: the demo's, with a Steam game (ff6) and Steam itself, a Heroic game launched through
/// Heroic, a Lutris game, an app handed over to another program (desktop:firefox), an enqueue runner's
/// album, a browsed file, the series (a group) and the Device tool. Any running program may open more than
/// one window.
fn library() -> Library {
    let mut library = clamshell_library::demo::library();
    for g in library.entries_mut() {
        match &*g.id {
            "ff6" => g.launch = Launch::Steam { appid: 620 },
            "desktop:firefox" => g.runner = Some(RunnerOf { handover: true, ..RunnerOf::new("android", "Android", true) }),
            _ => {}
        }
    }
    let music = RunnerOf {
        command: vec!["mpv".into(), "--input-ipc-server={socket}".into(), "{paths}".into()].into(),
        enqueue: Some(r#"{"command": ["loadfile", "{path}", "append-play"]}"#.into()),
        ..RunnerOf::new("music", "Music", true)
    };
    let n = library.entries().len();
    let song = |id: &str, file: &str, parent| Entry { file: Some(file.into()), runner: Some(music.clone()), parent, ..Entry::new(id, id) };
    library.entries_mut().push(Entry { items: vec![n + 1, n + 2], runner: Some(music.clone()), ..Entry::new("album", "Album") });
    library.entries_mut().push(song("song-a", "/m/Album/a.mp3", Some(n)));
    library.entries_mut().push(song("song-b", "/m/Album/b.mp3", Some(n)));
    library.entries_mut().push(song("single", "/m/single.mp3", None));
    library.entries_mut().push(Entry {
        file: Some("/h/notes.md".into()),
        launch: Launch::program(vec!["xdg-open".into(), "/h/notes.md".into()]),
        browsed: Some(Browsed::default()),
        ..Entry::new("browse:Home/notes.md", "/h/notes.md")
    });
    let program = |argv: &[&str]| Launch::program(argv.iter().map(|a| (*a).into()).collect());
    library.entries_mut().push(Entry { launch: program(&["heroic"]), app: true, ..Entry::new("desktop:com.heroicgameslauncher.hgl", "Heroic") });
    library
        .entries_mut()
        .push(Entry { launch: program(&["xdg-open", "heroic://launch?appName=hk&runner=legendary"]), ..Entry::new("desktop:hk", "Hollow Knight") });
    library.entries_mut().push(Entry { launch: program(&["lutris", "lutris:rungameid/3"]), ..Entry::new("desktop:lutris-quake", "Quake") });
    library.entries_mut().push(Entry { launch: program(&["lutris"]), app: true, ..Entry::new("desktop:net.lutris.Lutris", "Lutris") });
    library.collections.push(Collection::new("Music", vec![n, n + 3]));
    library.collections.push(Collection::new("Files", vec![n + 4]));
    library.collections.push(Collection::new("Stores", vec![n + 5, n + 6, n + 7, n + 8]));
    library
}

/// The outside world as far as the state can tell: what the compositor, systemd and the system threads
/// would report, following the effects.
#[derive(Default)]
struct World {
    /// The open windows, as the compositor knows them: what they are, not where they are placed.
    windows: Vec<WindowFacts>,
    next_window: i64,
    units: Vec<LaunchUnit>,
    /// Launches asked for and not answered.
    launches: Vec<(Arc<str>, LaunchUnit)>,
    /// Keys asked to end.
    ending: Vec<String>,
    /// Windows asked to close.
    closing: Vec<i64>,
    /// File operations sent and not yet done.
    files: usize,
    sticks: bool,
    gyro: bool,
    refresh: bool,
    account: bool,
    screenshot: bool,
    asleep: bool,
    /// logind was asked for this (see [`crate::power`]); it answers with a refusal, or a sleep's wake.
    power: Option<crate::power::PowerAct>,
    /// The main screen's rates in Hz as last told (DisplayModes), and the one it had at start (0 if not
    /// told), for invariant 2's refresh, worked out apart from `DisplayModes`.
    rates: Vec<u16>,
    start_rate: u16,
    /// An event drawn to follow the one drawn now, such as a touch's press after HideFocus.
    next: Option<Event>,
    /// The power key is down, and whether the screens were dark as it came down (invariant 15).
    key_dark: Option<bool>,
    /// When the system last woke, on the generator's clock (invariant 15).
    woke_at: Option<u64>,
}

impl World {
    fn new() -> World {
        World { next_window: 1, ..World::default() }
    }

    /// What the effects ask of the outside.
    fn follow(&mut self, effects: &[Effect]) {
        for e in effects {
            match e {
                Effect::Launch { entry, unit, .. } => self.launches.push((entry.clone(), unit.clone())),
                Effect::EndRun { key, .. } => self.ending.push(key.clone()),
                Effect::Compositor(Compositor::Close(ids)) => self.closing.extend(ids),
                Effect::CalibrateController => self.sticks = true,
                Effect::CalibrateGyro => self.gyro = true,
                Effect::CalibrateRefresh => self.refresh = true,
                Effect::Account(_) => self.account = true,
                Effect::Compositor(Compositor::Screenshot) => self.screenshot = true,
                Effect::Sleep => self.asleep = true,
                Effect::Power(act) => self.power = Some(*act),
                Effect::Files(_) => self.files += 1,
                // A program adopted is moved into a scope of ours, which systemd lists.
                Effect::Adopt { unit, .. } if !self.units.contains(unit) => self.units.push(unit.clone()),
                _ => {}
            }
        }
    }

    /// A window opens, as the compositor reports it: its facts, which say nothing of where it goes.
    fn open(&mut self, app_id: &str, unit: Option<String>, parent: Option<i64>) -> WindowFacts {
        self.open_as(WindowFacts { app_id: app_id.into(), unit, parent, ..WindowFacts::default() })
    }

    /// A window with `facts` opens, given its id and process.
    fn open_as(&mut self, facts: WindowFacts) -> WindowFacts {
        let id = self.next_window;
        self.next_window += 1;
        let window = WindowFacts { id, pids: vec![1000 + id as u32], ..facts };
        self.windows.push(window.clone());
        window
    }
}

/// What the effects so far say the outside has, for invariants 2 and 11.
#[derive(Default)]
struct Sent {
    route: Option<PadRoute>,
    pad_activity: bool,
    /// The last Gyro (closed, as the pad thread starts, until one is sent).
    gyro: bool,
    /// The last PadIdle (full rate, as the pad thread starts, until one is sent).
    pad_idle: bool,
    /// Each player's last Keymap.
    keymaps: [Option<crate::keymap::Keymap>; crate::device_view::controllers::Player::MOST],
    apply: Option<(Option<Arc<str>>, crate::settings::Values)>,
    status: bool,
    account: bool,
    /// The last Outputs.
    outputs: (bool, bool),
    /// The last Refresh.
    refresh: u16,
    /// The last Scrolling (natural, as the compositor starts, until one is sent).
    scrolling: crate::settings::Scrolling,
    /// The tabs' watches on, as sent (all but Status and Account).
    watched: Vec<Watch>,
    /// The last Brightness's level.
    brightness: Option<(u8, u8)>,
    /// Whether the last Brightness asked for the headroom mode.
    headroom: bool,
    /// The last SizeTouchpad.
    touchpad: Option<crate::bottom::touch::TouchLayout>,
    /// Each slice's last Freeze.
    frozen: HashMap<String, bool>,
    /// The freezer was started again in this event: every slice is sent as it should be, whatever it was
    /// sent last.
    freezer_restarted: bool,
    /// Keys ended (not forced) since their last quit or launch.
    ended: Vec<String>,
    /// The focus ring was shown by a hold on the Library's entry, with the pad elsewhere.
    ring_by_hold: bool,
    /// Launches of a launcher's entry that hand it a game (`launchers::headless`), while they wait.
    handovers: Vec<LaunchUnit>,
    /// The last Players.
    players: crate::device_view::controllers::Players,
    /// The last Lights.
    lights: Option<[crate::lights::Lit; 2]>,
    /// The last save of the settings, keymaps, curves, light sets and window rules, once one was sent.
    saved_settings: Option<crate::settings::Settings>,
    saved_keymaps: Option<crate::keymap::Keymaps>,
    saved_curves: Option<crate::curve::Curves>,
    saved_lights: Option<crate::lights::LightSets>,
    saved_rules: Option<crate::session::below::WindowRules>,
}

/// Whether `launch` hands a game to its launcher (see `launchers::headless`): Heroic's command with the
/// game's URL.
fn hands_over(launch: &Launch) -> bool {
    matches!(launch, Launch::Program { argv, .. } if argv.iter().any(|a| a.starts_with("heroic://")))
}

/// The event drawn next, valid for `s` as it is, and the world changed to match.
fn draw(rng: &mut Rng, s: &State, w: &mut World, clock: &mut u64) -> Event {
    if let Some(e) = w.next.take() {
        return e;
    }
    loop {
        if let Some(e) = draw_once(rng, s, w, clock) {
            return e;
        }
    }
}

const TABS: [Tab; 12] = Tab::ALL;

/// The bar's targets, always shown.
fn bar() -> Vec<Id> {
    let mut ids = vec![Id::PadMouse, Id::Blank, Id::Control(Control::Volume), Id::Control(Control::Brightness)];
    ids.extend(TABS.map(Id::Tab));
    ids
}

/// The targets shown now on the main screen and in the tab, roughly as the UI would draw them.
fn targets(rng: &mut Rng, s: &State) -> Vec<Id> {
    let mut ids = Vec::new();
    if s.bottom_dark() {
        ids.push(Id::Wake);
    }
    match s.top() {
        Top::App { app: BuiltinApp::Device, .. } => ids.extend(
            [
                DeviceId::Wifi,
                DeviceId::Zone,
                DeviceId::Password,
                DeviceId::Ssh,
                DeviceId::Calibration,
                DeviceId::Gyro,
                DeviceId::Refresh,
                DeviceId::EditLibrary,
                DeviceId::Close,
            ]
            .map(Id::Device)
            .into_iter()
            .chain(std::iter::once(Id::Device(DeviceId::Players)))
            .chain((0..s.device_view().controllers().list().len() as u16).map(|i| Id::Device(DeviceId::Controller(i)))),
        ),
        Top::App { app: BuiltinApp::Help, .. } => ids.extend([Id::CloseHelp, Id::List(ListId::Help)]),
        // The step's own; the tab's below are the step's tab's.
        Top::App { app: BuiltinApp::Setup, .. } => ids.extend([SetupId::Password, SetupId::Next, SetupId::Back].map(Id::Setup)),
        // The edit mode's: its tabs, its rows, and its actions.
        Top::App { app: BuiltinApp::Library, .. } if s.library_view().edit().is_some() && s.library_view().pick().is_none() => {
            use crate::library_view::edit::EditId;
            ids.extend((0..4).map(EditId::Tab).chain((0..6).map(EditId::Row)).map(Id::from));
            ids.extend([EditId::NewTab, EditId::Up, EditId::Done, EditId::Rename, EditId::Cut, EditId::Paste, EditId::Remove].map(Id::from));
            ids.extend([EditId::Sources, EditId::Runners, EditId::Open, EditId::MoveUp, EditId::MoveDown, EditId::Save, EditId::Cancel].map(Id::from));
            ids.extend((0..9).map(EditId::Field).chain((0..4).map(EditId::Choice)).chain((0..3).map(EditId::IconChoice)).map(Id::from));
            ids.extend([EditId::Pick(2), EditId::Pick(4), EditId::Icon, EditId::Picture].map(Id::from));
        }
        Top::App { app: BuiltinApp::Library, .. } => {
            let sh = s.library_view();
            ids.extend(sh.list().iter().filter_map(|&i| sh.library().entries().get(i)).map(|g| Id::LibraryView(LibraryViewId::Entry(g.id.clone()))));
            ids.extend((0..sh.library().collections.len() as u16).map(|i| Id::LibraryView(LibraryViewId::Collection(i))));
            ids.extend(
                [LibraryViewId::Launch, LibraryViewId::Up, LibraryViewId::Favourite, LibraryViewId::Pin, LibraryViewId::Continue, LibraryViewId::Enqueue]
                    .map(Id::LibraryView),
            );
            // A pick's own (see `crate::library_view::pick`).
            ids.extend([LibraryViewId::Choose, LibraryViewId::CancelPick, LibraryViewId::SaveHere, LibraryViewId::SaveAs].map(Id::LibraryView));
        }
        Top::Window { .. } => {}
    }
    if s.bottom().editor().is_some() {
        ids.extend([EditorId::Save, EditorId::Cancel, EditorId::Insert(0), EditorId::Insert(2)].map(Id::Editor));
    }
    let row = |list: ListId, n: usize| (0..n.min(8) as u16).map(move |i| Id::Row { list, i, part: RowPart::Main });
    match s.bottom().tab() {
        Tab::Dock => {
            ids.extend((0..s.dock().items().len() as u16).flat_map(|i| [Id::Dock(DockId::Entry(i)), Id::Dock(DockId::Tray(i))]));
            if s.dock().menu().is_some() {
                ids.extend(
                    [
                        DockId::OpenAnother,
                        DockId::CloseWindow,
                        DockId::Pin,
                        DockId::Move,
                        DockId::Quit,
                        DockId::ForceKill,
                        DockId::Back,
                        DockId::Autostart,
                        DockId::Suspend,
                        DockId::TrayMenu,
                        DockId::TrayEntry(1),
                        DockId::TrayEntry(2),
                    ]
                    .map(Id::Dock),
                );
            }
            if s.dock().moving().is_some() {
                ids.extend([DockId::Step(crate::keymap::Dir::Left), DockId::Step(crate::keymap::Dir::Right), DockId::Done].map(Id::Dock));
            }
        }
        Tab::Keyboard => {
            for _ in 0..6 {
                let pos = KeyPos { row: rng.below(6) as u8, col: rng.below(14) as u8 };
                if slot(pos).is_some() {
                    ids.push(Id::Key(pos));
                }
            }
        }
        Tab::Settings if s.curving().screen().is_some() => {
            ids.extend(
                [ProfileId::Back, ProfileId::New, ProfileId::Edit, ProfileId::Rename, ProfileId::Duplicate, ProfileId::Delete, ProfileId::ConfirmDelete]
                    .map(|p| Id::Profile(crate::profiles::picker::Kind::Curve, p)),
            );
            ids.extend(row(ListId::Curves, s.lists().len(ListId::Curves)));
            ids.extend(crate::curve::CurveParam::ALL.map(|p| Id::Control(Control::Curve(p))));
            ids.push(Id::Control(Control::Setting(Setting::HdrPeak)));
        }
        Tab::Settings if s.lighting().screen().is_some() => {
            ids.extend(
                [ProfileId::Back, ProfileId::New, ProfileId::Edit, ProfileId::Rename, ProfileId::Duplicate, ProfileId::Delete, ProfileId::ConfirmDelete]
                    .map(|p| Id::Profile(crate::profiles::picker::Kind::Lights, p)),
            );
            ids.extend(row(ListId::Lights, s.lists().len(ListId::Lights)));
            ids.extend(crate::lights::LightParam::ALL.map(|p| Id::Control(Control::Light(p))));
            use crate::lights::screens::LightsId;
            ids.extend(
                [LightsId::Linked, LightsId::Battery, LightsId::Stick(crate::lights::Stick::Left), LightsId::Stick(crate::lights::Stick::Right)]
                    .map(Id::Lights),
            );
        }
        Tab::Settings => match s.keymapping().screen() {
            None => {
                let count = s.device_view().controllers().count();
                ids.extend(Setting::ALL.into_iter().filter(|t| t.keymap_player().is_none_or(|p| p <= count)).map(|t| Id::Settings(SettingsId::Tile(t))));
                ids.extend([SettingsLevel::Global, SettingsLevel::Runner, SettingsLevel::Content].map(|c| Id::Settings(SettingsId::Scope(c))));
                ids.extend([SettingsId::Reset, SettingsId::Env].map(Id::Settings));
            }
            Some(_) => {
                ids.extend(
                    [
                        KeymapId::MakeOwn,
                        KeymapId::Undo,
                        KeymapId::LayerPicker,
                        KeymapId::NewLayer,
                        KeymapId::Done,
                        KeymapId::Input(Input::Button(Button::A)),
                        KeymapId::Input(Input::Gyro),
                        KeymapId::Target(Target::Pick),
                        KeymapId::Target(Target::Key),
                        KeymapId::Target(Target::Default),
                        KeymapId::Calibrate,
                    ]
                    .map(Id::Keymap),
                );
                ids.extend(
                    [
                        ProfileId::Back,
                        ProfileId::New,
                        ProfileId::Edit,
                        ProfileId::Rename,
                        ProfileId::Duplicate,
                        ProfileId::Delete,
                        ProfileId::ConfirmDelete,
                        ProfileId::SaveAs,
                        ProfileId::ConfirmSave,
                        ProfileId::LoadFrom,
                        ProfileId::Reset,
                    ]
                    .map(|p| Id::Profile(crate::profiles::picker::Kind::Keymap, p)),
                );
                ids.extend(row(ListId::Keymaps, s.lists().len(ListId::Keymaps)));
                ids.extend(row(ListId::Layers, s.lists().len(ListId::Layers)));
            }
        },
        Tab::Wifi => {
            ids.push(Id::Wifi(WifiId::Power));
            ids.extend(row(ListId::Wifi, s.lists().len(ListId::Wifi)));
        }
        Tab::Bluetooth => {
            ids.push(Id::Bluetooth(BtId::Power));
            ids.extend(row(ListId::Bluetooth, s.lists().len(ListId::Bluetooth)));
        }
        Tab::Volume => {
            ids.push(Id::Audio(AudioId::MuteOutput));
            ids.extend((0..s.levels().audio().outputs.len() as u16).map(|i| Id::Audio(AudioId::Output(i))));
            ids.extend((0..s.lists().len(ListId::Streams).min(4) as u16).map(|i| Id::Row { list: ListId::Streams, i, part: RowPart::Mute }));
        }
        Tab::Windows => {}
        Tab::Time => {
            ids.extend([TimeId::Back, TimeId::Zone, TimeId::Ntp, TimeId::TwelveHour].map(Id::Time));
            ids.extend(row(ListId::Time, s.lists().len(ListId::Time)));
        }
        Tab::Power => {
            ids.push(Id::Power(PowerId::Back));
            ids.extend(crate::power::PowerAct::ALL.map(|act| Id::Power(PowerId::Act(act))));
        }
        Tab::Brightness => {
            ids.extend([Setting::DimAfter, Setting::ScreenOff].map(|t| Id::Control(Control::Setting(t))));
            ids.push(Id::ScreensOff);
            ids.push(Id::Settings(SettingsId::Switch(Setting::LidSleep)));
        }
        Tab::Touchpad | Tab::Sysinfo => {}
    }
    ids
}

fn draw_once(rng: &mut Rng, s: &State, w: &mut World, clock: &mut u64) -> Option<Event> {
    let library = s.library_view().library();
    Some(match rng.below(100) {
        // Time passes, mostly a little.
        0..=14 => {
            *clock += match rng.below(20) {
                // Long enough to sleep, now and then.
                0 if rng.one_in(8) => 900 + rng.below(600) as u64,
                0 => 30 + rng.below(370) as u64,
                1..=3 => 5 + rng.below(20) as u64,
                _ => rng.below(3) as u64,
            };
            Event::Tick { unix_secs: 1_800_000_000 + *clock, mono_secs: *clock }
        }
        // Taps and long presses on what is shown, sometimes as a press down and up.
        15..=39 => {
            let ids = if rng.one_in(4) { bar() } else { targets(rng, s) };
            let id = rng.pick(&ids)?.clone();
            let press = match rng.below(10) {
                0 => PointerEvent::LongPress(id),
                1 => PointerEvent::Down(id, None),
                2 => PointerEvent::Up(s.pointer().pressed()?.clone()),
                3 if s.pad().route() == PadRoute::Ui && (s.pad().on_top() || !id.on_top()) => return Some(PointerEvent::Focus(id).into()),
                4 => PointerEvent::HideFocus,
                _ => PointerEvent::Activate(id),
            };
            // A press by touch, rather than the pad's A, hides the ring first, as the UI does. Without
            // the pad on ClamShell's screens, it is touch.
            let touch = s.pad().route() != PadRoute::Ui || rng.one_in(2);
            if touch && s.pointer().show_focus() && press != PointerEvent::HideFocus {
                w.next = Some(press.into());
                PointerEvent::HideFocus.into()
            } else {
                press.into()
            }
        }
        // The pad in the Library.
        40..=43 if !(s.pad().route() == PadRoute::Ui && s.pad().on_top()) => LibraryViewEvent::Rows(3 + rng.below(6)).into(),
        40..=43 => match rng.below(7) {
            0 => LibraryViewEvent::ListStep(rng.below(5) as i32 - 2).into(),
            1 => LibraryViewEvent::CollectionStep(rng.below(3) as i32 - 1).into(),
            2 => LibraryViewEvent::Rows(3 + rng.below(6)).into(),
            3 => LibraryViewEvent::ToggleFavourite.into(),
            4 => LibraryViewEvent::ClearFilter.into(),
            5 => LibraryViewEvent::TogglePin.into(),
            _ => LibraryViewEvent::Continue.into(),
        },
        // Lists scrolled and laid out.
        44..=45 => {
            let list = *rng.pick(&ListId::ALL)?;
            if rng.one_in(2) { ListEvent::Scroll(list, rng.below(9) as f32 - 4.0).into() } else { ListEvent::Visible(list, 2.0 + rng.below(6) as f32).into() }
        }
        // A pending launch answered: its unit appears, or the launcher says it failed.
        46..=52 => {
            let i = rng.below(w.launches.len());
            if w.launches.is_empty() {
                return None;
            }
            let (entry, unit) = w.launches.remove(i);
            if rng.one_in(5) {
                Event::Launch(LaunchEvent::LaunchFailed { entry, unit })
            } else {
                // A Steam game launched with Steam not running starts Steam for it, in a unit of Steam's
                // entry named as the game's launch (system launch/steam.rs).
                if &*entry == "ff6" && rng.one_in(2) {
                    w.units.push(LaunchUnit { key: clamshell_library::key_of("desktop:steam"), ..unit.clone() });
                }
                w.units.push(unit);
                Event::Units(w.units.clone())
            }
        }
        // A window opens: a launch's (a program may open several), a Steam game's, a handed-over app's,
        // or a stray one.
        53..=60 if w.windows.len() > 8 => return None,
        53..=60 => {
            // A launcher's window while one of its games is launching or waited for, often when there can
            // be one: a dialog, such as Steam asking which version to start, comes in front, its launcher's
            // group promoted meanwhile; another window opens behind, and comes in front once the game has
            // waited long enough.
            let launcher = |id: &str| Some(&*crate::session::launchers::launcher_of(library.entry(id)?)?.entry(library)?.key);
            let launching = s.session().launching().iter().map(|l| &*l.entry);
            let waited = s.session().running_entries().iter().filter(|r| matches!(r.origin, Origin::Windows { .. })).map(|r| &*r.id);
            let awaited = s.session().awaited_entry().map(|id| &**id);
            let launchers: Vec<&str> = launching.chain(waited).chain(awaited).filter_map(launcher).collect();
            let units: Vec<&LaunchUnit> = w.units.iter().filter(|u| launchers.contains(&u.key.as_str())).collect();
            if let Some(unit) = rng.pick(&units).filter(|_| rng.one_in(2)) {
                use crate::presentation::WindowRole;
                let role = if rng.one_in(2) { WindowRole::Dialog } else { WindowRole::Normal };
                let (app_id, unit) = (format!("app-{}", unit.key), Some(unit.service()));
                return Some(WindowEvent::Opened(w.open_as(WindowFacts { app_id, unit, role, ..WindowFacts::default() })).into());
            }
            let mut window = match rng.below(7) {
                0 => w.open("steam_app_620", Some("app-steam.scope".into()), None),
                1 => w.open("firefox", None, None),
                2 => w.open("foot", None, None),
                // A launcher's game, marked by the launcher on its process: in Steam's scope, a unit of ours
                // (the launcher's, or its own), or none; known by an app id of its own, or by the mark.
                3 => {
                    let marks: Vec<String> = library.entries().iter().filter_map(|g| library.launcher_mark(g)).collect();
                    let game = rng.pick(&marks)?.clone();
                    let unit = match rng.below(3) {
                        0 => Some("app-steam.scope".into()),
                        1 => rng.pick(&w.units).map(LaunchUnit::service),
                        _ => None,
                    };
                    let app_id = if rng.one_in(3) { game.clone() } else { "game.exe".into() };
                    w.open_as(WindowFacts { app_id, unit, game: Some(game), ..WindowFacts::default() })
                }
                _ => {
                    let unit = rng.pick(&w.units)?.clone();
                    let app = format!("app-{}", unit.key);
                    w.open(&app, Some(unit.service()), None)
                }
            };
            // Some through Xwayland, some of those a dialog, a splash or a utility, as their properties say.
            if rng.one_in(3) {
                use crate::presentation::WindowRole;
                window.x11 = true;
                window.role = *rng.pick(&[WindowRole::Normal, WindowRole::Dialog, WindowRole::Splash, WindowRole::Utility])?;
                if let Some(kept) = w.windows.iter_mut().find(|k| k.id == window.id) {
                    *kept = window.clone();
                }
            }
            WindowEvent::Opened(window).into()
        }
        // A window closes, by itself or as asked; often the one opened last, as a dialog answered.
        61..=64 => {
            let id = match w.closing.pop() {
                Some(id) if !rng.one_in(4) => id,
                _ if rng.one_in(3) => w.windows.last()?.id,
                _ => rng.pick(&w.windows)?.id,
            };
            let closed = w.windows.iter().find(|x| x.id == id).cloned();
            w.windows.retain(|x| x.id != id);
            // Sometimes a program replaces its window with another at once.
            if let Some(closed) = closed.filter(|_| rng.one_in(5)) {
                let again = w.open_as(WindowFacts { title: String::new(), pids: Vec::new(), ..closed });
                w.next = Some(WindowEvent::Opened(again).into());
            }
            WindowEvent::Closed(id).into()
        }
        // A window is tapped, or asks to be shown.
        65..=66 => WindowEvent::Activate(rng.pick(&w.windows)?.id).into(),
        // A unit ends, by itself or as asked; its windows go with it most times.
        67..=69 => {
            let key = match w.ending.pop() {
                Some(k) if !rng.one_in(4) => k,
                _ => rng.pick(&w.units)?.key.clone(),
            };
            w.units.retain(|u| u.key != key.as_str());
            if !rng.one_in(4) {
                let gone = |x: &WindowFacts| x.unit.as_deref().and_then(LaunchUnit::from_unit).is_some_and(|i| i.key == key.as_str());
                let closed = w.windows.iter().filter(|x| gone(x)).map(|x| WindowEvent::Closed(x.id)).collect();
                w.windows.retain(|x| !gone(x));
                w.next = Some(Event::WindowBatch(closed));
                w.ending.retain(|k| *k != key);
            }
            Event::Units(w.units.clone())
        }
        // Something done to an entry: a running one, one on the dock, or any.
        70..=73 => {
            let id = match rng.below(3) {
                0 => rng.pick(s.session().running_entries())?.id.clone(),
                1 => rng.pick(s.dock().items())?.id.clone(),
                _ => rng.pick(library.entries())?.id.clone(),
            };
            let act = [
                EntryAct::Play,
                EntryAct::Show,
                EntryAct::OpenAnother,
                EntryAct::Suspend,
                EntryAct::Suspend,
                EntryAct::ToggleAutostart,
                EntryAct::TogglePin,
                EntryAct::Quit,
                EntryAct::ForceKill,
            ];
            Event::Entry(id, *rng.pick(&act)?)
        }
        // The system threads' answers to what was asked.
        74..=76 => match rng.below(7) {
            0 if w.sticks => {
                if rng.one_in(3) {
                    w.sticks = false;
                    Event::Calibration(CalibrationEvent::Done("pad".into(), None))
                } else {
                    let rest = crate::device_view::calibration::StickAxis { low: 0, centre: 0, high: 0 };
                    let p = crate::device_view::calibration::Progress {
                        phase: crate::device_view::calibration::Phase::Turn,
                        now: [0; 4],
                        seen: [rest; 4],
                        min: -1024,
                        max: 1024,
                    };
                    Event::Calibration(CalibrationEvent::Progress(p))
                }
            }
            1 if w.gyro => {
                w.gyro = false;
                Event::GyroCalibrated(rng.one_in(2))
            }
            2 if w.refresh && rng.one_in(2) => Event::CalibrationRate(if rng.one_in(2) { 60 } else { 120 }),
            2 if w.refresh => {
                w.refresh = false;
                Event::RefreshCalibrated(Ok("done".into()))
            }
            3 if w.account => {
                w.account = false;
                Event::AccountChanged(if rng.one_in(2) { Ok("done".into()) } else { Err("failed".into()) })
            }
            4 if w.screenshot => {
                w.screenshot = false;
                Event::Screenshot(Ok("/tmp/shot.png".into()))
            }
            5 if w.asleep => {
                w.asleep = false;
                if rng.one_in(3) { Event::Idle(IdleEvent::Busy) } else { Event::Resumed }
            }
            6 if let Some(act) = w.power.take() => {
                if act == crate::power::PowerAct::Sleep && rng.one_in(2) {
                    Event::Resumed
                } else {
                    Event::PowerFailed(act, "refused".into())
                }
            }
            _ => return None,
        },
        // Apps' file choosers asked for and given up (see `crate::portal`).
        82 if rng.one_in(4) => {
            let id = 1 + rng.below(4) as u32;
            if rng.one_in(3) {
                return Some(Event::Portal(crate::portal::PortalEvent::Closed(id)));
            }
            let patterns = if rng.one_in(2) { vec!["*.txt".into()] } else { Vec::new() };
            use crate::portal::Asks;
            let asks = match rng.below(4) {
                0 => Asks::Open { folder: true },
                1 => Asks::Save { name: "notes.txt".into() },
                2 => Asks::SaveFiles { names: vec!["a.txt".into(), "notes.txt".into()] },
                _ => Asks::Open { folder: false },
            };
            // Asked by a window's process, a process of none, or the process of none known; from Home,
            // from a folder in it, or from none.
            let asker =
                rng.pick(&s.session().windows().iter().map(|w| w.pids.clone()).collect::<Vec<_>>()).cloned().filter(|_| !rng.one_in(3)).unwrap_or_default();
            let folder = rng.pick(&[None, Some("/home/thor".into()), Some("/home/thor/Pictures".into()), Some("/nowhere".into())])?.clone();
            Event::Portal(crate::portal::PortalEvent::Asked(crate::portal::FileRequest { id, title: String::new(), asks, patterns, asker, folder }))
        }
        // Notifications: a program's sent, sent again or closed, and taps on them.
        82 => {
            let held: Vec<NotificationId> = s.notifications().iter().map(|n| n.id).collect();
            let some = |rng: &mut Rng| match rng.pick(&held) {
                Some(id) if !rng.one_in(4) => *id,
                _ => NotificationId::Bus(1 + rng.below(8) as u32),
            };
            match rng.below(6) {
                0..=2 => {
                    let urgency = *rng.pick(&[Urgency::Low, Urgency::Normal, Urgency::Normal, Urgency::Critical])?;
                    let n = Notification {
                        id: NotificationId::Bus(1 + rng.below(6) as u32),
                        app: "mail".into(),
                        summary: "summary".into(),
                        body: String::new(),
                        urgency,
                        action: rng.one_in(2).then(|| "default".into()),
                        timeout_ms: *rng.pick(&[-1, 0, 1000, 3000, 20_000])?,
                    };
                    NotificationEvent::Notified(Box::new(n)).into()
                }
                3 => NotificationEvent::Closed(1 + rng.below(8) as u32).into(),
                4 => NotificationEvent::Tapped(some(rng)).into(),
                _ => NotificationEvent::Dismissed(some(rng)).into(),
            }
        }
        // Readings.
        77..=81 => Event::Reading(match rng.below(7) {
            0 => Reading::Status(Status {
                battery: Some(rng.below(101) as u8),
                charging: rng.one_in(2),
                discharging: rng.one_in(2),
                volume: Some(rng.below(101) as u8),
                muted: rng.one_in(4),
                brightness: Some(rng.below(101) as u8),
                ..Status::default()
            }),
            1 => {
                let net = |ssid: &str, secure, saved, connected| Network { ssid: ssid.into(), strength: 50, secure, enterprise: false, saved, connected };
                let mut networks = vec![net("home", true, true, rng.one_in(2)), net("cafe", false, false, false), net("work", true, false, false)];
                networks.truncate(rng.below(4));
                Reading::Wifi(Wifi { present: true, on: !rng.one_in(5), networks, ..Wifi::default() })
            }
            2 => {
                let dev = |name: &str, paired, connected| BtDevice { address: format!("00:{name}"), name: name.into(), kind: Kind::Other, paired, connected };
                let mut devices = vec![dev("buds", true, rng.one_in(2)), dev("pad", false, false)];
                devices.truncate(rng.below(3));
                Reading::Bluetooth(Bluetooth { present: true, on: true, devices, ..Bluetooth::default() })
            }
            3 => {
                let out = |id, name: &str, default| AudioOutput { id, name: name.into(), default };
                let stream = |id, app: &str| Stream { id, app: app.into(), title: String::new(), volume: 50, muted: false };
                let mut outputs = vec![out(1, "speakers", rng.one_in(2)), out(2, "buds", false)];
                outputs.truncate(rng.below(3));
                let mut streams = vec![stream(5, "mpv"), stream(6, "game")];
                streams.truncate(rng.below(3));
                Reading::Audio(Audio { outputs, streams, seen: 0 })
            }
            4 => Reading::Account({
                use crate::setup::account::Account;
                match rng.below(6) {
                    0 => Account::NoHelper,
                    1 => Account::Failed("no polkit agent".into()),
                    _ => Account::Read { password: !rng.one_in(3), ssh: rng.one_in(2) },
                }
            }),
            5 => Reading::Clipboard(rng.one_in(2).then(|| "pasted".into())),
            6 if rng.one_in(2) => {
                let user = 1 + rng.below(4096) as u32;
                Reading::Headroom(crate::levels::Headroom {
                    user,
                    set: user + rng.below(4096) as u32,
                    available: user + rng.below(4096) as u32,
                    room: 100 + rng.below(400) as u16,
                })
            }
            _ => Reading::Installed(crate::status::Installed { mesa: Some("26.2.6".into()), turnip_devel: rng.one_in(2).then(|| "27.0-devel".into()) }),
        }),
        // The device's keys and buttons; the power key down, or up after a press, a hold or a long press.
        83..=86 if rng.one_in(5) => Event::PowerKey(if w.key_dark.is_some() {
            let held = [200, 999, 1000, 6000].map(std::time::Duration::from_millis);
            crate::power_key::PowerKeyEvent::Released { held: *rng.pick(&held)? }
        } else {
            crate::power_key::PowerKeyEvent::Pressed
        }),
        83..=86 => {
            let keys = [
                HardwareKey::VolumeUp,
                HardwareKey::VolumeDown,
                HardwareKey::BrightnessUp,
                HardwareKey::BrightnessDown,
                HardwareKey::Mute,
                HardwareKey::Screenshot,
                HardwareKey::BottomView,
                HardwareKey::CloseWindow,
                HardwareKey::Quit,
                HardwareKey::BottomPower,
                HardwareKey::WindowDown,
                HardwareKey::WindowUp,
                HardwareKey::WindowPrevious,
                HardwareKey::WindowNext,
            ];
            Event::HardwareKey(*rng.pick(&keys)?)
        }
        87..=89 => match rng.below(8) {
            0 => Event::Home,
            1 => Event::PadSwitch,
            2 => Event::TextInput(rng.one_in(2)),
            3 => Event::BottomTouched,
            4 => Event::Paste,
            5 => Event::Overview(OverviewEvent::Toggle),
            // A press on an overlay's target.
            6 => PointerEvent::Act(match rng.below(3) {
                0 => Id::WindowArrow { next: rng.one_in(2) },
                1 => Id::OverviewWindow(rng.pick(s.session().windows())?.id),
                _ => {
                    let held: Vec<_> = s.notifications().iter().map(|n| n.id).collect();
                    Id::Notification { id: *rng.pick(&held)?, close: rng.one_in(2) }
                }
            })
            .into(),
            _ => Event::Overview(match rng.below(4) {
                0 => OverviewEvent::Step(*rng.pick(&[Dir::Up, Dir::Down, Dir::Left, Dir::Right])?),
                1 => OverviewEvent::Pick(rng.pick(s.session().windows())?.id),
                2 => OverviewEvent::Choose,
                _ => OverviewEvent::Close,
            }),
        },
        // Idle's sources.
        90..=92 => Event::Idle(match rng.below(7) {
            0 => IdleEvent::Watching(true),
            1 => IdleEvent::CompositorQuiet,
            2 => IdleEvent::CompositorInput,
            3 => IdleEvent::KeptAwake,
            4 => IdleEvent::Lid(rng.one_in(2)),
            _ => IdleEvent::DeviceInput,
        }),
        // Levels and the slider.
        93 => match rng.below(5) {
            0 => LevelEvent::Step(Level::Volume, if rng.one_in(2) { 1 } else { -1 }).into(),
            1 => LevelEvent::Set(Level::Brightness, rng.below(101) as u8).into(),
            2 => {
                let control = match rng.below(6) {
                    0 => Control::Volume,
                    1 => Control::Brightness,
                    2 => Control::Setting(Setting::HdrPeak),
                    5 if rng.one_in(2) => Control::Setting(Setting::DimAfter),
                    5 => Control::Setting(Setting::ScreenOff),
                    3 => Control::Light(crate::lights::LightParam::ALL.get(rng.below(3)).copied().unwrap_or(crate::lights::LightParam::Hue)),
                    _ => Control::Curve(crate::curve::CurveParam::ALL.get(rng.below(6)).copied().unwrap_or(crate::curve::CurveParam::Highlights)),
                };
                Slide::Start { control, x: rng.below(100) as f32, width: 100.0 }.into()
            }
            3 => Slide::To { x: rng.below(100) as f32 }.into(),
            _ => Slide::End.into(),
        },
        // The screens as the compositor says them: the second's size changes as a nested window is resized.
        94 if rng.one_in(3) => {
            use crate::presentation::{Panel, Screens};
            let pixels = (rng.below(1300) as u32, rng.below(1100) as u32);
            let millimetres = (!rng.one_in(3)).then(|| (rng.below(80) as u32, rng.below(70) as u32));
            Reading::Screens(Box::new(Screens {
                top: Panel { pixels: (1920, 1080), ..Panel::default() },
                bottom: Panel { pixels, millimetres, ..Panel::default() },
            }))
            .into()
        }
        94 => {
            let mut modes = crate::presentation::modes::DisplayModes::default();
            w.rates.clear();
            for _ in 0..rng.below(5) {
                let hz = rng.below(240) as u16 + 1;
                modes.add(i32::from(hz) * 1000);
                w.rates.push(hz);
            }
            w.start_rate = if rng.one_in(2) { w.rates.iter().copied().min().unwrap_or(0) } else { 0 };
            modes.set_start(i32::from(w.start_rate) * 1000);
            Reading::DisplayModes(modes).into()
        }
        // The pad's inputs while it listens on the keymap edit screen.
        95 if s.pad().route() == PadRoute::Listen => {
            let inputs: Vec<Input> = Input::all().collect();
            Event::Listened(*rng.pick(&inputs)?)
        }
        // A stray program's tray icon comes or goes.
        96 if rng.one_in(2) => {
            let pid = w.windows.iter().filter(|x| x.app_id == "foot").find_map(|x| x.pids.first().copied());
            let entry = |id: i32| crate::session::tray::TrayEntry { id, label: format!("item {id}"), enabled: true, checked: None, children: Vec::new() };
            let item = crate::session::tray::TrayItem {
                key: ":1.5/StatusNotifierItem".into(),
                id: "foot".into(),
                title: "Foot".into(),
                pid: if rng.one_in(3) { Some(4242) } else { pid },
                unit: if rng.one_in(3) { rng.pick(&w.units).map(LaunchUnit::service) } else { None },
                icon: None,
                menu: vec![entry(1), crate::session::tray::TrayEntry { children: vec![entry(3)], ..entry(2) }],
            };
            Event::Tray(if rng.one_in(3) { Vec::new() } else { vec![item] })
        }
        96 if rng.one_in(2) => Event::Fetching(rng.one_in(2)),
        // Controllers come and go, and a row's player is stepped by the pad.
        96 => {
            use crate::device_view::controllers::ControllerEvent;
            let key = *rng.pick(&["thor", "pad", "pad2"])?;
            Event::Controller(match rng.below(3) {
                0 => ControllerEvent::Connected { key: key.into(), name: format!("{key} controller") },
                1 => ControllerEvent::Disconnected(key.into()),
                2 if rng.one_in(3) => ControllerEvent::StepCount(if rng.one_in(2) { 1 } else { -1 }),
                _ => ControllerEvent::Step(rng.below(4) as u16, if rng.one_in(2) { 1 } else { -1 }),
            })
        }
        97 if rng.one_in(4) => {
            // Read by a rescan, or after one of the edit mode's writes.
            if rng.one_in(2) { Event::Library(Box::new(library.clone())) } else { Event::LibraryWritten(Box::new(library.clone())) }
        }
        97 if rng.one_in(5) => Event::NotSaved(rng.pick(&["library.json", "settings/"])?),
        97 if rng.one_in(3) => Event::StartedWithoutSettings(rng.pick(&["steam:620", "steam:1"])?.to_string().into()),
        97 => Event::DumpWindowEvents("window-events.json".into()),
        // A system thread started again after a panic.
        98 => match rng.below(10) {
            0..=3 => Event::Restarted(*rng.pick(&crate::Thread::ALL)?),
            4 => Event::Enqueue,
            // A game's process told its resolution as it connected.
            5 => {
                let unit = rng.pick(&w.units).map(LaunchUnit::service);
                Event::Reading(Reading::Told { unit, game: None, resolution: crate::settings::Resolution::Half })
            }
            6 => Event::Reading(Reading::XwaylandModes(vec![(640, 480), (1280, 720)])),
            // The files thread's progress and ends, for the operations sent.
            7 if w.files > 0 => {
                w.files -= 1;
                Event::Files(crate::library_view::files::FilesEvent::Done(if rng.one_in(3) { Err("no room".into()) } else { Ok("done".into()) }))
            }
            7 => Event::Files(crate::library_view::files::FilesEvent::Busy { what: "Copying a".into(), fraction: 0.5 }),
            // Quit (SIGTERM): the state saves; the run goes on, as if ClamShell were started again.
            8 if rng.one_in(10) => Event::Quit,
            // What the metadata thread found for an entry.
            9 => {
                let id = rng.pick(library.entries())?.id.clone();
                Event::Meta { id, meta: crate::Meta { cover: Some("/tmp/cover.png".into()), duration: Some(60), ..crate::Meta::default() } }
            }
            _ => Event::Fetching(rng.one_in(2)),
        },
        99 => {
            let window = rng.pick(&w.windows)?.clone();
            match rng.below(10) {
                0 => {
                    let window = if rng.one_in(2) && w.windows.len() < 9 {
                        // Now and then a dialog of a window there, in its program (whose stack may then be
                        // moved down with the dialog in front, and up again).
                        match rng.pick(&w.windows).cloned().filter(|_| rng.one_in(3)) {
                            Some(parent) => w.open(&parent.app_id, parent.unit.clone(), Some(parent.id)),
                            None => w.open("foot", None, None),
                        }
                    } else {
                        window
                    };
                    WindowEvent::Opened(window).into()
                }
                1 => {
                    w.windows.retain(|w| w.id != window.id);
                    WindowEvent::Closed(window.id).into()
                }
                2 => {
                    let title = format!("title {}", rng.below(5));
                    if let Some(w) = w.windows.iter_mut().find(|w| w.id == window.id) {
                        w.title.clone_from(&title);
                    }
                    WindowEvent::Title { window: window.id, title }.into()
                }
                3 => WindowEvent::KeyboardFocus(Some(window.id)).into(),
                4 => WindowEvent::KeyboardFocus(None).into(),
                5 => Event::HomeHeld(rng.one_in(2)),
                6 => Event::PadActive,
                7 => {
                    use crate::presentation::{WindowLimits, WindowRole};
                    let mut window = window;
                    window.limits = if rng.one_in(2) { WindowLimits { min: (640, 480), max: (640, 480) } } else { WindowLimits::default() };
                    let transfer = if rng.one_in(2) { crate::colour::TransferFunction::Pq } else { crate::colour::TransferFunction::Gamma(22000) };
                    window.colour = rng.one_in(2).then(|| Arc::new(crate::colour::ColourDescription { transfer, ..Default::default() }));
                    window.role = if rng.one_in(2) { WindowRole::Utility } else { WindowRole::Normal };
                    WindowEvent::Changed(window).into()
                }
                8 => Event::HomeTap,
                _ => WindowEvent::Activate(window.id).into(),
            }
        }
        _ => return None,
    })
}

/// Sync run again: what it sends now (invariant 1 wants nothing).
fn sync_again(s: &mut State) -> Vec<Effect> {
    let mut out = Out::default();
    s.sync(&mut out);
    out.effects
}

/// The entries running before an event, those launching with when they were asked for, and the
/// notifications held with whether each has an action.
type Before = (Vec<Arc<str>>, Vec<(Arc<str>, u64)>, Vec<(NotificationId, bool)>);

/// Checks the invariants after `event` gave `effects`. `before` is the state's running and launching
/// entries before the event.
fn check(s: &mut State, sent: &mut Sent, w: &World, effects: &[Effect], before: &Before, started: bool) -> Result<(), String> {
    macro_rules! ensure {
        ($cond:expr, $($arg:tt)*) => {
            if !$cond {
                return Err(format!($($arg)*));
            }
        };
    }
    // The user's programs aren't started while the account holds them: unread, unreadable or without a
    // password (see `crate::setup::wizard`). And Setup, while it shows, is in front.
    ensure!(!(s.setup().holds_programs() && effects.iter().any(|e| matches!(e, Effect::Launch { .. }))), "launched while the account holds programs");
    ensure!(s.setup().wizard().is_none() || s.session().shown_app() == Some(clamshell_library::BuiltinApp::Setup), "Setup is needed but not in front");
    // An account that failed to read is read again within the longest wait, and only then.
    let failed = matches!(s.setup().account(), crate::setup::account::Account::Failed(_));
    let reread = s.setup().reread_at();
    ensure!(failed == reread.is_some(), "account {:?} with a read again at {reread:?}", s.setup().account());
    ensure!(reread.is_none_or(|at| at <= s.clock().mono() + crate::setup::REREAD_MOST), "the account read again only at {reread:?}");
    // 4. Live window ids are unique.
    for (i, window) in s.session().windows().iter().enumerate() {
        ensure!(!s.session().windows().iter().skip(i + 1).any(|other| other.id == window.id), "duplicate window id {}", window.id);
    }
    // An app's pick shows only over the Library; one of ClamShell's own may wait behind a window.
    let app_pick = s.library_view().pick().is_some_and(|p| matches!(p.purpose, crate::library_view::pick::PickFor::App { .. }));
    let home = matches!(s.top(), Top::App { app, .. } if app == crate::builtin_apps::home());
    ensure!(!app_pick || home, "an app's pick not shown: {:?}", s.top());
    ensure!(s.session().down_history_valid(), "bottom placement history has a closed or duplicate window, or a rule on a dialog");
    ensure!(s.session().selections_valid(), "a selected window is not in its top group, or a screen's window is not open or on both screens");
    ensure!(s.session().overview_valid(), "the overview is open for a group not in front, or with fewer than two windows, or a choice not in it");
    // Every window has a group once the event is settled, except one of a program still starting, whose
    // window waits for its launch to say whose it is.
    let unplaced = s
        .session()
        .windows()
        .iter()
        .find(|w| w.group.is_none() && !s.session().launching().iter().any(|l| l.mark.as_deref().is_some_and(|mark| w.marked(mark))));
    ensure!(unplaced.is_none(), "window {:?} has no group after the settle", unplaced.map(|w| w.id));
    // A window's group is the one its facts give it (see `Session::home_of`): the group stored and the
    // owner worked out don't disagree once the event is settled.
    let library = s.library_view().library();
    let misplaced = s.session().windows().iter().find(|w| w.group.as_ref().is_some_and(|g| !s.session().home_of(w, library).is(g)));
    ensure!(misplaced.is_none(), "window {:?} is in group {:?}, not its own", misplaced.map(|w| w.id), misplaced.and_then(|w| w.group.clone()));
    ensure!(s.session().keyboard_focus().is_none_or(|id| s.session().window(id).is_some()), "keyboard focus names a closed window");
    let session = s.session();
    // The keyboard focus is on a window shown, on either screen: it is computed so (see
    // `Session::keyboard_focus`).
    let focus = session.keyboard_focus();
    ensure!(
        focus.is_none_or(|id| session.shown(id)),
        "keyboard focus on window {focus:?}, which isn't shown (top {:?}, bottom {:?})",
        session.top_window().map(|w| w.id),
        session.bottom_window().map(|w| w.id)
    );
    ensure!(session.top_window().is_none_or(|w| session.topmost(session.root_of(w.id)) == w.id), "the top screen's window is not the topmost of its stack");
    // The bottom screen's window is the root of its stack, which goes down whole.
    ensure!(session.bottom_window().is_none_or(|w| session.root_of(w.id) == w.id), "the bottom screen's window is a dialog of another");
    // Stepping (WindowNext/WindowPrevious) has somewhere to go exactly when the group in front has another
    // top-level window, and the window in front's root is one of them.
    if let Some(top) = session.top_window() {
        let root = session.root_of(top.id);
        let roots: Vec<i64> =
            top.group.as_ref().map_or_else(Vec::new, |g| session.windows().iter().filter(|w| session.top_level_in(w, g)).map(|w| w.id).collect());
        let steps = roots.len() > 1 && roots.contains(&root);
        ensure!(
            session.has_other_top_window() == steps,
            "has another top window {}, but stepping from {root} among {roots:?} would {}change it",
            session.has_other_top_window(),
            if steps { "" } else { "not " }
        );
    } else {
        ensure!(!session.has_other_top_window(), "another top window with none in front");
    }
    ensure!(s.presentation().display_modes().rates().iter().all(|hz| (1..=1000).contains(hz)), "invalid detected refresh rate");
    ensure!(s.presentation().display_modes().rates().windows(2).all(|pair| matches!(pair, [a,b] if a < b)), "refresh choices not sorted and unique");
    // 1. Sync converges.
    let again = sync_again(s);
    ensure!(again.is_empty(), "1: sync again sends {again:?}");

    // 2. What was sent mirrors the state.
    for e in effects {
        match e {
            Effect::PadRoute(r) => sent.route = Some(*r),
            Effect::PadActivity(watch) => sent.pad_activity = *watch,
            Effect::Gyro(on) => sent.gyro = *on,
            Effect::PadIdle(idle) => sent.pad_idle = *idle,
            Effect::Keymap(player, k) => {
                if let Some(slot) = sent.keymaps.get_mut(player.index()) {
                    *slot = Some(k.clone());
                }
            }
            Effect::Apply { entry, settings } => sent.apply = Some((entry.clone(), *settings)),
            Effect::Watch(Watch::Status, on) => sent.status = *on,
            Effect::Watch(w, on) if !matches!(w, Watch::Status | Watch::Account) => {
                sent.watched.retain(|x| x != w);
                if *on {
                    sent.watched.push(*w);
                }
            }
            Effect::Watch(Watch::Account, on) => sent.account = *on,
            Effect::Compositor(Compositor::Outputs { top, bottom }) => sent.outputs = (*top, *bottom),
            Effect::Compositor(Compositor::Refresh(hz)) => sent.refresh = *hz,
            Effect::Compositor(Compositor::Scrolling(d)) => sent.scrolling = *d,
            Effect::Brightness { level, bottom, headroom, .. } => {
                sent.brightness = Some((*level, *bottom));
                sent.headroom = *headroom;
            }
            Effect::SizeTouchpad(layout) => sent.touchpad = *layout,
            Effect::Players(players) => sent.players.clone_from(players),
            Effect::Lights(lit) => sent.lights = Some(*lit),
            Effect::Save(Save::Settings(v)) => sent.saved_settings = Some(v.clone()),
            Effect::Save(Save::Keymaps(v)) => sent.saved_keymaps = Some(v.clone()),
            Effect::Save(Save::Curves(v)) => sent.saved_curves = Some(v.clone()),
            Effect::Save(Save::Lights(v)) => sent.saved_lights = Some(v.clone()),
            Effect::Save(Save::WindowRules(v)) => sent.saved_rules = Some(v.clone()),
            _ => {}
        }
    }
    // 14. The pad thread's players (as sent; one never sent is player 1, as there) are the state's.
    for c in s.device_view().controllers().list() {
        let sent_player = sent.players.of(&c.key);
        ensure!(sent_player == c.player, "14: {} is player {} but the pad thread has {}", c.key, c.player.number(), sent_player.number());
    }
    ensure!(
        sent.players.count == s.device_view().controllers().count(),
        "14: the pad thread has {} players, not {}",
        sent.players.count.number(),
        s.device_view().controllers().count().number()
    );
    let running = s.session().running_entries();
    ensure!(
        running.iter().enumerate().all(|(i, entry)| running.iter().skip(i + 1).all(|other| entry.id == other.id || entry.key != other.key)),
        "entry control keys alias different programs"
    );
    let keys = s.device_view().controllers().list();
    ensure!(keys.iter().enumerate().all(|(i, c)| !keys.iter().skip(i + 1).any(|o| o.key == c.key)), "14: a controller listed twice");
    if started {
        ensure!(sent.route == Some(s.pad().route()), "2: route sent {:?}, state {:?}", sent.route, s.pad().route());
        // Each player's, up to how many there are.
        for player in s.device_view().controllers().count().up_to() {
            let in_force = s.keymapping().in_force(s.in_force().get(Setting::keymap(player)));
            let sent_k = sent.keymaps.get(player.index()).and_then(Option::as_ref);
            ensure!(sent_k == Some(&in_force), "2: player {}'s keymap sent {:?}, in force {}", player.number(), sent_k.map(|k| k.id), in_force.id);
        }
        // The gyro is open while the screens are on and a player's keymap in force maps it, player 1's
        // while the game has the pad.
        let gyro = s.idle().stage() < Stage::Off
            && s.device_view().controllers().count().up_to().any(|p| {
                (p != crate::device_view::controllers::Player::ONE || s.pad().route() == PadRoute::Game)
                    && s.keymapping().in_force(s.in_force().get(Setting::keymap(p))).uses_gyro()
            });
        ensure!(sent.gyro == gyro, "2: gyro sent {}, wanted {gyro}", sent.gyro);
        // The controllers report slowly exactly while the screens are off.
        let pad_idle = s.idle().stage() >= Stage::Off;
        ensure!(sent.pad_idle == pad_idle, "2: pad idle sent {}, wanted {pad_idle}", sent.pad_idle);
        let seen = s.idle().stage() < Stage::Off;
        let by_app = matches!(s.top(), Top::App { app, .. } if seen && crate::builtin_apps::definition(app).watches.contains(&crate::Watch::Account));
        let reads = s.setup().reads_account() || by_app;
        ensure!(sent.account == reads, "2: account watched {}, read {reads}", sent.account);
        let lights = s.lights_shown();
        ensure!(sent.lights == Some(lights), "2: lights sent {:?}, shown {lights:?}", sent.lights);
    }
    // What was saved last is what the state holds: no change goes unsaved, and none is saved partly.
    // (Except while a slider is held: what it slides is saved once, when it is let go.)
    let held = s.slider.is_some();
    ensure!(held || sent.saved_settings.as_ref().is_none_or(|v| v == s.prefs().settings()), "2: the settings differ from those saved");
    ensure!(held || sent.saved_keymaps.as_ref().is_none_or(|v| v == s.keymapping().keymaps()), "2: the keymaps differ from those saved");
    ensure!(held || sent.saved_curves.as_ref().is_none_or(|v| v == s.curving().curves()), "2: the curves differ from those saved");
    ensure!(held || sent.saved_lights.as_ref().is_none_or(|v| v == s.lighting().sets()), "2: the light sets differ from those saved");
    ensure!(held || sent.saved_rules.as_ref().is_none_or(|v| v == s.session().window_rules()), "2: the window rules differ from those saved");
    let screens_on = s.idle().stage() < Stage::Off;
    ensure!(sent.status == screens_on, "2: status watched {}, screens on {screens_on}", sent.status);
    // At most one tab's watch is on, and it is the open tab's (the dock's menu shows the battery's).
    let tab = (s.bottom().tab().definition().watch)(s);
    ensure!(
        sent.watched.len() <= 1 && sent.watched.iter().all(|w| Some(*w) == tab || *w == Watch::Battery || *w == Watch::Time),
        "2: watches on {:?}, the tab's {tab:?}",
        sent.watched
    );
    // (The refresh rate calibration keeps the bottom screen off while it runs.)
    let outputs = (screens_on, !s.bottom_off() && !s.device_view().calibrating());
    ensure!(sent.outputs == outputs, "2: outputs sent {:?}, state {outputs:?}", sent.outputs);
    // Once ClamShell set a level, the screens have it, or a third of it (at least 1) while dimmed; the
    // second screen also while it is dimmed alone.
    if let Some(level) = s.levels().brightness().level {
        let dimmed = s.idle().stage() >= Stage::Dimmed;
        let third = (level / 3).max(1).min(level);
        let want = (if dimmed { third } else { level }, if dimmed || s.bottom_dimmed() { third } else { level });
        ensure!(sent.brightness == Some(want), "2: brightness sent {:?}, level {level}, dimmed {dimmed}", sent.brightness);
    }
    // Once a brightness was sent, the last asks for the headroom mode exactly while it is wanted: a
    // window above white in front on the top screen, the screens on.
    if sent.brightness.is_some() {
        ensure!(sent.headroom == s.headroom_wanted(), "2: headroom sent {}, wanted {}", sent.headroom, s.headroom_wanted());
    }
    if s.headroom_wanted() {
        ensure!(matches!(s.top(), crate::Top::Window { .. }) && screens_on, "2: headroom wanted with {:?}, screens on {screens_on}", s.top());
    }
    // The refresh, from the rates the model told: the calibration's while it runs; else the settings' (the
    // entry waited for to come in front, else in force) Refresh if set; else, under a
    // frame rate cap the start rate isn't a multiple of, a rate the screen has that the cap divides with
    // none higher (0 if there is none), so every capped frame is shown for as many refreshes; else 0, the
    // screen as it is.
    let settings = s.session().awaited_entry().map_or_else(|| s.in_force(), |id| s.settings_of(id));
    let (wanted, cap) = (settings.get(Setting::Refresh), settings.get(Setting::FpsCap));
    if let Some(hz) = s.device_view().calibration_rate() {
        ensure!(sent.refresh == hz, "2: refresh sent {}, the calibration's {hz}", sent.refresh);
    } else if wanted != 0 || cap == 0 || w.start_rate == 0 || w.start_rate.is_multiple_of(cap) {
        ensure!(sent.refresh == wanted, "2: refresh sent {}, set {wanted} (cap {cap}, start {})", sent.refresh, w.start_rate);
    } else {
        let divided = |hz: &u16| hz.is_multiple_of(cap);
        let best = w.rates.iter().copied().filter(divided).max().unwrap_or(0);
        ensure!(
            sent.refresh == best,
            "2: refresh sent {} under cap {cap} from start {}, rates {:?}: the highest the cap divides is {best}",
            sent.refresh,
            w.start_rate,
            w.rates
        );
    }
    // The hardware's settings: those of the entry waited for to come in front, else in force; never a
    // background launch's (no other route gives the hardware settings).
    let apply = match s.session().awaited_entry() {
        Some(id) => (Some(id.clone()), s.settings_of(id)),
        None => (s.session().program().cloned(), s.in_force()),
    };
    ensure!(sent.apply.as_ref() == Some(&apply), "2: applied {:?}, wanted {:?}", sent.apply, apply);
    let scrolling: crate::settings::Scrolling = s.in_force().choice();
    ensure!(sent.scrolling == scrolling, "2: scrolling sent {:?}, in force {scrolling:?}", sent.scrolling);
    let touchpad = s.presentation().touchpad();
    ensure!(sent.touchpad == touchpad, "2: touchpad sent {:?}, the second screen's {touchpad:?}", sent.touchpad);

    // 3. The pad's route.
    ensure!(
        sent.pad_activity == s.session().top_window().is_some_and(|w| Some(w.id) != s.session().keyboard_focus()),
        "pad activity watch differs from keyboard focus"
    );
    let route = s.pad().route();
    let listening = s.listening();
    // A dock entry moving or the overview open takes the pad for stepping, before a game or listening.
    let stepping = (s.dock().moving().is_some() && s.bottom().tab() == Tab::Dock) || s.session().overview().is_some();
    let claimant = if s.pad().mouse_on() {
        PadRoute::Mouse
    } else {
        match s.top() {
            Top::App { .. } => PadRoute::Ui,
            Top::Window { .. } => PadRoute::Game,
        }
    };
    ensure!(
        (route == PadRoute::Listen) == (listening && !stepping && (claimant == PadRoute::Ui || route == PadRoute::Listen)),
        "3: route {route:?}, listening {listening}"
    );
    if listening {
        ensure!(route != PadRoute::Ui || stepping, "3: listening but route Ui");
    }
    if stepping {
        ensure!(route == PadRoute::Ui, "3: stepping (a dock entry or the overview) but the route is {route:?}");
    }
    if claimant == PadRoute::Ui && !stepping {
        ensure!(route == if listening { PadRoute::Listen } else { PadRoute::Ui }, "3: the Library claims, route {route:?}");
    }
    ensure!(route == claimant || route == PadRoute::Ui || route == PadRoute::Listen || route == PadRoute::Keys, "3: route {route:?}, claimant's {claimant:?}");
    // Typing is the pad moved to the second screen while it shows the keyboard, never the keyboard alone.
    ensure!(route != PadRoute::Keys || (s.bottom().tab() == Tab::Keyboard && claimant != PadRoute::Ui), "3: typing on {:?}", s.bottom().tab());
    ensure!(
        route != PadRoute::Ui || s.bottom().tab() != Tab::Keyboard || claimant == PadRoute::Ui || stepping,
        "3: the second screen's pad on the keyboard isn't typing"
    );
    let again = s.reconcile_pad();
    ensure!(again.is_none(), "3: reconciling again changes the route to {again:?}");
    // A hold on the Library's selected entry shows the ring on its actions whatever has the pad, since the ring
    // is what shows the actions are open. It stays until the next touch hides it, though the focus may
    // move meanwhile (the Device view opening puts it on its first row).
    if !s.pointer().show_focus() {
        sent.ring_by_hold = false;
    } else if route != PadRoute::Ui && s.library_view().in_actions(s.pointer()) {
        sent.ring_by_hold = true;
    }
    ensure!(!s.pointer().show_focus() || route == PadRoute::Ui || sent.ring_by_hold, "3: the focus ring shows with route {route:?}");

    // 4. The session.
    let session = s.session();
    let running = session.running_entries();
    for (i, r) in running.iter().enumerate() {
        ensure!(!running.iter().skip(i + 1).any(|o| o.id == r.id), "4: {} runs twice", r.id);
        match r.origin {
            Origin::Ours => ensure!(session.has_units(&r.key), "4: {} runs as ours without a unit", r.id),
            // Except in the event that found it: an earlier instance's scope may still be listed (its
            // process outlived its windows), and follow_units, which runs before the windows are
            // followed, makes it a launch at the next event.
            Origin::Found { .. } => ensure!(!session.has_units(&r.key) || !before.0.contains(&r.id), "4: {} found with its unit listed", r.id),
            Origin::Windows { .. } => {}
        }
        if session.paused(&r.id) {
            ensure!(r.origin == Origin::Ours, "4: {} paused as {:?}", r.id, r.origin);
        }
        if session.suspended(&r.id) {
            ensure!(session.paused(&r.id), "4: {} suspended, not paused", r.id);
        }
    }
    let launching = session.launching();
    for e in effects {
        if let Effect::Launch { unit, launch, .. } = e
            && hands_over(launch)
        {
            sent.handovers.push(unit.clone());
        }
    }
    sent.handovers.retain(|u| launching.iter().any(|l| l.unit == *u));
    // A launcher's entry may also be launching to be handed a game: the launcher, which runs once, takes
    // the game from the second (as Heroic does), so a game tapped while the launcher starts isn't lost.
    for (i, l) in launching.iter().enumerate().filter(|(_, l)| !sent.handovers.contains(&l.unit)) {
        let twice = launching.iter().skip(i + 1).any(|o| o.entry == l.entry && !sent.handovers.contains(&o.unit));
        ensure!(!twice, "4: {} launching twice", l.entry);
        ensure!(!session.units().contains(&l.unit), "4: {} launching with its unit listed", l.entry);
    }
    if let Some(p) = session.program() {
        ensure!(session.running(p).is_some(), "4: program {p} doesn't run");
    }
    // What is to come in front has a deadline no further than the longest wait, not passed, and waits for
    // a launch starting or listed, or an entry that runs (see session/intent.rs).
    if let Some(intent) = session.front_launch() {
        let now = s.clock().mono();
        let longest = crate::session::intent::WINDOW_WAIT.max(crate::session::running::LAUNCHER_WAIT);
        ensure!(now <= intent.until() && intent.until() <= now + longest, "4: front intent until {} at {now}", intent.until());
        let runs = running.iter().any(|r| r.key == intent.key());
        let started = intent.unit().is_some_and(|u| launching.iter().any(|l| l.unit == *u) || session.units().contains(u));
        ensure!(runs || started, "4: front intent {intent:?} for nothing");
        // A launcher's game waited for long enough has its launcher in front, if the launcher has a window
        // that can be (see `Session::follow_launcher`).
        ensure!(!session.launcher_left_behind(now, s.library_view().library()), "4: {intent:?}'s launcher left behind");
    }
    if let Some(owner) = session.top_window().and_then(|w| session.running_of(w)) {
        ensure!(session.program() == Some(&owner.id), "4: program {:?}, the focused window's {}", session.program(), owner.id);
    }
    for q in session.quitting_entries(s.clock().mono()) {
        ensure!(session.running(q).is_some(), "4: {q} quitting, not running");
        ensure!(!session.paused(q), "4: {q} quitting and paused");
    }
    // A launch quit or force killed before it showed a window runs only while a unit of it is listed; one
    // whose launcher, started for it, is gone has been force killed (see `Session::follow_ours`,
    // `Session::follow_launchers_started`).
    for r in running.iter().filter(|r| !r.seen && session.windows_of(&r.id).next().is_none()) {
        let quitting = session.quitting_entries(s.clock().mono()).any(|q| *q == r.id);
        ensure!(!quitting || session.has_units(&r.key), "4: {} quit before it started, still running", r.id);
        ensure!(r.launcher.as_ref().is_none_or(|u| session.units().contains(u)), "4: {} runs on after the launcher started for it ended", r.id);
    }

    // 5. The dock.
    let items = s.dock().items();
    for (i, item) in items.iter().enumerate() {
        ensure!(!items.iter().skip(i + 1).any(|o| o.id == item.id), "5: {} on the dock twice", item.id);
        ensure!(item.pinned || session.runs(&item.id) || s.dock().moving() == Some(&item.id), "5: {} on the dock for nothing", item.id);
    }
    for r in running {
        ensure!(items.iter().any(|i| i.id == r.id), "5: {} runs off the dock", r.id);
    }
    let on_dock = |b: &clamshell_library::BuiltinApp| crate::builtin_apps::definition(*b).dock != crate::builtin_apps::DockPlace::Never;
    for b in clamshell_library::BuiltinApp::ALL.into_iter().filter(|b| session.runs_app(*b) && on_dock(b)) {
        ensure!(items.iter().any(|i| &*i.id == b.id()), "5: built-in {b:?} runs off the dock");
    }

    // 6. The Library.
    let library_view = s.library_view();
    let list = library_view.list();
    if !library_view.library().collections.is_empty() {
        ensure!(library_view.current() < library_view.library().collections.len(), "6: collection {} out of range", library_view.current());
    }
    // (The selected entry is the one at the cursor: `LibraryView::selected` is worked out so.)
    if !list.is_empty() {
        let cursor = library_view.cursor().index;
        ensure!(cursor < list.len(), "6: cursor {cursor} past {}", list.len());
    }
    let filter = library_view.filter().to_lowercase();
    for g in list.iter().filter_map(|&i| library_view.library().entries().get(i)) {
        ensure!(g.title.to_lowercase().starts_with(&filter), "6: {} listed for {filter:?}", g.id);
    }

    // 7. Lists.
    for list in ListId::ALL {
        let lists = s.lists();
        let (scroll, len) = (lists.scroll(list), lists.len(list));
        ensure!(scroll.offset() >= 0.0 && scroll.offset() <= scroll.max_offset(len), "7: {list:?} at {} of {len}", scroll.offset());
    }

    // 8. The bottom screen.
    let bottom = s.bottom();
    ensure!(!s.bottom_dimmed() || !bottom.shows_windows(session), "8: dimmed while showing windows");
    // A touch on the bottom screen is input too, and both dim after the same time (the DimAfter setting):
    // the screens are never dimmed by idle while the bottom one is lit, unless it shows windows, which never
    // dim. (The bottom screen dimmed with the top one lit is fine: other input, or an app keeping the screen
    // on. Off and asleep come by their own times, which may be before the dim's, or with it never.)
    ensure!(
        s.idle().stage() != Stage::Dimmed || s.bottom_dimmed() || bottom.shows_windows(session),
        "8: the top screen dimmed by idle with the bottom one lit"
    );
    ensure!(bottom.chosen_tab() == bottom.tab() || bottom.tab() == Tab::Keyboard, "8: chosen {:?}, shown {:?}", bottom.chosen_tab(), bottom.tab());
    ensure!(bottom.editor().is_none_or(|e| e.tab() == bottom.tab()), "8: an editor for another tab shown");
    ensure!(bottom.tab() != Tab::Touchpad || bottom.pointing(), "8: the touchpad tab doesn't point");

    // 9. Keymaps.
    let keymaps = s.keymapping().keymaps();
    if let Some(id) = s.keymapping().screen().and_then(|sc| sc.keymap()) {
        let keymap = keymaps.get(id);
        ensure!(keymap.is_some(), "9: the screen's keymap {id} is gone");
        let layer = s.keymapping().edit().layer;
        ensure!(keymap.is_some_and(|k| k.layer_name(layer).is_some()), "9: layer {layer:?} of keymap {id} is gone");
    }
    let settings = s.prefs().settings();
    // Every player's keymap, the tone curve and the lights chosen, at every level, exist (0 is Default).
    let kinds = crate::device_view::controllers::Player::ALL.map(Setting::keymap).into_iter().chain([Setting::Curve, Setting::Lights]);
    for setting in kinds {
        let chosen = std::iter::once(settings.global.get(setting)).chain(settings.overrides.values().filter_map(|o| o.get(setting)));
        for id in chosen.filter(|id| *id != 0) {
            let exists = match setting {
                Setting::Curve => s.curving().curves().get(id).is_some(),
                Setting::Lights => s.lighting().sets().get(id).is_some(),
                _ => keymaps.get(id).is_some(),
            };
            ensure!(exists, "9: {setting:?} {id} chosen and gone");
        }
    }

    // 10. Settings.
    for (entry, o) in &settings.overrides {
        ensure!(!o.is_empty(), "10: {entry} has empty overrides");
        for t in Setting::ALL.into_iter().filter(|t| t.global_only()) {
            ensure!(o.get(t).is_none(), "10: {entry} overrides global-only {t:?}");
        }
    }

    // 12. Notifications: at most 32 held.
    let notes = s.notifications();
    ensure!(notes.iter().count() <= 32, "12: {} notifications held", notes.iter().count());
    let now = s.clock().mono();
    let lit = s.bottom_lit();
    for (i, n) in notes.iter().enumerate() {
        ensure!(!notes.iter().skip(i + 1).any(|o| o.id == n.id), "12: notification {:?} held twice", n.id);
        let expires = notes.expires_at(n.id);
        ensure!(expires.is_none_or(|at| at > now), "12: notification {:?} past its time ({expires:?} at {now})", n.id);
        ensure!(lit || expires.is_none(), "12: notification {:?}'s time runs while the bottom screen is dark", n.id);
    }
    let (_, _, was_held) = before;
    let mut closed = Vec::new();
    for (k, e) in effects.iter().enumerate() {
        match e {
            Effect::NotificationClosed { id, .. } => {
                let id = NotificationId::Bus(*id);
                ensure!(was_held.iter().any(|(h, _)| *h == id), "12: {id:?} closed, not held");
                ensure!(!closed.contains(&id), "12: {id:?} closed twice");
                ensure!(notes.get(id).is_none(), "12: {id:?} closed and still held");
                closed.push(id);
            }
            Effect::ActionInvoked { id, .. } => {
                let id = NotificationId::Bus(*id);
                ensure!(was_held.contains(&(id, true)), "12: an action of {id:?}, which had none");
                let next = effects.get(k + 1);
                ensure!(
                    matches!(next, Some(Effect::NotificationClosed { id: c, .. }) if NotificationId::Bus(*c) == id),
                    "12: {id:?}'s action not followed by its close"
                );
            }
            _ => {}
        }
    }

    // 11. The effect stream.
    let (was_running, was_launching, _) = before;
    let mut launched = Vec::new();
    let mut recorded = Vec::new();
    for e in effects {
        match e {
            Effect::Freeze { slice, frozen } => {
                let last = sent.frozen.insert(slice.clone(), *frozen);
                if !sent.freezer_restarted {
                    ensure!(last != Some(*frozen), "11: slice {slice} frozen {frozen} twice");
                    ensure!(last.is_some() || *frozen, "11: slice {slice} thawed, never frozen");
                }
            }
            // A program found and moved into a scope of ours runs on: one ended in the settle that found
            // it would be found, and moved, again at the next.
            Effect::Adopt { unit, .. } => {
                ensure!(s.session().running_entries().iter().any(|r| r.key == unit.key), "11: {} adopted, and not running", unit.key);
            }
            Effect::EndRun { key, force: false } => {
                ensure!(!sent.ended.contains(key), "11: {key} ended twice for one quit");
                sent.ended.push(key.clone());
            }
            Effect::RecordPlay { entry, .. } => {
                ensure!(!recorded.contains(entry), "11: two plays of {entry} at once");
                ensure!(was_running.contains(entry), "11: a play of {entry}, which didn't run");
                recorded.push(entry.clone());
            }
            Effect::Launch { entry, unit, launch, .. } => {
                // One given up in this event (see LAUNCH_WAIT) may be launched again in it; a launcher's
                // entry may be launched to be handed a game while it launches (see invariant 4).
                let now = s.clock().mono();
                let waiting = !hands_over(launch) && was_launching.iter().any(|(e, at)| e == entry && now < at + crate::session::running::LAUNCH_WAIT);
                ensure!(!waiting && !launched.contains(entry), "11: {entry} launched while launching");
                launched.push(entry.clone());
                sent.ended.retain(|k| *k != unit.key);
            }
            _ => {}
        }
    }
    // A slice with no unit listed is gone; one started again starts thawed.
    let keys: Vec<String> = s.session().units().iter().map(LaunchUnit::slice).collect();
    sent.frozen.retain(|slice, _| keys.contains(slice));
    // Each slice of ours is frozen, as last sent, exactly while its entry is paused.
    for r in s.session().running_entries().iter().filter(|r| r.origin == crate::session::running::Origin::Ours) {
        let frozen = sent.frozen.get(&LaunchUnit::slice_of(&r.key)).copied().unwrap_or(false);
        ensure!(frozen == s.session().paused(&r.id), "11: {} frozen {frozen} as sent, paused {}", r.id, s.session().paused(&r.id));
    }
    Ok(())
}

/// Runs `events` events from `seed`. Returns a description of the first invariant broken.
fn run(seed: u64, events: usize) -> Result<(), String> {
    let mut rng = Rng(seed);
    // As on the device, the library comes after the start, now and then; otherwise it is there from the
    // start, so that the runs aren't spent on an empty Library.
    let unread = rng.one_in(4);
    let first_start = rng.one_in(3);
    // The account is read soon after the start, as at a start on the device, but now and then only by
    // the readings drawn later, which hold programs meanwhile.
    let account_late = rng.one_in(5);
    let init = Init {
        library: (!unread).then(library),
        keymaps: crate::keymap::Keymaps::initial(),
        lights: crate::lights::LightSets::initial(),
        device_session: true,
        first_start,
        ..Init::default()
    };
    let mut s = State::new(init);
    // As the outside starts: the settings in force applied, the screens on at their own rate (0), the
    // status watched, and the pad with no keymap or route.
    let mut sent = Sent { apply: Some((s.session().program().cloned(), s.in_force())), status: true, outputs: (true, true), refresh: 0, ..Sent::default() };
    let mut world = World::new();
    let mut clock = 1000;
    let mut history: Vec<String> = Vec::new();
    let mut effects = Vec::new();
    for i in 0..events {
        let event = match i {
            0 => Event::Tick { unix_secs: 1_800_000_000 + clock, mono_secs: clock },
            1 => Event::Start,
            2 => Event::Units(Vec::new()),
            3 if unread => Event::Library(Box::new(library())),
            4 if !account_late => {
                let password = !(first_start && rng.one_in(2));
                Event::Reading(Reading::Account(crate::setup::account::Account::Read { password, ssh: false }))
            }
            _ => draw(&mut rng, &s, &mut world, &mut clock),
        };
        // A quit asked for may end its entry again.
        match &event {
            Event::Entry(id, EntryAct::Quit) => {
                if let Some(r) = s.session().running(id) {
                    sent.ended.retain(|k| *k != r.key);
                }
            }
            Event::HardwareKey(HardwareKey::Quit)
            | Event::Pointer(PointerEvent::Activate(Id::Dock(DockId::Quit)) | PointerEvent::LongPress(Id::Dock(DockId::Quit))) => sent.ended.clear(),
            _ => {}
        }
        let before = (
            s.session().running_entries().iter().map(|r| r.id.clone()).collect(),
            s.session().launching().iter().map(|l| (l.entry.clone(), l.at)).collect(),
            s.notifications().iter().map(|n| (n.id, n.action.is_some())).collect(),
        );
        history.push(match &event {
            Event::Library(_) => format!("{i}: Library (the same)"),
            e => format!("{i}: {e:?}"),
        });
        if history.len() > 20 {
            history.remove(0);
        }
        // Invariant 15's facts, from before the event.
        let key = match &event {
            Event::PowerKey(crate::power_key::PowerKeyEvent::Pressed) => {
                world.key_dark = Some(s.idle().stage() >= Stage::Off || s.idle().turned_off());
                None
            }
            Event::PowerKey(crate::power_key::PowerKeyEvent::Released { held }) => Some((world.key_dark.take(), *held)),
            Event::Resumed => {
                world.woke_at = Some(clock);
                None
            }
            _ => None,
        };
        effects.clear();
        sent.freezer_restarted = matches!(event, Event::Restarted(crate::Thread::Freezer));
        let was_closing = matches!(s.power_stage(), crate::power::PowerStage::Closing { .. });
        s.apply(event, &mut effects);
        // Restart or Shut down confirmed quits every program, as the dock's Quit does, through events of
        // its own that this loop doesn't see: each may end its entry again.
        if !was_closing && matches!(s.power_stage(), crate::power::PowerStage::Closing { .. }) {
            sent.ended.clear();
        }
        world.follow(&effects);
        // Settle reaches a fixed point: settling and syncing again changes nothing and sends nothing
        // (see [`settled_every`]).
        if i % settled_every(seed) == 0 {
            let settled = format!("{s:?}");
            let mut again = crate::out::Out::default();
            s.settle(&mut again);
            s.sync(&mut again);
            if !again.effects.is_empty() || !again.events.is_empty() || format!("{s:?}") != settled {
                let changed = first_difference(&settled, &format!("{s:?}"));
                return Err(format!(
                    "seed {seed}, event {i}: settling again sends {:?}, queues {:?}, changes {changed}\nlast events:\n{}",
                    again.effects,
                    again.events,
                    history.join("\n")
                ));
            }
        }
        // 15. A power key release sleeps only after a press on lit screens, held under a second, not soon
        // after a wake.
        if let Some((dark, held)) = key
            && effects.contains(&Effect::Power(crate::power::PowerAct::Sleep))
            && (dark != Some(false) || held >= crate::power_key::HOLD || world.woke_at.is_some_and(|t| clock < t + crate::power_key::AFTER_RESUME))
        {
            return Err(format!("seed {seed}, event {i}: the power key slept (dark {dark:?}, held {held:?})\nlast events:\n{}", history.join("\n")));
        }
        if let Err(e) = check(&mut s, &mut sent, &world, &effects, &before, i >= 1) {
            return Err(format!("seed {seed}, event {i}: {e}\neffects: {effects:?}\nlast events:\n{}", history.join("\n")));
        }
    }
    Ok(())
}

/// How often a run checks that settle reached a fixed point, in events: after every event for one seed in
/// eight (fixed seed 4 among them, so that the routine check has one), and every 32nd for the rest, the
/// state's text being long to compare. `RANDOM_SETTLED_EVERY` sets it for all seeds.
fn settled_every(seed: u64) -> usize {
    var("RANDOM_SETTLED_EVERY").map_or(if seed % 8 == 4 { 1 } else { 32 }, |n| n.max(1) as usize)
}

/// Where two texts first differ, with some of each around it.
fn first_difference(a: &str, b: &str) -> String {
    let at = a.bytes().zip(b.bytes()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let around = |s: &str| s.get(at.saturating_sub(80)..(at + 120).min(s.len())).unwrap_or("").to_owned();
    format!("{:?} -> {:?}", around(a), around(b))
}

fn var(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|v| v.parse().ok())
}

/// The invariants hold after every event of seeded random sequences (see the module's doc).
#[test]
fn random_event_sequences_keep_the_invariants() {
    let events = var("RANDOM_EVENTS").map_or(EVENTS, |n| n as usize);
    let seeds: Vec<u64> = match (var("RANDOM_SEED"), var("RANDOM_SEEDS")) {
        (Some(seed), _) => vec![seed],
        (None, Some(n)) => (1..=n).collect(),
        (None, None) => SEEDS.to_vec(),
    };
    for seed in seeds {
        let result = run(seed, events);
        assert!(result.is_ok(), "{}", result.err().unwrap_or_default());
    }
}
