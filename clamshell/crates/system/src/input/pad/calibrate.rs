//! The sticks' and triggers' calibration in the pad thread (see
//! `clamshell_state::device_view::calibration`; the calibration itself is [`super::calibrator`]).
//!
//! The controller's raw stick and trigger values are corrected through its calibration as they come in
//! ([`Calibration::correct_stick`], [`Calibration::correct_trigger`]), before the router or anything else
//! reads them, in the controller's own range. A value past what was recorded widens the calibration for
//! this session. A controller without a calibration has its values as they are.
//!
//! When a calibration is asked for, it is fed the raw values. The router doesn't get the sticks and
//! triggers in the meantime, so turning and pulling them doesn't move the focus around. The progress is
//! sent about ten times a second, and the result is kept and sent.

use std::time::{Duration, Instant};

use clamshell_state::device_view::calibration::{Calibration, STICK_AXES, TRIGGERS};
use evdev::AbsoluteAxisCode;

use super::calibrator::{Calibrator, Step};
use super::route::PadSnapshot;
use crate::os::evdev::{Range, Raw};

/// The sticks' axes in the calibration's order: the left stick's x and y, then the right stick's.
const STICK_CODES: [AbsoluteAxisCode; STICK_AXES] = [AbsoluteAxisCode::ABS_X, AbsoluteAxisCode::ABS_Y, AbsoluteAxisCode::ABS_RX, AbsoluteAxisCode::ABS_RY];
/// The triggers in the calibration's order: the left one, then the right one.
const TRIGGER_CODES: [AbsoluteAxisCode; TRIGGERS] = [AbsoluteAxisCode::ABS_Z, AbsoluteAxisCode::ABS_RZ];
/// How often a calibration's progress is sent.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);
/// How often the pad thread wakes to sample the sticks and triggers during a calibration, so the seconds
/// held still count even when they send nothing.
const SAMPLE_EVERY: Duration = Duration::from_millis(30);

/// A calibrated axis: stick axis `i` or trigger `i`.
#[derive(Clone, Copy)]
enum Slot {
    Stick(usize),
    Trigger(usize),
}

fn slot(code: AbsoluteAxisCode) -> Option<Slot> {
    STICK_CODES.iter().position(|&c| c == code).map(Slot::Stick).or_else(|| TRIGGER_CODES.iter().position(|&c| c == code).map(Slot::Trigger))
}

/// A controller's sticks and triggers: their ranges and current raw values, their calibration if any,
/// and any calibration in progress.
pub(crate) struct Correction {
    range: Range,
    /// Each trigger's range, if the controller has it.
    trigger_ranges: [Option<Range>; TRIGGERS],
    raw: [i32; STICK_AXES],
    pulled: [i32; TRIGGERS],
    pub(crate) calibration: Option<Calibration>,
    calibrating: Option<Calibrating>,
}

/// A calibration in progress: the calibrator, when it started, and when its progress was last sent.
struct Calibrating {
    calibrator: Calibrator,
    started: Instant,
    reported: Instant,
}

/// What a calibration said.
pub(crate) enum Said {
    Progress(clamshell_state::device_view::calibration::Progress),
    Done(Option<Calibration>),
}

impl Correction {
    /// The state for a controller whose sticks' range is `range` and triggers' `trigger_ranges`, with its
    /// current axes in `snapshot` and its calibration in `calibration`. The snapshot's stick and trigger
    /// values are corrected.
    pub(crate) fn new(range: Range, trigger_ranges: [Option<Range>; TRIGGERS], calibration: Option<Calibration>, snapshot: &mut PadSnapshot) -> Correction {
        let raw = STICK_CODES.map(|c| snapshot.value(c).unwrap_or(range.middle()));
        let pulled = TRIGGER_CODES.map(|c| snapshot.value(c).unwrap_or(0));
        let state = Correction { range, trigger_ranges, raw, pulled, calibration, calibrating: None };
        let values = STICK_CODES.iter().zip(raw).enumerate().map(|(i, (&c, v))| (c, Slot::Stick(i), v));
        let triggers = TRIGGER_CODES.iter().zip(pulled).enumerate().map(|(i, (&c, v))| (c, Slot::Trigger(i), v));
        for (code, slot, v) in values.chain(triggers) {
            if snapshot.value(code).is_some() {
                snapshot.update(Raw::abs(code, state.corrected(slot, v)));
            }
        }
        state
    }

    /// Whether a calibration is in progress.
    pub(crate) fn calibrating(&self) -> bool {
        self.calibrating.is_some()
    }

    fn corrected(&self, slot: Slot, v: i32) -> i32 {
        let Some(c) = self.calibration else { return v };
        match slot {
            Slot::Stick(i) => c.correct_stick(i, v, self.range.min, self.range.max),
            Slot::Trigger(i) => match self.trigger_ranges.get(i).copied().flatten() {
                Some(r) => c.correct_trigger(i, v, r.min, r.max),
                None => v,
            },
        }
    }

