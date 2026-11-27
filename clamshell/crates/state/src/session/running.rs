//! Running entries: what was launched from the Library or the dock, games and apps alike. Each launch is a unit
//! of its own in the entry's slice, with its windows in the entry's group (see [`LaunchUnit`]). An entry
//! may run more than once; another launch is another unit and another tab.
//!
//! Some entries run in another program's processes, not in a unit of ours, and are known by a mark of
//! their windows ([`Library::mark_of`]): the game a launcher marks their process with (see [`super::launchers`]),
//! as Steam, Heroic and Lutris do, or their app id. These are launchers' games (Steam's in Steam's scope)
//! and the entries of a runner that hands its apps over, such as Waydroid's, whose app id is their desktop
//! file's name and which run in the Waydroid session. Their windows are put in their entry's group as they
//! open. A window that opens while the entry doesn't run, such as a game started in Steam or an app opened by another app, starts the entry.
//! Such an entry runs once, so another launch shows it instead. It runs on by its windows after its launch
//! ends, until the last one closes.
//!
//! A file opened from the Files tab, a browsed entry, may have a launch that hands it to a program not
//! ours and ends, as with `xdg-open` to an app's own instance or with D-Bus activation. It runs on by its
//! windows too: a new window of no launch of ours that appears within [`HANDOFF`] is moved to its
//! group, and the file has ended when that window has closed, or when none came.
//!
//! In the Library, activating a running entry shows it, and activating a stopped one starts it. Quit asks an
//! entry's windows to close and, once none is left and it still runs, ends it. That stops its slice, or for
//! a Steam game the processes under Steam's launcher for it, and runs its runner's `stop` command. Force
//! kill ends it at once. What is in front, whether the Library, a running entry or another window, decides where
//! the pad goes, what Home does and what the settings page edits.

use crate::Compositor;
use std::sync::Arc;

use clamshell_library::{Launch, ids};

use crate::bottom::notice::{NoticeKind, NoticeSlot};
use crate::effect::Effect;
use crate::out::{LogLevel, Out};
use crate::session::found::window_entry;
use crate::session::intent::FrontIntent;
use crate::session::launch_unit::LaunchUnit;
use crate::session::launchers;
use crate::session::tray::{TrayItem, tray_entry};
use crate::session::windows::WindowCommand;
use crate::session::windows::{Group, Window, WindowFacts};
use crate::settings::Settings;
use crate::{Clock, Entry, Library, Session};

/// How a running entry runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// By its launches. The launcher thread says when each has ended.
    Ours,
    /// A program not started by ClamShell, found by its tray icon (see [`crate::session::tray`]) or by a
    /// window of it (see [`crate::session::found`]). It runs while the icon is there or a window of it is
    /// open, until it is moved into a scope of ours, after which it runs as [`Origin::Ours`].
    ///
    /// `pid` is its own process, the tray icon's or its window's; windows of that process, or of a process
    /// it started, are the entry's. It is none if the program runs in another program's process.
    Found { pid: Option<u32> },
    /// By its windows, since `since` (monotonic seconds, as in [`crate::Event::Tick`]). It was started by
    /// another program, or its launches ended while it ran on in a program not ours, and then `since` is
    /// when it was launched. It runs until `until`: before it has had windows ([`Running::seen`]), the
    /// time given for the first to come; while it has windows, for good; once they are gone, a moment
    /// longer ([`super::REOPEN_SECS`]), since a program may close its only window and open another (as
    /// Waydroid's apps do as they start). Its play from `since` is recorded when it ends. Its windows are
    /// those with its app id, or, for a browsed file, a new window of no launch of ours, taken until
    /// `until`.
    Windows { since: u64, until: u64 },
}

/// How long a quit waits for the windows to close, in seconds, before it is given up.
pub(crate) const QUIT_WAIT: u64 = 10;

/// How long a launch that handed over waits for its window, in seconds.
pub(crate) const HANDOFF: u64 = 15;

/// How long a launcher's game waits for its window, in seconds, as the launcher may start, or update,
/// first (see [`super::launchers`]).
pub(crate) const LAUNCHER_WAIT: u64 = 120;

/// How long entry `g`'s launch, handed over, waits for its window: a launcher's game's [`LAUNCHER_WAIT`],
/// another's [`HANDOFF`].
fn window_wait(g: Option<&Entry>) -> u64 {
    if g.and_then(launchers::launcher_of).is_some() { LAUNCHER_WAIT } else { HANDOFF }
}

/// An entry that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub id: Arc<str>,
    /// Its key, which names its group and its launches' units and slice.
    pub key: String,
    pub origin: Origin,
    /// What its windows are known by, if it runs in another program's processes (see [`Library::mark_of`]).
    pub mark: Option<Arc<str>>,
    /// When it first started, in monotonic seconds as in [`crate::Event::Tick`].
    pub start: u64,
    /// Whether a window of it has been there since it started, or since it went on by its windows, or,
    /// unless it runs by its windows, a tray icon of it. Until then it is starting.
    pub(crate) seen: bool,
    /// The key of the tray icon it was found by, if it was. It stays once the program is moved into a
    /// scope of ours, since the icon's process is known to be in that scope only once the tray is read
    /// again.
    pub(crate) tray: Option<Arc<str>>,
    /// Its entry as it was when it started. The dock shows it by this if it leaves the library while it
    /// runs, for example because its file was renamed or deleted.
    pub entry: Option<Box<crate::Entry>>,
    /// The resolution the compositor told it its screen has, when it connected (see
    /// [`crate::Reading::Told`]); a change of the setting applies the next time it starts.
    pub told: Option<crate::settings::Resolution>,
    /// For a program found by its window or tray icon, its own process, kept once it is moved into a scope
    /// of ours: a window of it, or of a process it started, is its, whatever unit its client was
    /// identified in (see [`Running::fathered`]).
    pub(crate) process: Option<u32>,
    /// The launch of its launcher's entry that was started for it, once listed: Steam started for a Steam
    /// game, named with the game's launch's time and counter (see [`Session::launcher_first`]). If that
    /// unit is gone before the entry has shown a window, the game won't come (see
    /// [`Session::follow_launchers_started`]).
    pub(crate) launcher: Option<LaunchUnit>,
}

