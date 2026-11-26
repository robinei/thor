//! Calibrating the sticks and the triggers. Everything is let go, and a still second gives the sticks'
//! centres and the triggers' rests. Then the sticks are turned around their edges until every axis has
//! gone far each way, then the triggers are pulled all the way, and then everything is let go again. If
//! that doesn't happen in time, the calibration is given up. The result is a
//! `clamshell_state::device_view::calibration::Calibration`.

use clamshell_state::device_view::calibration::{Calibration, Phase, Progress, STICK_AXES, StickAxis, TRIGGERS, TriggerAxis};

/// The sticks count as still when every axis has stayed within this fraction of half the controller's
/// range since the last move. That is 40 counts on the Thor's ±1024. A trigger counts as still within this
/// fraction of its whole range: 62 counts of the Thor's 1552, above the scatter of a released trigger.
const STILL: f32 = 0.04;
/// How long, in ms, everything must be still to take the centres and rests.
const CENTRE_FOR: u64 = 1_000;
/// How far each way a stick axis must be turned, as a fraction of the way from the centre to the end of
/// the controller's range.
const FAR: f32 = 0.5;
/// How far a trigger must be pulled, as a fraction of the way from its rest to the end of its range. A
/// trigger goes one way and is easily pulled to its end, so this is near it; a full pull that comes short
/// of the end is still taken.
const PULLED: f32 = 0.8;
/// After the pulls, everything is let go. Once it is still this long, in ms, it is done.
const DONE_FOR: u64 = 500;
/// The calibration is given up after this long, in ms.
const GIVE_UP: u64 = 30_000;

/// The values watched for stillness: the stick axes, then the triggers.
const VALUES: usize = STICK_AXES + TRIGGERS;

/// A running calibration. It is fed the axes' raw values with their time in ms.
#[derive(Debug, Clone)]
pub(crate) struct Calibrator {
    min: i32,
    max: i32,
    /// Each trigger's range, if the controller has it.
    trigger_ranges: [Option<(i32, i32)>; TRIGGERS],
    started: Option<u64>,
    phase: Phase,
    /// The values since the last move, lowest and highest, and since when.
    still: Option<(u64, [i32; VALUES], [i32; VALUES])>,
    seen: [StickAxis; STICK_AXES],
    now: [i32; STICK_AXES],
    triggers: [TriggerAxis; TRIGGERS],
    pulled: [i32; TRIGGERS],
}

/// What a sample did to a calibration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Going(Progress),
    Done(Calibration),
    /// Given up, because the sticks and triggers weren't let go, turned or pulled in time.
    Failed,
}

impl Calibrator {
    /// A calibration of sticks whose range is `min`..`max`, and triggers with `trigger_ranges` (none for a
    /// trigger the controller doesn't have).
    pub(crate) fn new(min: i32, max: i32, trigger_ranges: [Option<(i32, i32)>; TRIGGERS]) -> Calibrator {
        let mid = (min + max) / 2;
        let axis = StickAxis { low: mid, centre: mid, high: mid };
        let bottom = trigger_ranges.map(|r| r.map_or(0, |(min, _)| min));
        Calibrator {
            min,
            max,
            trigger_ranges,
            started: None,
            phase: Phase::LetGo,
            still: None,
            seen: [axis; STICK_AXES],
            now: [mid; STICK_AXES],
            triggers: bottom.map(|b| TriggerAxis { rest: b, full: b }),
            pulled: bottom,
        }
    }