    /// Starts a calibration now.
    pub(crate) fn calibrate(&mut self, now: Instant) {
        let triggers = self.trigger_ranges.map(|r| r.map(|r| (r.min, r.max)));
        self.calibrating = Some(Calibrating { calibrator: Calibrator::new(self.range.min, self.range.max, triggers), started: now, reported: now });
    }

    /// Takes the stick and trigger events from the controller's events. Their raw values are kept and the
    /// events are corrected, with a value past what was recorded widening the calibration. During a
    /// calibration the events are taken out instead. Other events stay.
    pub(crate) fn take(&mut self, raws: &mut Vec<Raw>) {
        let calibrating = self.calibrating.is_some();
        raws.retain_mut(|r| {
            let Some((code, value)) = r.as_abs() else { return true };
            let Some(slot) = slot(code) else { return true };
            let kept = match slot {
                Slot::Stick(i) => self.raw.get_mut(i),
                Slot::Trigger(i) => self.pulled.get_mut(i),
            };
            if let Some(kept) = kept {
                *kept = value;
            }
            if calibrating {
                return false;
            }
            if let Some(c) = self.calibration.as_mut() {
                match slot {
                    Slot::Stick(i) => c.widen_stick(i, value),
                    Slot::Trigger(i) => c.widen_trigger(i, value),
                };
            }
            *r = Raw::abs(code, self.corrected(slot, value));
            true
        });
    }