impl Running {
    /// `entry` running as `origin` since `start`, with no launch followed and no window seen yet.
    pub(crate) fn of(entry: &Entry, origin: Origin, start: u64) -> Running {
        let (id, key) = (entry.id.clone(), entry.key.clone());
        Running { id, key, origin, mark: None, start, seen: false, tray: None, entry: Some(Box::new(entry.clone())), told: None, process: None, launcher: None }
    }

    /// Its own process, if it was found and has one (see [`Origin::Found`]).
    pub fn pid(&self) -> Option<u32> {
        match self.origin {
            Origin::Found { pid, .. } => pid,
            _ => None,
        }
    }

    /// The icon's key, if it was found by a tray icon.
    pub fn tray(&self) -> Option<&Arc<str>> {
        self.tray.as_ref()
    }

    pub fn found(&self) -> bool {
        matches!(self.origin, Origin::Found { .. })
    }

    /// Whether `w` is one of its windows by its mark.
    pub fn owns(&self, w: &WindowFacts) -> bool {
        self.mark.as_deref().is_some_and(|mark| w.marked(mark))
    }

    /// Whether `w` is one of its windows by its process: its own process, or one that process started.
    pub(crate) fn fathered(&self, w: &WindowFacts) -> bool {
        self.process.is_some_and(|pid| w.pids.contains(&pid))
    }

    /// Whether its windows are found other than by its unit, by mark or by process, and so are moved
    /// to its group wherever they open.
    pub fn outside(&self) -> bool {
        self.mark.is_some() || self.pid().is_some()
    }

    /// Its group, which holds its windows.
    pub fn group(&self) -> Group {
        Group::entry(&self.key)
    }
}

/// A launch asked for and not started yet. The launcher thread says when it has started, or that it
/// couldn't; without an answer by [`LAUNCH_WAIT`] it is given up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launching {
    pub entry: Arc<str>,
    pub unit: LaunchUnit,
    /// What its windows are known by, if it runs in another program's processes (see [`Library::mark_of`]).
    pub mark: Option<Arc<str>>,
    /// When it was asked for, in monotonic seconds.
    pub at: u64,
    /// The resolution its process was told as it connected, before its unit was listed (see
    /// [`Running::told`]).
    pub told: Option<crate::settings::Resolution>,
}

/// How long a launch waits for an answer from the launcher, its unit or its failure, in seconds, before
/// it is given up as not started.
pub(crate) const LAUNCH_WAIT: u64 = 30;

/// A play that ended: the entry and when it started, in monotonic seconds. State records it in the Library.
pub(crate) type Play = (Arc<str>, u64);

impl Session {
    /// Runs after systemd's list of our units changed, and after any event. A launch with no answer by
    /// [`LAUNCH_WAIT`] is given up, with a notice that it didn't start. An entry with units listed that
    /// isn't known to run, because an earlier ClamShell started it, runs from when its first unit
    /// started, by the time in the unit's name. One the library doesn't have, because the earlier
    /// ClamShell found it, runs as found again by its windows or tray icon ([`found_in_scope`]). An entry
    /// found by its tray icon whose process is now in a scope of ours runs as a launch. Then the entries
    /// whose launches have ended are handled (see [`Session::follow_ours`]). Returns whether a launch of
    /// ours started, which may let a second screen tapped awake go dark again.
    pub(crate) fn follow_units(&mut self, clock: &Clock, library: &Library, notice: &mut NoticeSlot, plays: &mut Vec<Play>, out: &mut Out) -> bool {
        let (now, unix) = (clock.mono(), clock.unix());
        // The entries of launches whose unit is there run as launches of ours, including one that was
        // handed over to its windows and launched again. (Taken one at a time, so that nothing is
        // allocated while launches wait.)
        let mut any_started = false;
        while let Some(i) = self.launching.iter().position(|l| self.units.contains(&l.unit)) {
            let l = self.launching.remove(i);
            any_started = true;
            match self.running.iter_mut().find(|r| r.id == l.entry) {
                Some(r) => r.origin = Origin::Ours,
                None => {
                    // An entry gone from the library meanwhile is known by its id alone.
                    let known = library.entry(&l.entry).cloned();
                    let entry = known.clone().unwrap_or_else(|| Entry::new(&l.entry, &l.entry));
                    let r = Running { mark: l.mark, told: l.told, ..Running::of(&entry, Origin::Ours, now) };
                    self.running.push(Running { entry: r.entry.filter(|_| known.is_some()), ..r });
                }
            }
        }
        // A launch the launcher never answered is given up, so that it can be launched again.
        while let Some(i) = self.launching.iter().position(|l| now >= l.at + LAUNCH_WAIT) {
            let l = self.launching.remove(i);
            if self.front_launch.as_ref().is_some_and(|f| f.unit() == Some(&l.unit)) {
                self.front_launch = None;
            }
            let title = library.entry(&l.entry).map_or_else(|| l.entry.to_string(), |g| g.title.clone());
            out.log(LogLevel::Warn, format!("{}: no answer from the launcher in {LAUNCH_WAIT} s: given up", l.entry));
            notice.show(NoticeKind::NotStarted(title), now);
        }
        self.follow_adopted();
        let units = &self.units;
        for unit in units {
            let key = unit.key.as_str();
            // A launch of the entry waiting doesn't hold it off: this unit is another launch's, such as
            // one given up that started late, and the entry runs.
            if self.running.iter().any(|r| r.key == key) {
                continue;
            }
            let first = units.iter().filter_map(|u| match u {
                LaunchUnit { key: k, secs, .. } if k == key => Some(*secs),
                _ => None,
            });
            // Its units are named by the wall clock.
            let start = first.min().map_or(now, |secs| now.saturating_sub(unix.saturating_sub(secs)));
            if let Some(g) = library.entry_by_key(key) {
                self.running.push(Running { mark: library.mark_of(g), ..Running::of(g, Origin::Ours, start) });
                continue;
            }
            // A program an earlier ClamShell found and moved into a scope of ours, or a file it opened,
            // runs as found by its scope, once a window or tray icon of it says what it is.
            let Some(g) = found_in_scope(key, &self.windows, &self.tray, library).filter(|g| !self.running.iter().any(|r| r.id == g.id)) else {
                continue;
            };
            self.running.push(Running::of(&g, Origin::Ours, start));
        }
        self.follow_launchers_started(now, library, notice, out);
        self.follow_ours(clock.mono(), library, notice, plays, out);
        any_started
    }

