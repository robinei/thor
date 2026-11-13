//! The clock: a `Tick` at the start of every second while the screens are on, and every
//! [`SPARSE_EVERY`] seconds while they are off; and `Resumed` after the system slept (see
//! [`crate::time::wake`]).
//!
//! While the screens are off nothing shows the time, and what the state times by its clock then (sleep,
//! the lid's sleep, saves, retries) is counted in minutes or tens of seconds, so a tick every few seconds
//! does, at a tenth of the wakeups of this thread and of the compositor's. Events between two ticks are
//! timed by the second they came in all the same, since the UI reads the clocks as it takes each one
//! ([`clocks`], given to it as `clamshell_ui::Config::clock`).
//!
//! A wake from sleep, or the wall clock set, is told by a timer that the kernel cancels when the wall
//! clock jumps against the monotonic one ([`Jumps`]): the clock ticks then, and so notices the wake at
//! once, the screens on or off. Without that timer, the wake is noticed at the next tick.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clamshell_state::Event;
use rustix::event::{PollFd, PollFlags};

use crate::os::sys;
use crate::os::worker::{Bell, Shown, Worker};
use crate::time::wake;
use crate::{Closed, Sink};

/// How often, in seconds, the clock ticks while the screens are off.
pub(crate) const SPARSE_EVERY: u64 = 10;

/// Seconds since the epoch on the wall clock at `t` (0 before the epoch).
pub(crate) fn unix_secs_at(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Seconds since the epoch on the wall clock now.
pub fn unix_secs() -> u64 {
    unix_secs_at(SystemTime::now())
}

/// Seconds on a monotonic clock, counted from the first call, which is at the program's start. The clock
/// stops while the system sleeps.
pub(crate) fn mono_secs() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs()
}

/// Both clocks now, as a `Tick` gives them: the wall clock and the monotonic one, in seconds.
pub fn clocks() -> (u64, u64) {
    (unix_secs(), mono_secs())
}

/// Starts the clock. Its commands say whether the screens are on ([`clamshell_state::Watch::Status`]):
/// it ticks every second while they are, as it does from the start.
pub(crate) fn spawn(sink: impl Sink) -> io::Result<Worker<Shown>> {
    let bell = Bell::new()?;
    let rung = bell.clone();
    let jumps = Jumps::new().inspect_err(|e| log::warn!("clock: no timer for the wall clock's jumps: {e}; a wake from sleep is noticed at the next tick")).ok();
    Worker::spawn_belled(clamshell_state::Thread::Clock.name(), bell, move |commands| {
        let _ = tick(&sink, commands, &rung, jumps.as_ref());
    })
}

