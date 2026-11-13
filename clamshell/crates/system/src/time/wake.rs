//! Noticing a wake from sleep through the clocks. CLOCK_BOOTTIME counts time asleep and CLOCK_MONOTONIC
//! doesn't, so their difference grows by however long the system slept. The clock thread checks it at
//! each tick and as the kernel tells it the wall clock jumped (`clock::Jumps`), and a thread that must report a wake before what it reports itself asks too ([`noticed`]):
//! the input watch, before the power key's presses, so that a wake by the key comes before the key.
//! D-Bus isn't used, because logind's PrepareForSleep(false) didn't reach us after a resume in testing,
//! and this also sees sleep that didn't go through logind.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

/// Time spent asleep since boot.
pub(crate) fn slept() -> Duration {
    let as_duration = |t: rustix::time::Timespec| Duration::new(t.tv_sec.max(0) as u64, t.tv_nsec.clamp(0, 999_999_999) as u32);
    as_duration(clock_gettime(ClockId::Boottime)).saturating_sub(as_duration(clock_gettime(ClockId::Monotonic)))
}

/// Sleep shorter than this isn't counted, since the two clocks are read one after the other.
const AT_LEAST: Duration = Duration::from_secs(1);

/// Notices a sleep between two checks.
#[derive(Debug)]
pub(crate) struct Watch {
    last: Duration,
}

impl Watch {
    pub(crate) fn new(slept: Duration) -> Self {
        Watch { last: slept }
    }

    /// Whether the system slept since the last check, given the time slept so far.
    pub(crate) fn woke(&mut self, slept: Duration) -> bool {
        let woke = slept >= self.last + AT_LEAST;
        if woke || slept < self.last {
            self.last = slept;
        }
        woke
    }
}

/// The time slept, in nanoseconds, at the last [`noticed`]; `u64::MAX` before the first.
static NOTICED: AtomicU64 = AtomicU64::new(u64::MAX);

/// Whether the system slept since any thread last asked. Each wake is noticed once, by whichever thread
/// asks first, which then reports it. The first call notices nothing.
pub(crate) fn noticed() -> bool {
    let now = slept();
    let mut woke = false;
    let update = NOTICED.fetch_update(Ordering::AcqRel, Ordering::Acquire, |last| {
        let mut watch = Watch::new(Duration::from_nanos(last));
        woke = watch.woke(now);
        Some(u64::try_from(watch.last.as_nanos()).unwrap_or(u64::MAX))
    });
    // The closure always gives a value, so the update can't fail.
    debug_assert!(update.is_ok());
    woke
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sleep_is_noticed_once() {
        let mut watch = Watch::new(Duration::from_secs(100));
        assert!(!watch.woke(Duration::from_millis(100_400)), "jitter");
        assert!(watch.woke(Duration::from_secs(160)));
        assert!(!watch.woke(Duration::from_secs(160)));
        assert!(watch.woke(Duration::from_secs(170)));
    }

    /// The first call is no wake, and neither is one soon after.
    #[test]
    fn noticed_starts_with_no_wake() {
        assert!(!noticed());
        assert!(!noticed());
    }

    #[test]
    fn the_clocks_can_be_read() {
        assert!(slept() < Duration::from_secs(10 * 365 * 24 * 3600));
    }
}