    /// Follows the launchers started for a game that is starting (see [`Running::launcher`]). Once such a
    /// launcher's unit is listed it is noted. Once it is gone while the game has shown no window, because
    /// it was killed, failed or exited, the game won't start: it is force killed, which ends its launch's
    /// unit (a Steam game's follower), and it ends with that (see [`Session::follow_ours`]). A notice says
    /// it didn't start, unless it is already quitting.
    fn follow_launchers_started(&mut self, now: u64, library: &Library, notice: &mut NoticeSlot, out: &mut Out) {
        let units = &self.units;
        for r in self.running.iter_mut().filter(|r| !r.seen && r.launcher.is_none()) {
            let Some(launcher) = r.entry.as_deref().and_then(launchers::launcher_of).and_then(|l| l.entry(library)) else {
                continue;
            };
            let of_r = |u: &LaunchUnit| units.iter().any(|o| o.key == r.key && (o.secs, o.n) == (u.secs, u.n));
            r.launcher = units.iter().find(|u| u.key == launcher.key && of_r(u)).cloned();
        }
        while let Some(r) = self.running.iter_mut().find(|r| !r.seen && r.launcher.as_ref().is_some_and(|u| !self.units.contains(u))) {
            let Some(unit) = r.launcher.take() else { break };
            let id = r.id.clone();
            let title = r.entry.as_ref().map_or_else(|| id.to_string(), |g| g.title.clone());
            if !self.is_quitting(&id, now) {
                out.log(LogLevel::Warn, format!("{id}: {}, started for it, ended before it started: given up", unit.name()));
                notice.show(NoticeKind::NotStarted(title), now);
            }
            self.force_kill(&id, now, library, out);
        }
    }

    /// Our launches' entries run while systemd lists a unit of theirs. A Steam game's unit holds its
    /// follower between Steam's setup and the game, and an entry started by an earlier ClamShell has its
    /// units listed too. Once there are none, an entry known by its app id whose windows are open or may
    /// still come, or a browsed file's entry soon after it started, runs on by its windows (see
    /// [`Origin::Windows`]). The rest have ended, and their plays are added to `plays`.
    fn follow_ours(&mut self, now: u64, library: &Library, notice: &mut NoticeSlot, plays: &mut Vec<Play>, out: &mut Out) {
        let mut ended = Vec::new();
        let mut handed = Vec::new();
        let mut unstarted = Vec::new();
        for r in self.running.iter().filter(|r| r.origin == Origin::Ours) {
            if self.has_units(&r.key) {
                continue;
            }
            let has = self.windows_of(&r.id).next().is_some();
            let wait = window_wait(r.entry.as_deref());
            let soon = now.saturating_sub(r.start) <= wait;
            let browsed = library.entry(&r.id).is_some_and(|g| g.browsed.is_some());
            // One quit or force killed before it showed a window has ended: no window of it is waited for.
            let quit = !r.seen && !has && self.is_quitting(&r.id, now);
            // Its play goes on from its launch's start. One whose windows came and went has ended with them.
            if quit {
                out.log(LogLevel::Info, format!("{}: ended before it started, as asked", r.id));
                ended.push((r.id.clone(), r.start));
            } else if r.mark.is_some() && (has || (soon && !r.seen)) {
                handed.push((r.id.clone(), Origin::Windows { since: r.start, until: r.start + wait }, has));
            } else if browsed && soon {
                handed.push((r.id.clone(), Origin::Windows { since: r.start, until: r.start + HANDOFF }, has));
            } else {
                ended.push((r.id.clone(), r.start));
                // It ended without ever having a window and without being quit, so it didn't start, as
                // with a Steam game that never came.
                if !r.seen && !self.is_quitting(&r.id, now) {
                    out.log(LogLevel::Warn, format!("{}: ended without a window: didn't start (journalctl --user -u its launch)", r.id));
                    unstarted.push(r.entry.as_ref().map_or_else(|| r.id.to_string(), |g| g.title.clone()));
                }
            }
        }
        for title in unstarted {
            notice.show(NoticeKind::NotStarted(title), now);
        }
        for (id, origin, has) in handed {
            if let Some(r) = self.running.iter_mut().find(|r| r.id == id) {
                r.origin = origin;
                r.seen = has;
            }
        }
        self.running.retain(|r| !ended.iter().any(|(id, _)| *id == r.id));
        plays.extend(ended);
    }

