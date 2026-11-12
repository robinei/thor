//! Steam's games. A game is started with `steam -gamepadui -silent -applaunch <id>`. If Steam is running, the
//! command is handed to it. Otherwise Steam is started with the command as a launch of Steam's desktop
//! entry, in a launch of that entry, so Steam is on the dock and outlives ClamShell. Neither passes the
//! game's environment: `steam -applaunch` hands the request over and ends, and Steam's own environment
//! would reach every game it starts. That start gets only the displays to open (`WAYLAND_DISPLAY`,
//! `DISPLAY`), the session's rather than ClamShell's own (nested, the desktop's). The game gets its
//! settings from Steam's launch hook instead (`clamshell/steam/steam-launch-wrapper`, which runs
//! `clamshell --launch-env`), however it is started.
//!
//! The launch's own service holds a follower (`clamshell --follow-steam <id>`, [`follow`]). It moves Steam's
//! launcher for the game (`reaper SteamLaunch AppId=<id>`) and what it started into its service. It does
//! the same for any later launcher, since Steam may run a setup first and then the game. It keeps going
//! as long as a launcher runs or ran within [`STEAM_GAP`], and then it ends. The service ends with the
//! game's last process. This way the game is counted, frozen and ended separately from Steam for as long
//! as it runs.
//!
//! A game started in Steam itself is launched by the state when its window appears. Since it is found
//! running, it is followed the same way instead of being started.