    /// The stick axes' raw values `now` and the triggers' `pulled`, at `at` ms.
    pub(crate) fn sample(&mut self, now: [i32; STICK_AXES], pulled: [i32; TRIGGERS], at: u64) -> Step {
        let started = *self.started.get_or_insert(at);
        self.now = now;
        self.pulled = pulled;
        let mut values = [0; VALUES];
        for (v, &n) in values.iter_mut().zip(now.iter().chain(pulled.iter())) {
            *v = n;
        }
        let limits = self.still_limits();
        // How long everything has been still, meaning every value within its limit over that time.
        let still_for = match &mut self.still {
            Some((since, low, high)) => {
                let wide = values.iter().zip(low.iter_mut().zip(high.iter_mut())).zip(limits.iter()).any(|((&v, (l, h)), &limit)| {
                    *l = (*l).min(v);
                    *h = (*h).max(v);
                    (*h - *l) as f32 > limit
                });
                if wide {
                    self.still = Some((at, values, values));
                    0
                } else {
                    at - *since
                }
            }
            None => {
                self.still = Some((at, values, values));
                0
            }
        };
        match self.phase {
            Phase::LetGo if still_for >= CENTRE_FOR => {
                for (a, &v) in self.seen.iter_mut().zip(now.iter()) {
                    *a = StickAxis { low: v, centre: v, high: v };
                }
                // A trigger rests at the lowest it read while still: a released trigger settles anywhere
                // a little above that.
                let lows = self.still.map_or(values, |(_, low, _)| low);
                for (t, &low) in self.triggers.iter_mut().zip(lows.iter().skip(STICK_AXES)) {
                    *t = TriggerAxis { rest: low, full: low };
                }
                self.phase = Phase::Turn;
            }
            Phase::LetGo => {}
            Phase::Turn => {
                self.widen();
                let mid = (self.min + self.max) / 2;
                let reach =
                    |a: &StickAxis| (a.high - a.centre) as f32 >= (self.max - mid) as f32 * FAR && (a.centre - a.low) as f32 >= (mid - self.min) as f32 * FAR;
                if self.seen.iter().all(reach) {
                    self.phase = Phase::Pull;
                }
            }
            Phase::Pull => {
                self.widen();
                let pulled =
                    |(t, range): (&TriggerAxis, &Option<(i32, i32)>)| range.is_none_or(|(_, max)| (t.full - t.rest) as f32 >= (max - t.rest) as f32 * PULLED);
                if self.triggers.iter().zip(self.trigger_ranges.iter()).all(pulled) {
                    self.phase = Phase::Release;
                    self.still = Some((at, values, values));
                }
            }
            // Still widening, since the pull goes on past the threshold, out to the end.
            Phase::Release if still_for >= DONE_FOR => return Step::Done(Calibration { sticks: self.seen, triggers: self.triggers }),
            Phase::Release => self.widen(),
        }
        if at.saturating_sub(started) > GIVE_UP {
            return Step::Failed;
        }
        Step::Going(self.progress())
    }

    /// How far each value may move and still count as still.
    fn still_limits(&self) -> [f32; VALUES] {
        let stick = (self.max - self.min) as f32 / 2.0 * STILL;
        let mut limits = [stick; VALUES];
        for (l, r) in limits.iter_mut().skip(STICK_AXES).zip(self.trigger_ranges.iter()) {
            *l = r.map_or(0.0, |(min, max)| (max - min) as f32 * STILL);
        }
        limits
    }

    /// Widens the stick extremes and the triggers' rests and full pulls out to the values now.
    fn widen(&mut self) {
        for (a, &v) in self.seen.iter_mut().zip(self.now.iter()) {
            a.low = a.low.min(v);
            a.high = a.high.max(v);
        }
        for (t, &v) in self.triggers.iter_mut().zip(self.pulled.iter()) {
            t.rest = t.rest.min(v);
            t.full = t.full.max(v);
        }
    }