    /// A launch that never started, its unit gone before it was seen. A browsed file's launch, or one
    /// known by its app id, waits for its window (see [`Origin::Windows`]). A failure of no launch waiting
    /// is a late answer to one already given up ([`LAUNCH_WAIT`]), which said so then, and is ignored: a
    /// newer launch of the same entry waits on.
    pub(crate) fn launch_failed(&mut self, entry: Arc<str>, unit: &LaunchUnit, library: &Library, clock: &Clock, notice: &mut NoticeSlot, out: &mut Out) {
        let Some(i) = self.launching.iter().position(|l| l.entry == entry && l.unit == *unit) else {
            return;
        };
        let mark = self.launching.remove(i).mark;
        let Some(known) = library.entry(&entry).filter(|g| g.browsed.is_some() || mark.is_some()) else {
            // There is nothing to wait for, so it didn't start, and a notice says so, also for another
            // launch of an entry that runs (Open another).
            let title = library.entry(&entry).map_or_else(|| entry.to_string(), |g| g.title.clone());
            out.log(LogLevel::Warn, format!("{entry}: its launch didn't start"));
            notice.show(NoticeKind::NotStarted(title), clock.mono());
            return;
        };
        if self.running(&entry).is_none() {
            let now = clock.mono();
            let origin = Origin::Windows { since: now, until: now + HANDOFF };
            self.running.push(Running { mark, ..Running::of(known, origin, now) });
        }
    }

    /// Starts entries that were started elsewhere, found by their windows' app ids. A window's app id says
    /// whose it is before its unit does, since a game Steam started is in Steam's scope. A Steam game is
    /// to be launched, and the launcher finds it running: its id is added to `steam`. The rest run by
    /// their windows, and the last is shown. Returns whether one of those runs now, which may let a second
    /// screen tapped awake go dark again.
    pub(crate) fn start_by_app_id(&mut self, clock: &Clock, library: &Library, steam: &mut Vec<Arc<str>>) -> bool {
        let now = clock.mono();
        let mut new: Vec<&Entry> = Vec::new();
        // Order: by the window's owner as the steps after this one see it (`running_of`), not by any
        // entry's mark: a program found by another window, whose mark a game's window in Steam's unit
        // carries, doesn't keep it, and ends once its own window closes; the game is taken here, not a
        // settle later.
        for w in self.windows.iter().filter(|w| !self.running_of(w).is_some_and(|r| r.owns(w))) {
            let Some(g) = library.entry_by_mark(&w.app_id, w.game.as_deref()) else {
                continue;
            };
            if !self.launching.iter().any(|l| l.entry == g.id) && !new.iter().any(|n| n.id == g.id) {
                new.push(g);
            }
        }
        let (steam_games, new): (Vec<&Entry>, Vec<&Entry>) = new.into_iter().partition(|g| matches!(g.launch, Launch::Steam { .. }));
        steam.extend(steam_games.into_iter().map(|g| g.id.clone()));
        let new: Vec<Running> = new
            .into_iter()
            .map(|g| Running { mark: library.mark_of(g), seen: true, ..Running::of(g, Origin::Windows { since: now, until: now }, now) })
            .collect();
        let Some(r) = new.last() else {
            return false;
        };
        self.set_front_launch(FrontIntent::entry(&r.key, now + HANDOFF));
        self.running.extend(new);
        true
    }

    /// An entry found by a window or tray icon runs as ours once a unit of its key is listed: its windows are
    /// then its unit's, not every window of that app id or process, which would tie another instance of
    /// the program, started later, to it. Run as units are followed, and as entries are found, whose unit
    /// may be listed already (left by an earlier adoption of the same key).
    pub(crate) fn follow_adopted(&mut self) {
        let units = &self.units;
        for r in self.running.iter_mut().filter(|r| r.found()) {
            if units.iter().any(|u| u.key == r.key.as_str()) {
                r.origin = Origin::Ours;
                r.mark = None;
            }
        }
    }

    /// Runs after every event, after the entries started by their windows' app ids
    /// ([`Session::start_by_app_id`]).
    ///
    /// - A new window of no launch of ours is claimed by the latest browsed file waiting for one, shown.
    /// - An entry running by its windows that had windows and has none, or that waited in vain, has ended.
    ///   Its play is added to `plays`.
    /// - A main window that still belongs to no entry makes its program an entry found by it (see
    ///   [`crate::session::found`]).
    /// - A new window that still belongs to no entry is claimed by the program in front.
    /// - Every window is placed in its group (see [`Session::place_windows`]).
    ///
    /// Who owns a window is worked out from facts and claims alone (see [`Session::running_of`]). The steps'
    /// order matters, each acting on what the ones before settled:
    ///
    /// - The file's claim first: a window a file was handed to is the file's, not found as a program of
    ///   its own.
    /// - Ending before finding: finding passes over a program whose entry runs, so one whose entry just
    ///   ended is found again in this pass, rather than the next.
    /// - Finding before the claim for the program in front: a new program's window isn't taken for what is
    ///   in front.
    /// - Placing last: the groups, read between passes, follow the claims made above.
    pub(crate) fn follow_windows(&mut self, clock: &Clock, library: &Library, plays: &mut Vec<Play>, out: &mut Out) {
        self.claim_file_windows(clock.mono());
        self.end_windowless(clock.mono(), plays, out);
        self.follow_found_windows(clock, library, out);
        self.claim_unowned(library);
        self.place_windows(library);
    }

