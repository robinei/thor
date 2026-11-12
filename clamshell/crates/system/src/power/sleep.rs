//! Sleep, and logind's other power actions. Suspending is done by logind, triggered by the lid per
//! logind.conf, by the Sleep action ([`suspend`]), which first checks that the machine isn't busy
//! ([`busy`]), and by the Power tab's Sleep and the power key, which don't ([`power`], also Restart and
//! Shut down; the key is ClamShell's while it runs, see [`crate::power::key`]). While the lid is closed
//! the power key doesn't wake the device (see [`crate::power::lid`]). Waking is noticed from the clocks
//! ([`crate::time::wake`]).
//!
//! Before sleep, the pad thread closes the gyro's stream, if something uses it and so it is open (see
//! [`crate::input::pad`]). Otherwise the Thor's sensor hub keeps sampling
//! on the ADSP while asleep, as PB-OS's pbos-motiond found. [`spawn_hold`] keeps a logind delay lock. At
//! PrepareForSleep(true) it tells the pad ([`pad::Command::Sleep`]), waits for it, and lets the sleep go
//! on. After the sleep it sends [`pad::Command::Woke`] and takes the lock again. The wake is noticed
//! from PrepareForSleep(false), or from the clocks in case that signal doesn't come.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use clamshell_state::power::PowerAct;

use crate::input::pad;
use crate::os::dbus::{self, Bus, Message};
use crate::os::worker::{self, Worker};
use crate::os::{cgroup, sys};
use crate::time::wake::{Watch, slept};

const LOGIN1: &str = "org.freedesktop.login1";
const LOGIN1_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
/// How long the pad may take to close the gyro before the sleep goes on anyway.
const PAD_WAIT: Duration = Duration::from_secs(1);
/// If the lock has been released this long (on the monotonic clock) without the system sleeping, the
/// sleep was given up.
const NOT_SLEPT: Duration = Duration::from_secs(10);
/// How long to wait before trying again after a failure, such as no bus or no lock.
const RETRY: Duration = Duration::from_secs(30);

/// The thread holding sleep for the pad (see the module doc).
pub(crate) fn spawn_hold(pad: Worker<pad::Command>) -> std::io::Result<()> {
    worker::lasting(clamshell_state::Thread::Sleep.name(), move || {
        loop {
            if let Err(e) = hold(&pad) {
                log::warn!("sleep: {e} (again in {}s)", RETRY.as_secs());
            }
            std::thread::sleep(RETRY);
        }
    })
}

/// Takes logind's delay lock. Sleep waits until it is closed by dropping it.
fn lock(bus: &mut Bus) -> Result<::dbus::arg::OwnedFd, crate::os::dbus::Error> {
    let what = ("sleep", "ClamShell", "the gyro's stream closed first", "delay");
    bus.call::<(::dbus::arg::OwnedFd,)>(LOGIN1, LOGIN1_PATH, MANAGER, "Inhibit", what).map(|(fd,)| fd)
}

/// PrepareForSleep's argument: true before sleep, false after.
fn before_sleep(m: &Message) -> Option<bool> {
    (m.member().as_deref() == Some("PrepareForSleep"))
        .then(|| m.read1::<bool>().inspect_err(|e| log::warn!("sleep: reading PrepareForSleep: {e}")).ok())
        .flatten()
}