    fn progress(&self) -> Progress {
        Progress {
            phase: self.phase,
            now: self.now,
            seen: self.seen,
            min: self.min,
            max: self.max,
            pulled: self.pulled,
            triggers: self.triggers,
            trigger_ranges: self.trigger_ranges.map(|r| r.unwrap_or((0, 0))),
        }
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;

    /// The Thor's: sticks ±1024, triggers 0..1552.
    fn thor() -> Calibrator {
        Calibrator::new(-1024, 1024, [Some((0, 1552)); TRIGGERS])
    }

    /// Feeds `c` the same values every 10 ms for `ms`, starting at `at`. Returns the last step.
    fn hold(c: &mut Calibrator, now: [i32; STICK_AXES], pulled: [i32; TRIGGERS], at: &mut u64, ms: u64) -> Step {
        let mut step = Step::Failed;
        for _ in 0..ms / 10 {
            step = c.sample(now, pulled, *at);
            *at += 10;
        }
        step
    }

    /// The sticks turned around their edges from `rest`, with the triggers at `pulled`.
    fn turn(c: &mut Calibrator, pulled: [i32; TRIGGERS], at: &mut u64) {
        for (x, y) in [(800, 0), (-700, 0), (0, 900), (0, -750)] {
            hold(c, [x, y, x, y], pulled, at, 100);
        }
    }

    #[test]
    fn let_go_turned_around_pulled_then_let_go_calibrates() {
        let mut c = thor();
        let mut at = 0;
        let rest = [20, -15, 5, 0];
        // The Thor's triggers at rest: the left one scattering between 145 and 156, the right at 71.
        hold(&mut c, rest, [156, 71], &mut at, 300);
        hold(&mut c, rest, [145, 71], &mut at, 300);
        let Step::Going(p) = hold(&mut c, rest, [150, 71], &mut at, 500) else { panic!("going") };
        assert_eq!(p.phase, Phase::Turn, "a still second: the centres and rests");
        assert_eq!(p.triggers.map(|t| t.rest), [145, 71], "each trigger's lowest");
        turn(&mut c, [150, 71], &mut at);
        let Step::Going(p) = hold(&mut c, [900, 0, 900, 0], [150, 71], &mut at, 100) else { panic!("going") };
        assert_eq!(p.phase, Phase::Pull, "every axis far each way");
        assert_eq!(p.seen[0].high, 900, "and still widening past it");
        let Step::Going(p) = hold(&mut c, rest, [1552, 71], &mut at, 100) else { panic!("going") };
        assert_eq!(p.phase, Phase::Pull, "one trigger pulled");
        let Step::Going(p) = hold(&mut c, rest, [150, 1400], &mut at, 100) else { panic!("going") };
        assert_eq!(p.phase, Phase::Release, "both pulled");
        hold(&mut c, rest, [150, 1552], &mut at, 100);
        let Step::Done(s) = hold(&mut c, rest, [150, 75], &mut at, 600) else { panic!("done") };
        assert_eq!(s.sticks[0], StickAxis { low: -700, centre: 20, high: 900 });
        assert_eq!(s.sticks[1], StickAxis { low: -750, centre: -15, high: 900 });
        assert_eq!(s.triggers, [TriggerAxis { rest: 145, full: 1552 }, TriggerAxis { rest: 71, full: 1552 }], "the full pulls past the threshold");
        assert_eq!(s.correct_trigger(0, 156, 0, 1552), 0, "the left trigger released");
    }

    /// A controller without triggers isn't asked to pull them, and its calibration leaves them alone.
    #[test]
    fn a_controller_without_triggers_skips_the_pulls() {
        let mut c = Calibrator::new(-1024, 1024, [None; TRIGGERS]);
        let mut at = 0;
        hold(&mut c, [0; STICK_AXES], [0; TRIGGERS], &mut at, 1_100);
        turn(&mut c, [0; TRIGGERS], &mut at);
        let Step::Going(p) = hold(&mut c, [0; STICK_AXES], [0; TRIGGERS], &mut at, 10) else { panic!("going") };
        assert_eq!(p.phase, Phase::Release);
        let Step::Done(s) = hold(&mut c, [0; STICK_AXES], [0; TRIGGERS], &mut at, 600) else { panic!("done") };
        assert_eq!(s.correct_trigger(0, 40, 0, 255), 40, "none recorded: as it is");
    }

    #[test]
    fn not_turned_far_enough_in_time_fails() {
        let mut c = thor();
        let mut at = 0;
        hold(&mut c, [0; STICK_AXES], [0; TRIGGERS], &mut at, 1_100);
        // Only a little each way.
        let mut step = Step::Failed;
        while at < 31_000 {
            step = hold(&mut c, [200, -200, 200, -200], [0; TRIGGERS], &mut at, 100);
            hold(&mut c, [-200, 200, -200, 200], [0; TRIGGERS], &mut at, 100);
        }
        assert_eq!(step, Step::Failed);
    }

    #[test]
    fn not_pulled_far_enough_in_time_fails() {
        let mut c = thor();
        let mut at = 0;
        hold(&mut c, [0; STICK_AXES], [150, 71], &mut at, 1_100);
        turn(&mut c, [150, 71], &mut at);
        let mut step = Step::Failed;
        while at < 31_000 {
            step = hold(&mut c, [0; STICK_AXES], [800, 800], &mut at, 100);
        }
        assert_eq!(step, Step::Failed, "halfway isn't a full pull");
    }

    #[test]
    fn moving_sticks_or_triggers_keep_it_from_taking_the_rests() {
        for (stick, trigger) in [(300, 150), (0, 1000)] {
            let mut c = thor();
            let mut at = 0;
            for i in 0..200 {
                let (s, t) = if i % 2 == 0 { (stick, trigger) } else { (-stick, 150) };
                if let Step::Going(p) = c.sample([s, 0, 0, 0], [t, 71], at) {
                    assert_eq!(p.phase, Phase::LetGo);
                }
                at += 10;
            }
        }
    }
}