    /// Gives the windows of no launch of ours and no program, opened since the latest browsed file waiting
    /// for one began, to that file's entry, as a claim. A claimed window is the entry's by
    /// [`Session::running_of`], so the steps after see it as such.
    fn claim_file_windows(&mut self, now: u64) {
        let waiting = self
            .running
            .iter()
            .filter(|r| r.mark.is_none() && !r.seen && matches!(r.origin, Origin::Windows { until, .. } if now <= until))
            .max_by_key(|r| r.start);
        let Some(r) = waiting else { return };
        let start = r.start;
        let stray = |s: &Session, w: &Window| w.claim.is_none() && w.opened >= start && !w.launched() && !s.below(w.id) && s.running_of(w).is_none();
        let ids: Vec<i64> = self.windows.iter().filter(|w| stray(self, w)).map(|w| w.id).collect();
        if ids.is_empty() {
            return;
        }
        let group = r.group();
        for w in self.windows.iter_mut().filter(|w| ids.contains(&w.id)) {
            w.claim = Some(group.clone());
        }
    }

    /// Claims the new main windows that still belong to no entry, after file handoffs and program discovery
    /// have had their chance, for the program that was in front before them: a service's dialog shows in
    /// its group. Only a window that came in front as it opened (see [`Session::opening_focus`]): not one
    /// below, nor one that opened while a launch waits, which may yet be the launch's or a file's. One of a
    /// launch still starting, or known by a library entry, is left alone, and with no program in front a
    /// window keeps its own group.
    fn claim_unowned(&mut self, library: &Library) {
        let opened = &self.opened;
        let ids: Vec<i64> = self
            .windows
            .iter()
            .filter(|w| opened.contains(&w.id) && w.parent.is_none() && w.claim.is_none() && self.home_of(w, library) == super::Home::Window(w.id))
            .map(|w| w.id)
            .collect();
        for id in ids {
            let shown = !self.below(id) && self.top == Some(self.root_of(id));
            let front = self.followed_front.as_ref().filter(|g| self.windows.iter().any(|w| w.id != id && w.group.as_ref() == Some(*g)));
            let Some(front) = front.filter(|_| shown).cloned() else { continue };
            if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                w.claim = Some(front);
            }
            // Placed before it comes in front, so that it is selected in the group it joined.
            self.place_windows(library);
            self.command(WindowCommand::FocusWindow(id));
        }
    }

    /// Marks entries seen once they have a window or a tray icon. Ends entries running by their windows, or
    /// found by a tray icon, once those are gone, and one running by its windows that was quit or force
    /// killed before its first came. A play by windows is added to `plays`.
    fn end_windowless(&mut self, now: u64, plays: &mut Vec<Play>, out: &mut Out) {
        // Which have windows is worked out before any is removed, since a window's entry is found among
        // all of them.
        let mut with = std::mem::take(&mut self.with_windows);
        with.clear();
        with.extend(self.running.iter().map(|r| (self.windows_of(&r.id).next().is_some(), self.tray_of(&r.id).is_some())));
        let (icons, units, quitting) = (&self.tray, &self.units, &self.quitting);
        let mut has_windows = with.iter();
        self.running.retain_mut(|r| {
            let (has, icon) = has_windows.next().copied().unwrap_or((false, false));
            // A program with a tray icon has started, window or not. One running by its windows is seen
            // by them alone, since it ends once they are gone.
            r.seen |= has || (icon && !matches!(r.origin, Origin::Windows { .. }));
            match r.origin {
                Origin::Found { .. } => r.tray.as_ref().is_some_and(|k| icons.iter().any(|t| t.key == *k)) || has,
                Origin::Windows { since, ref mut until } => {
                    // An entry with a unit listed has a launch of its own running.
                    let launched = units.iter().any(|u| u.key == r.key.as_str());
                    if r.seen {
                        *until = match (has, *until) {
                            (true, _) => u64::MAX,
                            (false, u64::MAX) => now + super::REOPEN_SECS,
                            (false, at) => at,
                        };
                    }
                    let quit = !r.seen && quitting.iter().any(|q| q.entry == r.id && q.going_on(now));
                    let runs = launched || has || (now <= *until && !quit);
                    if quit && !runs {
                        out.log(LogLevel::Info, format!("{}: ended before it started, as asked", r.id));
                    }
                    if !runs && r.seen {
                        plays.push((r.id.clone(), since));
                    }
                    runs
                }
                Origin::Ours => true,
            }
        });
        // (Emptied, its room kept: what it held was this pass's alone.)
        with.clear();
        self.with_windows = with;
    }

    /// The app whose window shows the running browsed file `id`. It is the app whose desktop file is named
    /// as the window's app id, ignoring case, such as `desktop:org.kde.kate` for `org.kde.kate`, or else
    /// the one whose program it is. This is for the file's picture only; the file runs as itself.
    pub fn app_showing<'a>(&self, id: &str, library: &'a Library) -> Option<&'a crate::Entry> {
        library.entry(id).filter(|g| g.browsed.is_some())?;
        let window = self.windows_of(id).next()?;
        let app = window.app_id.as_str();
        let entries = library.entries();
        let program = |g: &&crate::Entry| match &g.launch {
            Launch::Program { argv, .. } => argv.first().and_then(|p| p.rsplit('/').next()).is_some_and(|p| p.eq_ignore_ascii_case(app)),
            _ => false,
        };
        let named = |g: &&crate::Entry| ids::desktop_file(&g.id).is_some_and(|d| d.eq_ignore_ascii_case(app));
        entries.iter().find(named).or_else(|| entries.iter().filter(|g| ids::desktop_file(&g.id).is_some()).find(program))
    }

    /// Remembers the windows this pass saw and the group in front, for the next pass (see
    /// [`Session::claim_unowned`] and [`Session::follow_front`]).
    pub(crate) fn followed(&mut self) {
        self.opened.clear();
        let front = self.top_window().and_then(|w| w.group.as_ref());
        if self.followed_front.as_ref() != front {
            self.followed_front = front.cloned();
        }
    }
}