use std::os::unix::process::CommandExt;
use std::process::{Command as Process, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use clamshell_state::LaunchUnit;

use super::job::{self, Job};
use super::launcher::{Error, Request, parents, with_descendants};
use super::units;
use crate::os::{cgroup, sys};

/// How long Steam may take to start a game, since it may need to start or update first. The follower
/// ends if no launcher of Steam's for the game appears by then.
const STEAM_START: Duration = Duration::from_secs(120);

/// How long a Steam game counts as running with no launcher of Steam's for it. Steam may first run a
/// setup, such as Proton's install scripts in a fresh Steam, and then the game, each under a launcher of
/// its own.
const STEAM_GAP: Duration = Duration::from_secs(10);

/// Starts a Steam game. Steam is asked to start it, unless its launcher already runs because it was
/// started in Steam itself. Then the launch's service is started with the follower in it. See the module
/// docs.
pub(super) fn start(request: &Request, appid: u32) -> Result<(), Error> {
    if steam_running(&format!("AppId={appid}")) {
        log::info!("launcher: Steam's AppId={appid} runs: following it");
    } else {
        ask_steam(request, appid)?;
    }
    let follower = std::env::current_exe()?.to_string_lossy().into_owned();
    let argv = vec![follower, "--follow-steam".to_owned(), appid.to_string()];
    let job = Job {
        unit: request.unit.name(),
        slice: Some(request.unit.slice()),
        argv: argv.into_iter().map(Into::into).collect(),
        env: vec![],
        workdir: None,
        properties: vec![],
    };
    Ok(job::start(&job)?)
}

/// `clamshell --follow-steam <id>`, run in a Steam game's launch service. It moves Steam's launcher for the
/// game, and what it started, into this service for as long as a launcher runs or ran within [`STEAM_GAP`].
/// The first launcher must appear within [`STEAM_START`]. Then it ends. See the module docs.
pub fn follow(appid: u32) {
    let marker = format!("AppId={appid}");
    let Some(unit) = cgroup::unit_of(std::process::id()).filter(|u| LaunchUnit::is_launch_unit(u)) else {
        log::warn!("follow-steam: not in a launch's unit");
        return;
    };
    let mut seen = Instant::now();
    let mut gap = STEAM_START;
    loop {
        let launchers = steam_launchers(&marker);
        if !launchers.is_empty() {
            (seen, gap) = (Instant::now(), STEAM_GAP);
            gather(&marker, &unit, None, &launchers);
        } else if seen.elapsed() > gap {
            log::info!("follow-steam: no launcher of Steam's for {marker}: done");
            return;
        }
        thread::sleep(Duration::from_secs(2));
    }
}

/// Asks Steam to start a game, starting Steam for it if it isn't running.
pub(super) fn ask_steam(request: &Request, appid: u32) -> Result<(), Error> {
    if !steam_client_running() {
        let job = steam_start(request, appid);
        log::info!("launcher: Steam isn't running: starting it in {}", job.unit);
        job::start(&job)?;
    } else {
        let mut steam = Process::new("steam");
        steam.args(steam_argv(appid).iter().skip(1)).stdin(Stdio::null()).process_group(0);
        job::reap(steam.spawn()?);
    }
    Ok(())
}

/// The command that asks Steam to start game `appid`: handed to a running client, or starting one.
/// With `-silent`, a Steam that isn't running starts without its window, so only the game shows. A cold
/// client takes `-applaunch` once it is up: on the device (2026-11-12) it started the game 39 s after
/// the command, once logged on. `-silent` makes the client start in its desktop interface, whatever
/// `-gamepadui` says ("ComputeStartupMode: forcing desktopui via -silent"), so its dialogs, if any, are
/// the desktop interface's; asked to show itself later, it opens Big Picture
/// (`launchers::show_command` in the state).
fn steam_argv(appid: u32) -> [String; 5] {
    ["steam", "-gamepadui", "-silent", "-applaunch", &appid.to_string()].map(String::from)
}

/// Steam started for game `appid` as a launch of Steam's own entry, so it is on the dock and outlives
/// the game. Of the game's environment it gets only the displays.
fn steam_start(request: &Request, appid: u32) -> Job {
    let unit = steam_unit(&request.unit);
    let displays = request.env.iter().filter(|(k, _)| k == "WAYLAND_DISPLAY" || k == "DISPLAY").cloned().collect();
    Job {
        unit: unit.name(),
        slice: Some(unit.slice()),
        argv: steam_argv(appid).into_iter().map(Into::into).collect(),
        env: displays,
        workdir: None,
        properties: vec![],
    }
}

/// Moves Steam's launchers for a game (`launchers`, with `marker` in their command line), and what they
/// started, into the launch's unit `unit` if they aren't in it yet.
pub(super) fn gather(marker: &str, unit: &str, slice: Option<&str>, launchers: &[u32]) {
    let outside = |pid: &u32| cgroup::unit_of(*pid).is_none_or(|u| u != unit);
    let pids: Vec<u32> = with_descendants(launchers, &parents()).into_iter().filter(outside).collect();
    if pids.is_empty() {
        return;
    }
    match units::adopt(unit, slice, &pids) {
        Ok(()) => log::info!("launcher: Steam's {marker} in {unit} ({} processes)", pids.len()),
        Err(e) => log::warn!("launcher: Steam's {marker}: its own unit: {e}"),
    }
}

/// Steam's desktop entry. A Steam started for a game is one of its launches.
const STEAM_ENTRY: &str = "desktop:steam";

/// The launch of Steam's entry that starts Steam for the game launched as `game`. It takes the game's
/// start time and counter: the state gives each launch a counter of its own (whatever the entry), so no
/// launch of the state's, Steam's own among them, and no other game's Steam start has the same name.
/// (A unit named for the second, with a counter of 0, made a second Steam game launched in the same
/// second fail.) The state reads the shared time and counter as Steam started for that game
/// (`Session::launcher_first`: "Steam first").
fn steam_unit(game: &LaunchUnit) -> LaunchUnit {
    LaunchUnit { key: clamshell_library::key_of(STEAM_ENTRY), secs: game.secs, n: game.n }
}

/// Whether Steam's client, or its starter script, is running.
pub(super) fn steam_client_running() -> bool {
    sys::processes().any(|(_, dir)| sys::text(dir.join("comm")).is_some_and(|c| c.trim() == "steam"))
}

/// Whether Steam's launcher for an app (`... SteamLaunch AppId=<id> ...`) is running.
pub(super) fn steam_running(marker: &str) -> bool {
    !steam_launchers(marker).is_empty()
}

/// The processes of Steam's launcher for an app, whose command line is `... SteamLaunch AppId=<id> ...`
/// with `marker` as `AppId=<id>`. The game's processes descend from them.
pub(super) fn steam_launchers(marker: &str) -> Vec<u32> {
    sys::processes()
        .filter(|(_, dir)| {
            std::fs::read(dir.join("cmdline")).is_ok_and(|c| {
                let mut args = c.split(|&b| b == 0);
                args.any(|a| a == b"SteamLaunch") && c.split(|&b| b == 0).any(|a| a == marker.as_bytes())
            })
        })
        .map(|(pid, _)| pid)
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A game launched with Steam not running starts Steam, silently, as a launch of Steam's own entry
    /// with the game's request on its command line, and with none of the game's environment but the
    /// displays: Steam's environment would reach every game it starts.
    #[test]
    fn a_cold_steam_is_started_silently_with_the_game_on_its_command_line() {
        let request = Request {
            entry: "steam:211420".into(),
            unit: LaunchUnit { key: clamshell_library::key_of("steam:211420"), secs: 100, n: 3 },
            launch: clamshell_state::Launch::Steam { appid: 211420 },
            env: vec![("WAYLAND_DISPLAY".into(), "wayland-1".into()), ("DISPLAY".into(), ":0".into()), ("FEX_APP_CONFIG".into(), "x".into())],
            settings: Default::default(),
            ignore: None,
        };
        let job = steam_start(&request, 211420);
        assert_eq!(job.argv, ["steam", "-gamepadui", "-silent", "-applaunch", "211420"].map(std::ffi::OsString::from));
        assert_eq!(job.env, [("WAYLAND_DISPLAY".to_owned(), "wayland-1".to_owned()), ("DISPLAY".into(), ":0".into())]);
        assert_eq!(job.unit, steam_unit(&request.unit).name());
        assert_eq!(job.slice, Some(steam_unit(&request.unit).slice()), "in Steam's entry's slice, not the game's");
    }

    /// Two Steam games launched in the same second start Steam in units of their own, and neither is a
    /// unit the state gives a launch of Steam's entry.
    #[test]
    fn steam_started_for_a_game_has_a_unit_of_its_own() {
        let game = |key: &str, n| LaunchUnit { key: clamshell_library::key_of(key), secs: 100, n };
        let (first, second) = (steam_unit(&game("steam:10", 4)), steam_unit(&game("steam:20", 5)));
        assert_ne!(first.name(), second.name());
        assert_eq!(first.key, clamshell_library::key_of(STEAM_ENTRY), "a launch of Steam's entry, so Steam is on the dock");
        assert_eq!((first.secs, first.n), (100, 4), "named with the game's launch's time and counter, by which the state knows Steam was started for it");
        let states = LaunchUnit { key: clamshell_library::key_of(STEAM_ENTRY), secs: 100, n: 6 };
        assert!(first.name() != states.name() && second.name() != states.name());
    }
}
