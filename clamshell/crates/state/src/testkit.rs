//! Shorthands for the tests.

pub use crate::session::windows::{Group, WindowFacts};
pub use crate::settings::Values;

use crate::out::Out;
use crate::*;

/// [`State::apply`] with a vector of its own for the effects, for tests.
pub trait Applied {
    /// Applies `event`, and returns the effects.
    fn applied(&mut self, event: Event) -> Vec<Effect>;
    /// Reports the windows as the compositor does, in one batch: the known windows not in `windows`
    /// close, the others open as given, and a known window's changed facts and title are reported.
    fn observed(&mut self, windows: Vec<WindowFacts>) -> Vec<Effect>;
}

impl Applied for State {
    fn observed(&mut self, windows: Vec<WindowFacts>) -> Vec<Effect> {
        let known = self.session().windows();
        let mut events: Vec<WindowEvent> = known.iter().filter(|w| !windows.iter().any(|n| n.id == w.id)).map(|w| WindowEvent::Closed(w.id)).collect();
        for window in windows {
            let Some(old) = known.iter().find(|w| w.id == window.id) else {
                events.push(WindowEvent::Opened(window));
                continue;
            };
            let title = (old.title != window.title).then(|| WindowEvent::Title { window: window.id, title: window.title.clone() });
            let facts = WindowFacts { title: old.title.clone(), ..window };
            if facts != old.facts {
                events.push(WindowEvent::Changed(facts));
            }
            events.extend(title);
        }
        self.applied(Event::WindowBatch(events))
    }
    fn applied(&mut self, event: Event) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.apply(event, &mut effects);
        effects
    }
}

/// Entry `id`'s launch starts, as systemd reports it: its unit is listed with the others. The unit is
/// the one the launch asked for, or else one of the entry's, as if an earlier ClamShell had started it.
pub fn start(s: &mut State, id: &str) -> Vec<Effect> {
    let key = s.entry(id).map_or_else(|| clamshell_library::key_of(id), |g| g.key.clone());
    let launch = s.session().launching().iter().find(|l| &*l.entry == id).map(|l| l.unit.clone());
    let mut units = s.session().units().to_vec();
    units.push(launch.unwrap_or(LaunchUnit { key, secs: s.clock().unix(), n: 99 }));
    s.applied(Event::Units(units))
}

/// Entry `id`'s waiting launch, its oldest, fails, as the launcher reports it.
pub fn launch_failed(s: &mut State, id: &str) -> Vec<Effect> {
    let unit = s.session().launching().iter().find(|l| &*l.entry == id).map(|l| l.unit.clone());
    let unit = unit.unwrap_or_else(|| LaunchUnit { key: clamshell_library::key_of(id), secs: 0, n: 0 });
    s.applied(Event::Launch(crate::LaunchEvent::LaunchFailed { entry: id.into(), unit }))
}

/// Entry `id`'s launches end, as systemd reports it: its units are no longer listed.
pub fn end(s: &mut State, id: &str) -> Vec<Effect> {
    let key = s.entry(id).map_or_else(|| clamshell_library::key_of(id), |g| g.key.clone());
    let units = s.session().units().iter().filter(|u| u.key != key.as_str()).cloned().collect();
    s.applied(Event::Units(units))
}

/// What a test state starts from: the demo library, and the account as on a desktop (no helper, so
/// programs run).
pub fn init() -> Init {
    Init { library: Some(clamshell_library::demo::library()), account: crate::setup::account::Account::NoHelper, ..Init::default() }
}

/// A test state that is up, as after the UI's Start, with its watches in force.
pub fn state() -> State {
    started(init())
}

/// A test state with this library.
pub fn state_with(library: Library) -> State {
    started(Init { library: Some(library), ..init() })
}

/// A test state from `init` that is up, as after the UI's Start, with its watches in force.
pub fn started(init: Init) -> State {
    let mut s = State::new(init);
    s.ui_up();
    s
}

/// A window as the compositor reports it, of no launch of ours.
pub fn win(id: i64, app_id: &str) -> WindowFacts {
    WindowFacts { id, app_id: app_id.into(), ..WindowFacts::default() }
}

/// A window of launch `unit`: in its unit, and so in its entry's group.
pub fn win_of(id: i64, app_id: &str, unit: &LaunchUnit) -> WindowFacts {
    WindowFacts { unit: Some(unit.service()), ..win(id, app_id) }
}

/// A launch of the entry with key `key`, which need not be in the library: its windows ([`win_of`]) are
/// in a group of that key.
pub fn launch_of(key: &str) -> LaunchUnit {
    LaunchUnit { key: key.into(), secs: 1, n: 0 }
}

/// The group of `unit`'s entry, which holds its windows.
pub fn group_of(unit: &LaunchUnit) -> Group {
    Group::entry(&unit.key)
}

/// A running entry's first window opens and its client asks to show it.
pub fn show_window(s: &mut State, entry: &str, id: i64) -> Vec<Effect> {
    let key = clamshell_library::key_of(entry);
    let unit = s.session().units().iter().find(|u| u.key == key).map(LaunchUnit::service);
    let mut fx = s.observed(vec![WindowFacts { unit, ..win(id, entry) }]);
    fx.extend(s.applied(WindowEvent::Activate(id).into()));
    fx
}