/// Recovers an old scope only from a window or tray identity whose canonical key matches it.
/// Changed app ids are presentation facts, not evidence that another entry owns this control slice.
fn found_in_scope(key: &str, windows: &[Window], tray: &[TrayItem], library: &Library) -> Option<Entry> {
    let in_scope = |unit: Option<&str>| unit.and_then(LaunchUnit::key_of) == Some(key);
    let window_matches = |w: &Window| {
        if let Some(entry) = library.entry_by_desktop(&w.app_id) {
            return entry.key == key;
        }
        if !w.app_id.is_empty() {
            clamshell_library::key_matches(format_args!("{}{}", ids::WINDOW, w.app_id), key)
        } else {
            w.pids.first().is_some_and(|pid| clamshell_library::key_matches(format_args!("{}{pid}", ids::WINDOW), key))
        }
    };
    let icon_matches = |t: &TrayItem| {
        if let Some(entry) = library.entry_by_desktop(&t.id) {
            return entry.key == key;
        }
        let name = if t.id.is_empty() { &*t.key } else { &t.id };
        clamshell_library::key_matches(format_args!("{}{name}", ids::TRAY), key)
    };
    tray.iter().find(|t| in_scope(t.unit.as_deref()) && icon_matches(t)).map(|t| tray_entry(library, t)).or_else(|| {
        windows.iter().find(|w| in_scope(w.unit.as_deref()) && window_matches(w)).map(|w| window_entry(library, w, w.pids.first().copied().unwrap_or_default()))
    })
}

/// A launch asked for: the entry, the command to run instead of its own, if any, and how it starts.
#[derive(Debug, Clone)]
pub(crate) struct LaunchRequest {
    pub(crate) entry: Arc<str>,
    pub(crate) command: Option<Launch>,
    pub(crate) start: Start,
}

/// How a launch starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Start {
    /// Its group is shown once its first window appears.
    Front,
    /// In the background, so that what was going to be shown still is.
    Background,
}

/// What came of a launch asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Launched {
    Yes,
    /// Nothing is to be done: a launch of it is starting, a tool was run, or there is no such entry.
    No,
    /// What State does in place of a launch.
    Instead(Instead),
}

/// What State does in place of a launch: show a built-in on the main screen, show a group open in the
/// Library, or show the entry, which runs already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Instead {
    App(clamshell_library::BuiltinApp),
    Group,
    Show,
    /// Sleep, Restart or Shut down, as on the Power tab (see [`crate::power`]).
    Power(crate::power::PowerAct),
}

impl Session {
    /// Shows running entry `id`: its group, if a window of it is there to see. If all its windows are
    /// on the bottom screen, it returns true, for the bottom screen to show them. Otherwise what
    /// is in front stays, and a notice says it has no window. It may run without one, not have shown one
    /// yet, or have lost its display, in which case its dock menu's Quit ends it. It never shows an empty
    /// screen.
    pub(crate) fn show(&mut self, id: &str, clock: &Clock, library: &Library, notice: &mut NoticeSlot, out: &mut Out) -> bool {
        let Some(r) = self.running(id) else { return false };
        if self.windows_of(&r.id).next().is_some() {
            let down = self.windows_of(&r.id).all(|w| self.below(w.id));
            let group = r.group();
            self.cancel_front_launch();
            // If it or its runner is paused, it is thawed first, so that it draws as it is shown.
            self.thaw(id, out);
            self.resume_runner_of(id, library, out);
            if !down {
                self.focus(&group);
            }
            return down;
        }
        let title = r.entry.as_ref().map_or_else(|| id.to_owned(), |g| g.title.clone());
        // With no window, the program is asked to show itself: by its tray icon, or, for a launcher
        // with a command for it, as Steam started silently for a game, by that command.
        if !self.activate_tray(id, clock, out) && !self.ask_to_show(id, clock, library, out) {
            notice.show(NoticeKind::NoWindow(title), clock.mono());
        }
        false
    }

    /// Asks running launcher entry `id` to show its window by its command for it
    /// ([`launchers::show_command`]), and waits for that window to come in front, as a tray icon's
    /// Activate does. Returns whether it was asked.
    fn ask_to_show(&mut self, id: &str, clock: &Clock, library: &Library, out: &mut Out) -> bool {
        let Some(argv) = launchers::show_command(library, id) else { return false };
        let Some(r) = self.running(id) else { return false };
        self.set_front_launch(FrontIntent::entry(&r.key, clock.mono() + super::front::REWAIT_SECS));
        out.log(LogLevel::Info, format!("{id} runs without a window: asked to show one"));
        out.effects.push(Effect::ShowLauncher(argv));
        true
    }

    /// The launcher games waiting for their launcher's launch that has now started or failed, added to
    /// `due` to be launched, each with how it starts. Those still waiting stay, in place: nothing is
    /// allocated while one waits.
    pub(crate) fn due_after_launchers(&mut self, due: &mut Vec<(Arc<str>, Start)>) {
        let launching = &self.launching;
        self.after_launcher.retain(|(game, launcher, start)| {
            let waits = launching.iter().any(|l| l.entry == *launcher);
            if !waits {
                due.push((game.clone(), *start));
            }
            waits
        });
    }

    /// Whether a launch of entry `id` was asked for and hasn't started.
    pub(crate) fn is_launching(&self, id: &str) -> bool {
        self.launching.iter().any(|l| &*l.entry == id)
    }

