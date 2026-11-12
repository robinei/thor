//! The power key, taken from logind. In the device's own session, while the input watch reads the
//! profile's power key device, it holds logind's `handle-power-key` block lock ([`Lock`]), so logind
//! leaves the key alone and the state decides what a press does (clamshell-state's `power_key`). If
//! ClamShell ends, the lock goes with it and logind handles the key again per logind.conf. Presses are
//! sent to the state only while the lock is held; otherwise logind handles them, and they mustn't count
//! twice.
//!
//! The lock takes logind's long press as well (logind checks the same lock for it). So the input watch
//! does what logind's `HandlePowerKeyLongPress=poweroff` would: once the key has been held for logind's
//! long press time ([`LONG_PRESS`]), it asks logind to power off, as the Power tab's Shut down finally
//! does, without closing the programs first. It is checked on the device that the key is still down, so
//! a release lost with dropped events can't power the device off.

use std::time::{Duration, Instant};

use clamshell_state::power::PowerAct;
use clamshell_state::power_key::PowerKeyEvent;

use crate::os::dbus;
use crate::os::evdev::Press;

/// How long the key is held for a long press: logind's own time (`LONG_PRESS_DURATION` in
/// logind-button.c).
pub(crate) const LONG_PRESS: Duration = Duration::from_secs(5);
/// How long to wait before trying to take the lock again after a failure.
const RETRY: Duration = Duration::from_secs(30);

const LOGIN1: &str = "org.freedesktop.login1";
const LOGIN1_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";

/// logind's Inhibit arguments for the lock: what, who, why and the mode.
fn inhibit_args() -> (&'static str, &'static str, &'static str, &'static str) {
    ("handle-power-key", "ClamShell", "a press sleeps, or wakes the screens when they are off", "block")
}

/// Takes logind's lock on the power key.
pub(crate) fn take() -> Result<::dbus::arg::OwnedFd, dbus::Error> {
    let mut bus = dbus::Bus::system()?;
    bus.call::<(::dbus::arg::OwnedFd,)>(LOGIN1, LOGIN1_PATH, MANAGER, "Inhibit", inhibit_args()).map(|(fd,)| fd)
}

/// Asks logind to power off, for a long press. A refusal is returned for the state to say.
pub(crate) fn power_off() -> Result<(), dbus::Error> {
    log::info!("power key: held {} s: powering off", LONG_PRESS.as_secs());
    crate::power::sleep::power(PowerAct::ShutDown)
}

/// The lock, held while it is wanted. A lock is a file descriptor; logind drops the lock when it is
/// closed. `L` is the lock's type, so that the rule can be tested without logind.
#[derive(Debug)]
pub(crate) struct Lock<L> {
    held: Option<L>,
    /// When taking it last failed, while it is wanted.
    failed_at: Option<Instant>,
}

impl<L> Default for Lock<L> {
    fn default() -> Self {
        Lock { held: None, failed_at: None }
    }
}

impl<L> Lock<L> {
    /// Holds the lock if `wanted`, which is while the power key's device is read, and lets it go
    /// otherwise. A failure to take it is logged, and it is tried again after [`RETRY`]. Returns whether
    /// it is held.
    pub(crate) fn follow<E: std::fmt::Display>(&mut self, wanted: bool, now: Instant, take: impl FnOnce() -> Result<L, E>) -> bool {
        if !wanted {
            if self.held.take().is_some() {
                log::info!("power key: no longer read; logind handles it");
            }
            self.failed_at = None;
            return false;
        }
        if self.held.is_none() && self.failed_at.is_none_or(|at| now.saturating_duration_since(at) >= RETRY) {
            match take() {
                Ok(lock) => {
                    log::info!("power key: taken from logind");
                    self.held = Some(lock);
                    self.failed_at = None;
                }
                Err(e) => {
                    log::warn!("power key: logind's lock: {e}; logind handles the key (again in {} s)", RETRY.as_secs());
                    self.failed_at = Some(now);
                }
            }
        }
        self.held.is_some()
    }

    pub(crate) fn held(&self) -> bool {
        self.held.is_some()
    }

    /// When to try taking it again, after a failure.
    pub(crate) fn retry_at(&self) -> Option<Instant> {
        self.failed_at.filter(|_| self.held.is_none()).map(|at| at + RETRY)
    }
}