    /// Steps a calibration in progress at `now`. Returns what it says, which is progress now and then or
    /// its end, and when to look again.
    pub(crate) fn step(&mut self, now: Instant) -> (Option<Said>, Option<Instant>) {
        let Some(Calibrating { calibrator, started, reported }) = self.calibrating.as_mut() else { return (None, None) };
        let ms = u64::try_from(now.saturating_duration_since(*started).as_millis()).unwrap_or(u64::MAX);
        match calibrator.sample(self.raw, self.pulled, ms) {
            Step::Going(p) => {
                let said = (now >= *reported + PROGRESS_EVERY).then(|| {
                    *reported = now;
                    Said::Progress(p)
                });
                (said, Some(now + SAMPLE_EVERY))
            }
            Step::Done(calibration) => {
                self.calibrating = None;
                self.calibration = Some(calibration);
                (Some(Said::Done(Some(calibration))), None)
            }
            Step::Failed => {
                self.calibrating = None;
                (Some(Said::Done(None)), None)
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::input::pad::merge::Normalise;
    use clamshell_state::device_view::calibration::{StickAxis, TriggerAxis};

    const Z: AbsoluteAxisCode = AbsoluteAxisCode::ABS_Z;
    const RZ: AbsoluteAxisCode = AbsoluteAxisCode::ABS_RZ;
    /// The Thor's triggers' range.
    const THOR_TRIGGER: Range = Range { min: 0, max: 1552 };

    fn state(calibration: Option<Calibration>) -> Correction {
        let axes = STICK_CODES.iter().chain(&TRIGGER_CODES).map(|&code| super::super::route::Axis { code, value: 0, rest: 0 }).collect();
        Correction::new(Range { min: -1024, max: 1024 }, [Some(THOR_TRIGGER); TRIGGERS], calibration, &mut PadSnapshot::new(axes))
    }

    /// The Thor's: its triggers resting at 145 and 71.
    fn thor() -> Calibration {
        Calibration {
            sticks: [StickAxis { low: -800, centre: 20, high: 820 }; STICK_AXES],
            triggers: [TriggerAxis { rest: 145, full: 1552 }, TriggerAxis { rest: 71, full: 1552 }],
        }
    }

    /// `raw` through the correction and then into the virtual pad's terms, as the pad thread reads it.
    fn on_the_pad(s: &mut Correction, n: &Normalise, raw: Raw) -> Option<i32> {
        let mut raws = vec![raw];
        s.take(&mut raws);
        n.raw(*raws.first()?).map(|r| r.value)
    }

    #[test]
    fn stick_and_trigger_values_are_corrected_and_the_rest_left_alone() {
        let mut s = state(Some(thor()));
        let mut raws =
            vec![Raw::abs(AbsoluteAxisCode::ABS_X, 820), Raw::abs(Z, 145), Raw::abs(AbsoluteAxisCode::ABS_RY, 20), Raw::abs(AbsoluteAxisCode::ABS_HAT0X, 1)];
        s.take(&mut raws);
        assert_eq!(
            raws,
            vec![Raw::abs(AbsoluteAxisCode::ABS_X, 1024), Raw::abs(Z, 0), Raw::abs(AbsoluteAxisCode::ABS_RY, 0), Raw::abs(AbsoluteAxisCode::ABS_HAT0X, 1)]
        );
        // A value past the extreme widens it, so the next value there maps to the end.
        let mut raws = vec![Raw::abs(AbsoluteAxisCode::ABS_X, 900), Raw::abs(RZ, 60)];
        s.take(&mut raws);
        assert_eq!(s.calibration.unwrap().sticks[0].high, 900);
        assert_eq!(s.calibration.unwrap().triggers[1].rest, 60, "a trigger below its rest lowers it");
    }

    /// On the Thor, calibrated, the virtual pad's triggers read 0 at rest, through the scatter after a
    /// release, and 255 at a full pull.
    #[test]
    fn the_thors_triggers_read_0_released_and_255_pulled() {
        let mut s = state(Some(thor()));
        let n = Normalise::new([(Z, THOR_TRIGGER), (RZ, THOR_TRIGGER)], false);
        for v in [145, 150, 156, 148] {
            assert_eq!(on_the_pad(&mut s, &n, Raw::abs(Z, v)), Some(0), "left at {v}");
        }
        for v in [71, 80, 74] {
            assert_eq!(on_the_pad(&mut s, &n, Raw::abs(RZ, v)), Some(0), "right at {v}");
        }
        assert_eq!(on_the_pad(&mut s, &n, Raw::abs(Z, 1552)), Some(255));
        assert_eq!(on_the_pad(&mut s, &n, Raw::abs(RZ, 1552)), Some(255));
        // Uncalibrated, as before: the rest is a pull.
        let mut s = state(None);
        assert_eq!(on_the_pad(&mut s, &n, Raw::abs(Z, 145)), Some(23));
    }

    /// A 0..255 controller whose triggers rest at 0, uncalibrated, reads as it did.
    #[test]
    fn an_uncalibrated_trigger_is_as_it_is() {
        let range = Range { min: 0, max: 255 };
        let axes = TRIGGER_CODES.iter().map(|&code| super::super::route::Axis { code, value: 0, rest: 0 }).collect();
        let mut s = Correction::new(Range::STICK, [Some(range); TRIGGERS], None, &mut PadSnapshot::new(axes));
        let n = Normalise::new([(Z, range), (RZ, range)], false);
        for v in [0, 1, 5, 128, 255] {
            assert_eq!(on_the_pad(&mut s, &n, Raw::abs(Z, v)), Some(v));
        }
    }

    #[test]
    fn the_snapshot_at_the_start_is_corrected() {
        let axes = [(Z, 150), (RZ, 75), (AbsoluteAxisCode::ABS_X, 20)].map(|(code, value)| super::super::route::Axis { code, value, rest: value });
        let mut snapshot = PadSnapshot::new(axes.to_vec());
        Correction::new(Range { min: -1024, max: 1024 }, [Some(THOR_TRIGGER); TRIGGERS], Some(thor()), &mut snapshot);
        assert_eq!([Z, RZ, AbsoluteAxisCode::ABS_X].map(|c| snapshot.value(c)), [Some(0), Some(0), Some(0)]);
        assert_eq!(snapshot.value(AbsoluteAxisCode::ABS_Y), None, "an axis it doesn't have stays out");
    }

    #[test]
    fn uncalibrated_values_pass_as_they_are() {
        let mut s = state(None);
        let mut raws = vec![Raw::abs(AbsoluteAxisCode::ABS_X, 777), Raw::abs(Z, 145)];
        s.take(&mut raws);
        assert_eq!(raws, vec![Raw::abs(AbsoluteAxisCode::ABS_X, 777), Raw::abs(Z, 145)]);
    }

    #[test]
    fn a_calibration_takes_the_sticks_and_triggers_from_the_router_and_reports_its_end() {
        let mut s = state(None);
        let t0 = Instant::now();
        s.calibrate(t0);
        let mut raws = vec![Raw::abs(AbsoluteAxisCode::ABS_X, 10), Raw::abs(Z, 300), Raw::abs(AbsoluteAxisCode::ABS_HAT0X, 1)];
        s.take(&mut raws);
        assert_eq!(raws, vec![Raw::abs(AbsoluteAxisCode::ABS_HAT0X, 1)], "the sticks and triggers the calibration's alone");
        // Let go for a second, push each stick to each side, pull each trigger, then let go again.
        let mut at = t0;
        let mut feed = |s: &mut Correction, v: [i32; 4], t: [i32; 2], ms: u64| -> Option<Said> {
            let mut last = None;
            for _ in 0..ms / 30 {
                let sticks = STICK_CODES.iter().zip(v).map(|(&c, v)| Raw::abs(c, v));
                let mut raws: Vec<Raw> = sticks.chain(TRIGGER_CODES.iter().zip(t).map(|(&c, v)| Raw::abs(c, v))).collect();
                s.take(&mut raws);
                at += Duration::from_millis(30);
                if let (Some(said), _) = s.step(at) {
                    last = Some(said);
                }
            }
            last
        };
        feed(&mut s, [0; 4], [145, 71], 1_100);
        for (x, y) in [(800, 0), (-800, 0), (0, 800), (0, -800)] {
            feed(&mut s, [x, y, x, y], [145, 71], 150);
        }
        feed(&mut s, [0; 4], [1552, 1552], 150);
        let said = feed(&mut s, [0; 4], [150, 75], 700);
        assert!(matches!(said, Some(Said::Done(Some(_)))), "calibrated");
        assert!(!s.calibrating());
        assert_eq!(
            s.calibration.unwrap().triggers,
            [TriggerAxis { rest: 145, full: 1552 }, TriggerAxis { rest: 71, full: 1552 }],
            "and kept for the controller"
        );
    }
}