    /// Whether entry `id` is starting, as the Library shows it: its launch is asked for, or it runs with no
    /// window yet while one is waited for, a launch's in front or a launcher's game's. A launcher started
    /// for a game (Steam for a Steam game: see [`Running::launcher`]) is starting until that game has
    /// shown a window, even though the launcher shows none of its own.
    pub fn starting(&self, id: &str) -> bool {
        let waited = |r: &Running| !r.seen && (matches!(r.origin, Origin::Windows { .. }) || self.front_launch.as_ref().is_some_and(|f| f.key() == r.key));
        let for_game = |r: &Running| self.running.iter().any(|g| !g.seen && g.launcher.as_ref().is_some_and(|u| u.key == r.key));
        self.is_launching(id) || self.running(id).is_some_and(|r| waited(r) || for_game(r))
    }

    /// The name of the launcher entry `g` starts in (see [`launchers`]), if that launcher starts first: it
    /// doesn't run yet, or it was started for this launch and has shown no window or tray icon yet. One
    /// that ran before, with or without a window (Steam started `-silent` shows neither), doesn't. Nor
    /// does one the library has no entry for, as whether it runs isn't known.
    ///
    /// The launcher thread starts Steam for a game in a unit of Steam's entry named with the game's
    /// launch's time and counter (system `launch/steam.rs`), so a unit of the launcher's with the same
    /// time and counter as a launch of `g` says it was started for it.
    pub fn launcher_first(&self, g: &Entry, library: &Library) -> Option<&'static str> {
        let launcher = launchers::launcher_of(g)?;
        let Some(r) = self.running(&launcher.entry(library)?.id) else { return Some(launcher.name) };
        let of_g = |u: &LaunchUnit| self.launching.iter().map(|l| &l.unit).chain(&self.units).any(|o| o.key == g.key && (o.secs, o.n) == (u.secs, u.n));
        let started_for = self.units.iter().any(|u| u.key == r.key && of_g(u));
        (!r.seen && started_for).then_some(launcher.name)
    }

    /// Records a launch of `entry`, whose key is `key`, asked for now, and returns its unit. Started in
    /// front, its group is shown once its first window appears.
    fn begin_launch(&mut self, entry: Arc<str>, key: String, mark: Option<Arc<str>>, clock: &Clock, start: Start) -> LaunchUnit {
        let unit = LaunchUnit { key, secs: clock.unix(), n: self.next_unit() };
        self.launching.push(Launching { entry, unit: unit.clone(), mark, at: clock.mono(), told: None });
        if start == Start::Front {
            self.set_front_launch(FrontIntent::launch(unit.clone(), clock.mono()));
        }
        unit
    }

    /// Launches the entry `request` names, again in another tab if it runs, unless a launch of it is
    /// starting. It runs the request's command instead of its own if given, and a group can then be
    /// launched too.
    ///
    /// What isn't launched says what State does instead: the Device view and a group are shown, and so is
    /// an entry that runs in another program's processes, since Steam doesn't start a game twice and
    /// Android doesn't start an app twice.
    pub(crate) fn launch(&mut self, request: LaunchRequest, library: &Library, settings: &Settings, clock: &Clock, out: &mut Out) -> Launched {
        let LaunchRequest { entry, command, start } = request;
        match library.entry(&entry).map(|g| &g.launch) {
            Some(Launch::Tool(clamshell_library::Tool::Power(act))) => return Launched::Instead(Instead::Power(*act)),
            Some(Launch::Tool(tool)) => {
                out.effects.push(Effect::Tool(*tool));
                return Launched::No;
            }
            // ClamShell's own screens, on the main screen.
            Some(Launch::Builtin(b)) => return Launched::Instead(Instead::App(*b)),
            _ => {}
        }
        if command.is_none() && library.entry(&entry).is_some_and(Entry::is_group) {
            return Launched::Instead(Instead::Group);
        }
        if self.is_launching(&entry) {
            return Launched::No;
        }
        if self.running(&entry).is_some_and(|r| r.mark.is_some()) {
            return Launched::Instead(Instead::Show);
        }
        let Some(g) = library.entry(&entry) else {
            return Launched::No;
        };
        if command.is_none()
            && let Some((launcher, argv)) = launchers::headless(library, g)
        {
            // As for any entry, not while a launch of the launcher is starting: it would be launched twice.
            // The game waits for it, and is launched once it has started.
            if self.is_launching(&launcher.id) {
                if !self.after_launcher.iter().any(|(game, ..)| *game == entry) {
                    self.after_launcher.push((entry, launcher.id.clone(), start));
                }
                return Launched::Yes;
            }
            self.launch_in_launcher(g, (launcher, argv), library, settings, clock, start, out);
            return Launched::Yes;
        }
        let mark = library.mark_of(g).filter(|_| command.is_none());
        let (launch, key) = (command.unwrap_or_else(|| g.launch.clone()), g.key.clone());
        let runner = g.runner.as_ref().map(|r| &*r.key);
        let values = settings.of_in(&entry, runner.as_slice());
        let mut tile_env = Vec::new();
        settings.env_in(&entry, runner.as_slice(), &mut tile_env);
        // If its runner, and so its container, is paused, it is resumed first.
        self.resume_runner_of(&entry, library, out);
        let unit = self.begin_launch(entry.clone(), key, mark, clock, start);
        out.effects.push(Effect::Launch { entry, unit, settings: values, tile_env, launch });
        Launched::Yes
    }

    /// Launches launcher's game `g` as a launch of the launcher's entry `launcher`, running `argv`, which
    /// starts the launcher without its window if it doesn't run and hands it the game (see
    /// [`launchers::headless`]). The launch is the launcher's, in the background, with its settings; the
    /// game runs by its windows, known by the launcher's mark, waiting for the first for
    /// [`LAUNCHER_WAIT`], and is shown when it comes if `start` says so.
    #[allow(clippy::too_many_arguments)]
    fn launch_in_launcher(
        &mut self,
        g: &Entry,
        (launcher, argv): (&Entry, Vec<String>),
        library: &Library,
        settings: &Settings,
        clock: &Clock,
        start: Start,
        out: &mut Out,
    ) {
        let runner = launcher.runner.as_ref().map(|r| &*r.key);
        let values = settings.of_in(&launcher.id, runner.as_slice());
        let mut tile_env = Vec::new();
        settings.env_in(&launcher.id, runner.as_slice(), &mut tile_env);
        let unit = self.begin_launch(launcher.id.clone(), launcher.key.clone(), None, clock, Start::Background);
        let now = clock.mono();
        self.running.push(Running { mark: library.mark_of(g), ..Running::of(g, Origin::Windows { since: now, until: now + LAUNCHER_WAIT }, now) });
        if start == Start::Front {
            self.set_front_launch(FrontIntent::handed(&g.key, now, LAUNCHER_WAIT));
        }
        let launch = Launch::Program { argv, workdir: None };
        out.effects.push(Effect::Launch { entry: launcher.id.clone(), unit, settings: values, tile_env, launch });
    }

    /// Quit, at `now`: asks the entry's windows to close. Once none is left, it is ended if it still runs,
    /// or its runner's stop is run if it ended with them (see [`Session::follow_quitting`]). A window such
    /// as "save changes?" keeps it until it is answered, for up to [`QUIT_WAIT`].
    pub(crate) fn quit(&mut self, entry: &Arc<str>, now: u64, library: &Library, out: &mut Out) {
        // If it is paused, it is thawed so that it can answer its windows' closing.
        self.thaw(entry, out);
        let windows: Vec<i64> = self.windows_of(entry).map(|w| w.id).collect();
        let stop = self.stop_of(entry, library);
        self.quitting.retain(|q| q.entry != *entry);
        self.quitting.push(crate::session::Quitting { entry: entry.clone(), ended: false, stop, asked: now });
        if !windows.is_empty() {
            out.effects.push(Effect::Compositor(Compositor::Close(windows)));
        }
        self.follow_quitting(now, library, out);
    }

    /// Force kill: ends the entry at once. It is kept as quitting, already ended, until it no longer runs,
    /// so that nothing quits it again meanwhile (its windows gone, Quits when closed would).
    pub(crate) fn force_kill(&mut self, entry: &Arc<str>, now: u64, library: &Library, out: &mut Out) {
        self.quitting.retain(|q| q.entry != *entry);
        self.thaw(entry, out);
        if self.end(entry, true, library, out) {
            self.quitting.push(crate::session::Quitting { entry: entry.clone(), ended: true, stop: None, asked: now });
        }
    }

    /// Ends a running entry. Its slice is stopped, or killed with `force`; this also covers a Steam game,
    /// which was moved into its launch's scope. Its runner's `stop` command is run, with `{id}` as its app
    /// id. Whether it was asked to end: not if it doesn't run, or runs in another program's process.
    fn end(&self, entry: &str, force: bool, library: &Library, out: &mut Out) -> bool {
        let Some(r) = self.running(entry) else {
            return false;
        };
        // Found and not moved into a scope of ours, it is ended by its process, if that is its own.
        if r.found() {
            let Some(pid) = r.pid() else {
                out.log(crate::LogLevel::Info, format!("{entry} isn't ended: it runs in another program's process"));
                return false;
            };
            out.effects.push(Effect::EndProcesses { pids: vec![pid], force });
            return true;
        }
        out.effects.push(Effect::EndRun { key: r.key.clone(), force });
        out.effects.extend(self.stop_of(entry, library));
        true
    }

    /// The runner's `stop` command for a running entry known by its mark, a handed-over app's app id, with
    /// `{id}` replaced by it.
    fn stop_of(&self, entry: &str, library: &Library) -> Option<Effect> {
        let app_id = self.running(entry)?.mark.as_ref()?;
        let stop = self.entry(library, entry)?.runner.as_ref().map(|o| &o.stop).filter(|s| !s.is_empty())?;
        Some(Effect::RunnerCommand(stop.iter().map(|a| a.replace("{id}", app_id)).collect()))
    }

    /// Follows the entries quitting. One whose windows are all gone while it still runs is ended, once. One
    /// that no longer runs is done, and if it ended with its windows before being ended, its runner's stop
    /// is run. One whose windows are still there [`QUIT_WAIT`] after they were asked to close, because the
    /// program refused, as with "save changes?" cancelled, runs on as before: its quit is no longer going on
    /// (see [`crate::session::Quitting::going_on`]) and is dropped here.
    pub(crate) fn follow_quitting(&mut self, now: u64, library: &Library, out: &mut Out) {
        let mut quitting = std::mem::take(&mut self.quitting);
        quitting.retain_mut(|q| {
            if !q.going_on(now) {
                return false;
            }
            let runs = self.running(&q.entry).is_some();
            if !runs && !q.ended {
                out.effects.extend(q.stop.take());
            }
            runs
        });
        // One that can't be ended once its windows are gone runs on, as one whose windows refused does.
        quitting.retain_mut(|q| {
            if q.ended || self.windows_of(&q.entry).next().is_some() {
                return true;
            }
            q.ended = self.end(&q.entry, false, library, out);
            q.ended
        });
        self.quitting = quitting;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