/// One device's power key: when it came down, and whether that press reached the long press.
#[derive(Debug, Default)]
pub(crate) struct Key {
    down: Option<Instant>,
    long: bool,
}

impl Key {
    /// The key's `press` at `now`, and what it reports: a press, or a release with how long it was held.
    /// A release whose press wasn't seen reports nothing.
    pub(crate) fn pressed(&mut self, press: Press, now: Instant) -> Option<PowerKeyEvent> {
        match press {
            Press::Down => {
                self.down = Some(now);
                self.long = false;
                Some(PowerKeyEvent::Pressed)
            }
            Press::Repeat => None,
            Press::Up => self.down.take().map(|at| PowerKeyEvent::Released { held: now.saturating_duration_since(at) }),
        }
    }

    /// Whether the press now down reached the long press at `now`, once per press.
    pub(crate) fn long_press(&mut self, now: Instant) -> bool {
        let due = !self.long && self.down.is_some_and(|at| now.saturating_duration_since(at) >= LONG_PRESS);
        self.long |= due;
        due
    }

    /// When the press now down reaches the long press, if it hasn't.
    pub(crate) fn long_press_at(&self) -> Option<Instant> {
        self.down.filter(|_| !self.long).map(|at| at + LONG_PRESS)
    }

    /// The key was found up, after events were dropped or before a long press was acted on.
    pub(crate) fn up(&mut self) {
        self.down = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_is_logind_s_block_lock_on_the_power_key() {
        let (what, who, _, mode) = inhibit_args();
        assert_eq!((what, who, mode), ("handle-power-key", "ClamShell", "block"));
    }

    /// Held while wanted, let go when not; a failure is tried again after the wait, not before, and a lock
    /// held isn't taken again.
    #[test]
    fn the_lock_is_held_while_the_key_is_read_and_taken_again_after_a_failure() {
        let t0 = Instant::now();
        let mut lock: Lock<u32> = Lock::default();
        let tries = std::cell::Cell::new(0);
        let take = |ok: bool| {
            let tries = &tries;
            move || {
                tries.set(tries.get() + 1);
                if ok { Ok(7) } else { Err("no logind") }
            }
        };
        assert!(!lock.follow(false, t0, take(true)), "not read: not taken");
        assert!(!lock.follow(true, t0, take(false)), "failed");
        assert_eq!(lock.retry_at(), Some(t0 + RETRY));
        assert!(!lock.follow(true, t0 + Duration::from_secs(29), take(true)), "not yet tried again");
        assert!(lock.follow(true, t0 + RETRY, take(true)));
        assert!(lock.held() && lock.retry_at().is_none());
        assert!(lock.follow(true, t0 + RETRY * 2, take(false)), "held: not taken again");
        assert_eq!(tries.get(), 2, "the failure and the retry");
        assert!(!lock.follow(false, t0 + RETRY * 2, take(true)), "no longer read: let go");
        assert!(!lock.held());
    }

    /// A press and its release, with how long it was held; a repeat or a release without its press
    /// reports nothing. The long press comes once, after logind's 5 s, and not after a release.
    #[test]
    fn presses_and_the_long_press() {
        let t0 = Instant::now();
        let mut key = Key::default();
        assert_eq!(key.pressed(Press::Up, t0), None, "its press not seen");
        assert_eq!(key.pressed(Press::Down, t0), Some(PowerKeyEvent::Pressed));
        assert_eq!(key.pressed(Press::Repeat, t0), None);
        assert_eq!(key.long_press_at(), Some(t0 + LONG_PRESS));
        assert!(!key.long_press(t0 + Duration::from_millis(4999)));
        assert!(key.long_press(t0 + LONG_PRESS));
        assert!(!key.long_press(t0 + LONG_PRESS * 2), "once");
        assert_eq!(key.long_press_at(), None);
        assert_eq!(key.pressed(Press::Up, t0 + Duration::from_secs(6)), Some(PowerKeyEvent::Released { held: Duration::from_secs(6) }));
        key.pressed(Press::Down, t0 + Duration::from_secs(10));
        key.pressed(Press::Up, t0 + Duration::from_secs(11));
        assert!(!key.long_press(t0 + Duration::from_secs(20)), "released");
        key.pressed(Press::Down, t0 + Duration::from_secs(30));
        key.up();
        assert!(!key.long_press(t0 + Duration::from_secs(40)), "found up");
    }
}