/// Ticks until the UI is gone or nothing can command the clock any more. A command or a jump of the wall
/// clock ticks at once, so the clock is current when the screens come back and a wake is noticed as it
/// comes.
fn tick(sink: &impl Sink, commands: &Receiver<Shown>, bell: &Bell, jumps: Option<&Jumps>) -> Result<(), Closed> {
    let mut every = 1;
    loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        if wake::noticed() {
            log::info!("woke from sleep");
            sink.send(Event::Resumed)?;
        }
        sink.send(Event::Tick { unix_secs: now.as_secs(), mono_secs: mono_secs() })?;
        wait(bell.fd(), jumps, until_next(now, every));
        bell.clear();
        loop {
            match commands.try_recv() {
                Ok(Shown(on)) => every = if on { 1 } else { SPARSE_EVERY },
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
    }
}

/// How long from `now` (since the epoch) until the start of the next whole multiple of `every` seconds.
fn until_next(now: Duration, every: u64) -> Duration {
    let every = every.max(1);
    Duration::from_secs(every).saturating_sub(Duration::new(now.as_secs() % every, now.subsec_nanos()))
}

/// Waits at most `wait` for the bell, or for the wall clock to jump. A failure to wait is warned about and
/// waited out by sleeping.
fn wait(bell: BorrowedFd<'_>, jumps: Option<&Jumps>, wait: Duration) {
    let timeout = sys::timespec(wait);
    let waited = match jumps {
        Some(jumps) => {
            let mut fds = [PollFd::from_borrowed_fd(bell, PollFlags::IN), PollFd::from_borrowed_fd(jumps.0.as_fd(), PollFlags::IN)];
            let waited = rustix::event::poll(&mut fds, Some(&timeout));
            let [_, jumped] = &fds;
            if jumped.revents().contains(PollFlags::IN) {
                jumps.clear();
            }
            waited
        }
        None => rustix::event::poll(&mut [PollFd::from_borrowed_fd(bell, PollFlags::IN)], Some(&timeout)),
    };
    match waited {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(e) => {
            log::warn!("clock: waiting: {e}");
            std::thread::sleep(wait);
        }
    }
}

/// A timer on the wall clock that the kernel cancels when the wall clock jumps against the monotonic one:
/// when the system resumes from sleep, the monotonic clock having stood still, and when the wall clock is
/// set. Its fd is readable then. It is set to go off in the far future, so it never goes off by itself.
pub(crate) struct Jumps(OwnedFd);

/// When the timer would go off: in the year 2242, within what the kernel takes.
const FAR: i64 = 1 << 33;

impl Jumps {
    pub(crate) fn new() -> io::Result<Jumps> {
        use rustix::time::{TimerfdClockId, TimerfdFlags};
        let fd = rustix::time::timerfd_create(TimerfdClockId::Realtime, TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK)?;
        let jumps = Jumps(fd);
        jumps.arm()?;
        Ok(jumps)
    }

    fn arm(&self) -> io::Result<()> {
        use rustix::time::{Itimerspec, TimerfdTimerFlags, Timespec};
        let value = Itimerspec { it_interval: Timespec { tv_sec: 0, tv_nsec: 0 }, it_value: Timespec { tv_sec: FAR, tv_nsec: 0 } };
        rustix::time::timerfd_settime(&self.0, TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET, &value)?;
        Ok(())
    }

    /// Takes the jump (the read fails with ECANCELED, as it should) and sets the timer again.
    fn clear(&self) {
        let mut buf = [0u8; 8];
        match rustix::io::read(&self.0, &mut buf) {
            Ok(_) | Err(rustix::io::Errno::CANCELED | rustix::io::Errno::AGAIN) => {}
            Err(e) => log::warn!("clock: reading the jumps' timer: {e}"),
        }
        if let Err(e) = self.arm() {
            log::warn!("clock: setting the jumps' timer again: {e}");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    /// Every second, the next tick is at the next second; every ten, at the next multiple of ten.
    #[test]
    fn the_next_tick_is_at_the_next_whole_period() {
        let at = |secs: u64, ms: u64| Duration::from_secs(secs) + Duration::from_millis(ms);
        assert_eq!(until_next(at(100, 250), 1), Duration::from_millis(750));
        assert_eq!(until_next(at(100, 0), 1), Duration::from_secs(1));
        assert_eq!(until_next(at(103, 500), SPARSE_EVERY), Duration::from_millis(6500));
        assert_eq!(until_next(at(110, 0), SPARSE_EVERY), Duration::from_secs(10));
        assert_eq!(until_next(at(7, 0), 0), Duration::from_secs(1), "a period of none is a second");
    }

    /// The jumps' timer is made and set, and isn't readable while the wall clock hasn't jumped.
    #[test]
    fn the_jumps_timer_waits_for_a_jump() {
        let jumps = Jumps::new().unwrap();
        let mut fds = [PollFd::new(&jumps.0, PollFlags::IN)];
        assert_eq!(rustix::event::poll(&mut fds, Some(&sys::timespec(Duration::ZERO))).unwrap(), 0);
        jumps.clear();
        assert_eq!(rustix::event::poll(&mut fds, Some(&sys::timespec(Duration::ZERO))).unwrap(), 0, "set again");
    }

    /// Through the thread: a tick at the start; with the screens off, a command ticks at once and the next
    /// tick waits for the sparse period's boundary; back on, a tick at once, then every second.
    #[test]
    fn the_clock_ticks_at_once_when_told_and_sparsely_with_the_screens_off() {
        let (events, received) = std::sync::mpsc::channel();
        let (commands, taken) = std::sync::mpsc::channel();
        let bell = Bell::new().unwrap();
        let rung = bell.clone();
        let thread = std::thread::spawn(move || tick(&events, &taken, &rung, None));
        let next = |within: Duration| loop {
            match received.recv_timeout(within) {
                Ok(Event::Tick { .. }) => return true,
                Ok(Event::Resumed) => {}
                Ok(other) => panic!("{other:?}"),
                Err(_) => return false,
            }
        };
        assert!(next(Duration::from_millis(200)), "a tick at the start");
        commands.send(Shown(false)).unwrap();
        bell.ring();
        assert!(next(Duration::from_millis(200)), "told: a tick at once");
        let to_boundary = until_next(SystemTime::now().duration_since(UNIX_EPOCH).unwrap(), SPARSE_EVERY);
        // Far enough from the boundary for the test to tell.
        if to_boundary > Duration::from_millis(1500) {
            assert!(!next(Duration::from_millis(1200)), "no tick a second later");
        }
        commands.send(Shown(true)).unwrap();
        bell.ring();
        assert!(next(Duration::from_millis(200)), "back on: a tick at once");
        assert!(next(Duration::from_millis(1200)), "then every second");
        drop(commands);
        bell.ring();
        thread.join().unwrap().unwrap();
    }
}