/// One of the user's terminals, not one of ours. Opened, it comes in front.
pub fn foot() -> WindowFacts {
    win(1001, "foot")
}

/// A game in the Library's list.
pub fn entry(id: &str) -> Id {
    Id::LibraryView(LibraryViewId::Entry(id.into()))
}

/// Taps `id` and returns the effects.
pub fn tap(s: &mut State, id: Id) -> Vec<Effect> {
    s.applied(PointerEvent::Activate(id).into())
}

pub fn long(s: &mut State, id: Id) -> Vec<Effect> {
    s.applied(PointerEvent::LongPress(id).into())
}

pub fn read(s: &mut State, reading: Reading) {
    s.applied(reading.into());
}

/// A status reading of the battery at half charge, discharging (`on_battery`) or on the charger and
/// charging. Without one, as on a desktop, the state counts as on the charger. Returns the effects.
pub fn on_battery(s: &mut State, on_battery: bool) -> Vec<Effect> {
    s.applied(Reading::Status(crate::Status { battery: Some(50), charging: !on_battery, discharging: on_battery, ..crate::Status::default() }).into())
}

/// The notice shown, if one is.
pub fn notice(s: &State) -> Option<crate::bottom::notice::NoticeKind> {
    s.bottom().notice().map(|n| n.what.clone())
}

/// Launches `entry` from the Library and has it start. Returns its unit.
pub fn launch(s: &mut State, id: &str) -> LaunchUnit {
    // Select it if it isn't selected, then play it. The launch is in the effects of one of the two taps.
    let mut fx = tap(s, entry(id));
    fx.extend(tap(s, entry(id)));
    let unit = fx.iter().find_map(|e| match e {
        Effect::Launch { unit, .. } => Some(unit.clone()),
        _ => None,
    });
    crate::testkit::start(s, id);
    unit.unwrap()
}

/// Quit on entry `id`, as from its dock menu, with what it does.
pub fn quit(s: &mut State, id: &str) -> Vec<Effect> {
    s.applied(Event::Entry(id.into(), EntryAct::Quit))
}

/// Force kill on entry `id`, with what it does.
pub fn force_kill(s: &mut State, id: &str) -> Vec<Effect> {
    s.applied(Event::Entry(id.into(), EntryAct::ForceKill))
}

/// Launches entry `id` again, as the dock's Open another does, with what that does at once.
/// The sound commands among `fx`, without their numbers.
pub fn sounds(fx: &[Effect]) -> Vec<crate::Sound> {
    fx.iter().filter_map(|e| if let Effect::Sound { sound, .. } = e { Some(sound.clone()) } else { None }).collect()
}

/// Whether window `w` would come in front as it opens (see `Session::opening_focus`).
pub fn opening_focus(s: &State, w: &crate::session::windows::WindowFacts) -> bool {
    s.session().opening_focus(w, s.library_view().library())
}

pub fn launch_now(s: &mut State, id: &str) -> Vec<Effect> {
    let mut out = crate::out::Out::default();
    s.launch(id.into(), None, crate::session::running::Start::Front, &mut out);
    out.effects
}

/// Shows running entry `id`, as a tap on its dock tile does, with what that does.
pub fn show(s: &mut State, id: &str) -> Vec<Effect> {
    s.applied(Event::Entry(id.into(), EntryAct::Show))
}

/// Setting up tests: what the tests reach in State past its events.
impl State {
    /// Marks the UI up, as Start does, with what the outside would be sent for it dropped.
    pub(crate) fn ui_up(&mut self) {
        self.ui_up = true;
        self.sync(&mut Out::default());
    }

    /// Takes what a fresh state sends at its first event (the pad's keymap and route) as sent, for tests
    /// that count a fresh state's effects.
    pub(crate) fn sent_at_start(&mut self) {
        self.sync(&mut Out::default());
    }

    /// Handles `event` without the steps that follow it, and returns the effects it pushed.
    pub(crate) fn handle(&mut self, event: Event) -> Vec<Effect> {
        let mut out = Out::default();
        self.apply_event(event, &mut out);
        out.effects
    }

    /// Handles `events` as if a rule had queued them, without the steps that follow, and returns the
    /// effects.
    pub(crate) fn handle_as_queued(&mut self, events: Vec<Event>) -> Vec<Effect> {
        let mut out = Out { effects: Vec::new(), events, log: Vec::new() };
        self.handle_queued(0, &mut out);
        out.effects
    }

    pub(crate) fn settings_mut(&mut self) -> &mut crate::settings::Settings {
        self.prefs.settings_mut()
    }

    /// Has `running` run in unit `unit` (see [`Session::add_run`]).
    pub(crate) fn add_run(&mut self, running: crate::Running, unit: crate::LaunchUnit) {
        self.session.add_run(running, unit);
    }

    pub(crate) fn editor_mut(&mut self) -> Option<&mut crate::Editor> {
        self.bottom.editor_mut()
    }
}

/// Whether the Library is in front: no window, and the Library rather than another app.
pub fn on_library(s: &State) -> bool {
    matches!(s.top(), crate::Top::App { app: clamshell_library::BuiltinApp::Library, .. })
}