fn hold(pad: &Worker<pad::Command>) -> Result<(), crate::os::dbus::Error> {
    let mut bus = Bus::system()?;
    bus.add_match(&format!("type='signal',sender='{LOGIN1}',path='{LOGIN1_PATH}',interface='{MANAGER}',member='PrepareForSleep'"))?;
    let mut held = Some(lock(&mut bus)?);
    // Starting anew, perhaps after a failure while released, so reopen the gyro if it was closed for sleep.
    pad.send(pad::Command::Woke);
    let mut watch = Watch::new(slept());
    let mut released = Instant::now();
    loop {
        // While released, wake once a second to check the clocks. Otherwise wait for the signal alone.
        bus.wait(held.is_none().then_some(Duration::from_secs(1)))?;
        let signals = bus.signals()?;
        let turn = after_signals(held.is_some(), signals.iter().filter_map(before_sleep));
        if turn.release {
            let (done, wait) = mpsc::channel();
            pad.send(pad::Command::Sleep(pad::Ack(done)));
            if wait.recv_timeout(PAD_WAIT).is_err() {
                log::warn!("sleep: the pad didn't answer in time");
            }
            watch = Watch::new(slept());
            released = Instant::now();
            held = None;
        }
        let woke = turn.woke;
        // Without the signal, the clocks may say it slept. Or it has been released a while without
        // sleeping: CLOCK_MONOTONIC stops while asleep, so this much of it means the sleep didn't happen.
        if held.is_none() && (woke || watch.woke(slept()) || released.elapsed() > NOT_SLEPT) {
            pad.send(pad::Command::Woke);
            held = Some(lock(&mut bus)?);
        }
    }
}

/// What a batch of PrepareForSleep signals asks of [`hold`].
#[derive(Debug, PartialEq, Eq)]
struct AfterSignals {
    /// Close the gyro and release the lock: the system is about to sleep.
    release: bool,
    /// The system is awake again (the lock to be taken again, if it was released).
    woke: bool,
}

/// What PrepareForSleep's values `signals` (true before sleep, false after), in the order they came, ask
/// of a hold whose lock is `held`. Order matters: the lock is released at the first `true` while held,
/// once; a sleep given up at once (true, then false) counts as a wake; and a `true` after a `false` while
/// released (woken and asleep again before the lock was taken) leaves it released and not woken.
fn after_signals(held: bool, signals: impl Iterator<Item = bool>) -> AfterSignals {
    let mut turn = AfterSignals { release: false, woke: false };
    let mut held = held;
    for before in signals {
        if before && held {
            turn.release = true;
            held = false;
        }
        turn.woke = !before;
    }
    turn
}

/// Above this much CPU, in cores, for the user's processes, or this many bytes a second on the network,
/// the machine is busy and isn't put to sleep.
const BUSY_CPU: f64 = 0.3;
const BUSY_NET: f64 = 100_000.0;

/// Whether the machine is busy now, measured over a few seconds, and why. It looks at the CPU use of all
/// the user's processes, meaning the user manager's cgroup with ClamShell's launches and Steam, and at
/// the network's traffic.
pub(crate) fn busy() -> Option<String> {
    let user = user_cgroup();
    let cpu = || user.as_deref().and_then(cgroup::cpu_usec);
    let net = || {
        let text = sys::text("/proc/net/dev").unwrap_or_default();
        // For each interface except loopback: received bytes, the 1st number, and sent, the 9th.
        text.lines()
            .skip(2)
            .filter_map(|l| l.split_once(':'))
            .filter(|(name, _)| name.trim() != "lo")
            .map(|(_, v)| {
                let n: Vec<u64> = v.split_whitespace().filter_map(|x| x.parse().inspect_err(|e| log::debug!("busy: /proc/net/dev: {x:?}: {e}")).ok()).collect();
                n.first().copied().unwrap_or(0) + n.get(8).copied().unwrap_or(0)
            })
            .sum::<u64>()
    };
    let (cpu0, net0, t0) = (cpu(), net(), std::time::Instant::now());
    std::thread::sleep(std::time::Duration::from_secs(3));
    let (cpu1, net1) = (cpu(), net());
    let secs = t0.elapsed().as_secs_f64();
    let cores = cpu0.zip(cpu1).map_or(0.0, |(a, b)| b.saturating_sub(a) as f64 / 1e6 / secs);
    let rate = net1.saturating_sub(net0) as f64 / secs;
    if cores > BUSY_CPU {
        return Some(format!("{cores:.1} cores in use"));
    }
    (rate > BUSY_NET).then(|| format!("{:.0} kB/s on the network", rate / 1000.0))
}

/// The user manager's cgroup (`user@<uid>.service`): the cgroup ClamShell runs in, cut off there.
fn user_cgroup() -> Option<PathBuf> {
    let path = cgroup::path_of(std::process::id())?;
    let end = path.find(".service/").map(|i| i + ".service".len())?;
    Some(cgroup::dir(path.get(..end)?))
}

/// Suspends through logind. Where the system can, because it has a swap file to hibernate to, it
/// suspends and then hibernates after a while (logind's HibernateDelaySec). Otherwise it just suspends.
pub(crate) fn suspend() -> Result<(), dbus::Error> {
    power(PowerAct::Sleep)
}

/// Asks logind for `act`: sleep as [`suspend`] does, reboot or power off. The calls aren't interactive,
/// so no polkit question is asked: systemd's policy allows them to the active local session's user
/// (`allow_active` of `org.freedesktop.login1.{suspend,reboot,power-off}` and their
/// `-multiple-sessions`, with other sessions such as an ssh login open), and thor-system's polkit rules
/// leave them alone. Delay locks, such as [`spawn_hold`]'s, only delay it; a program's block lock makes
/// logind refuse, which is reported.
pub(crate) fn power(act: PowerAct) -> Result<(), dbus::Error> {
    let mut bus = dbus::Bus::system()?;
    let hibernates = act == PowerAct::Sleep && bus.call::<(String,)>(LOGIN1, LOGIN1_PATH, MANAGER, "CanSuspendThenHibernate", ())?.0 == "yes";
    let method = logind_method(act, hibernates);
    log::info!("power: {method}");
    bus.call::<()>(LOGIN1, LOGIN1_PATH, MANAGER, method, (false,))
}

/// logind's method for `act`, where the system `hibernates` (it can suspend, then hibernate).
fn logind_method(act: PowerAct, hibernates: bool) -> &'static str {
    match act {
        PowerAct::Sleep if hibernates => "SuspendThenHibernate",
        PowerAct::Sleep => "Suspend",
        PowerAct::Restart => "Reboot",
        PowerAct::ShutDown => "PowerOff",
    }
}

#[cfg(test)]
mod live {
    /// On a desktop, prints whether the machine is busy now and the cgroup looked at. Run it by hand with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore = "reads this machine"]
    fn busy_now() {
        println!("{:?}: {:?}", super::user_cgroup(), super::busy());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The signals are taken in their order: the lock released once at the first sleep, a sleep given up
    /// at once a wake, and a sleep again before the lock was taken leaving it released.
    #[test]
    fn each_act_is_its_logind_method() {
        assert_eq!(logind_method(PowerAct::Sleep, true), "SuspendThenHibernate");
        assert_eq!(logind_method(PowerAct::Sleep, false), "Suspend");
        assert_eq!(logind_method(PowerAct::Restart, false), "Reboot");
        assert_eq!(logind_method(PowerAct::ShutDown, true), "PowerOff");
    }

    #[test]
    fn prepare_for_sleep_signals_are_taken_in_their_order() {
        let turn = |held, signals: &[bool]| after_signals(held, signals.iter().copied());
        let (release, woke, neither) =
            (AfterSignals { release: true, woke: false }, AfterSignals { release: false, woke: true }, AfterSignals { release: false, woke: false });
        assert_eq!(turn(true, &[true]), release, "about to sleep");
        assert_eq!(turn(true, &[true, true]), release, "released once");
        assert_eq!(turn(true, &[true, false]), AfterSignals { release: true, woke: true }, "given up at once: a wake");
        assert_eq!(turn(false, &[false]), woke, "woken");
        assert_eq!(turn(false, &[false, true]), neither, "woken and asleep again: still released");
        assert_eq!(turn(false, &[true]), neither);
        assert_eq!(turn(true, &[false]), woke, "a wake while held changes nothing more");
        assert_eq!(turn(true, &[]), neither);
    }
}
