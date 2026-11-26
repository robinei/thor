//! Controller calibration: the sticks and the triggers.
//!
//! For each stick axis it records the centre, where the axis rests on this controller, and the extremes,
//! how far it goes each way. These vary from unit to unit: PB-OS found the Thor's travel between about 600
//! and 2000 counts from the centre. For each trigger it records where it rests and how far a full pull
//! goes: the Thor's triggers, 0..1552, rest at about 145 (left) and 71 (right) and never read 0, so a game
//! would see them half pressed.
//!
//! Raw values are mapped through them to the range the controller reports ([`Calibration::correct_stick`],
//! [`Calibration::correct_trigger`]) before anything reads them. When an axis goes past what was recorded,
//! the record widens ([`Calibration::widen_stick`], [`Calibration::widen_trigger`]).
//!
//! The pad thread runs a calibration (`clamshell_system`'s `input::pad::calibrator`) and sends its
//! [`Progress`] to show and the [`Calibration`] it ends with.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The number of stick axes: the left stick's x and y, and the right stick's x and y.
pub const STICK_AXES: usize = 4;
/// The number of triggers: the left one, then the right one.
pub const TRIGGERS: usize = 2;

/// The band above a trigger's rest that still reads as released, in percent of the controller's range.
/// After a release the Thor's triggers settle anywhere within about 11 counts of their lowest reading
/// (145 to 156 of 1552 on the left, 71 to 80 on the right), about 0.7% of the range. 2% (31 counts there)
/// covers that with room for a unit that scatters more, and takes little off the pull.
pub const REST_BAND: i64 = 2;

/// One stick axis' raw values: how far it goes down, where it rests, and how far it goes up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StickAxis {
    pub low: i32,
    pub centre: i32,
    pub high: i32,
}

/// One trigger's raw values: where it rests and how far a full pull goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TriggerAxis {
    pub rest: i32,
    pub full: i32,
}

/// A controller's sticks and triggers, calibrated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calibration {
    pub sticks: [StickAxis; STICK_AXES],
    pub triggers: [TriggerAxis; TRIGGERS],
}

/// The calibrations, by controller name.
pub type Calibrations = BTreeMap<String, Calibration>;

impl Calibration {
    /// Maps stick axis `i`'s raw `value` into the controller's range, `min`..`max`, centred on its middle.
    /// The centre maps to the middle and each extreme to its end, and the result is clamped. (Worked out
    /// in i64: a calibration is read from a file, and any i32 may be in it.)
    pub fn correct_stick(&self, i: usize, value: i32, min: i32, max: i32) -> i32 {
        let Some(a) = self.sticks.get(i) else { return value };
        let [value, min, max, low, centre, high] = [value, min, max, a.low, a.centre, a.high].map(i64::from);
        let mid = (min + max) / 2;
        let (span, out) = if value >= centre { (high - centre, max - mid) } else { (centre - low, mid - min) };
        if span <= 0 {
            return i32::try_from(value).unwrap_or_default();
        }
        let scaled = (mid + (value - centre) * out / span).clamp(min, max);
        i32::try_from(scaled).unwrap_or_default()
    }

    /// Maps trigger `i`'s raw `value` into the controller's range, `min`..`max`. Up to the rest and its
    /// band ([`REST_BAND`]) it is `min`, at the full pull `max`, in proportion between, and clamped. A
    /// trigger whose full pull isn't past its band (one the controller doesn't have) is as it is.
    pub fn correct_trigger(&self, i: usize, value: i32, min: i32, max: i32) -> i32 {
        let Some(t) = self.triggers.get(i) else { return value };
        let [value, min, max, rest, full] = [value, min, max, t.rest, t.full].map(i64::from);
        let start = rest + (max - min) * REST_BAND / 100;
        if full <= start {
            return i32::try_from(value).unwrap_or_default();
        }
        let scaled = (min + (value - start) * (max - min) / (full - start)).clamp(min, max);
        i32::try_from(scaled).unwrap_or_default()
    }

    /// Stick axis `i` went to `value`. If that is past an extreme, the extreme moves out to it, for a stick
    /// that goes further than when it was calibrated. Returns whether it moved.
    pub fn widen_stick(&mut self, i: usize, value: i32) -> bool {
        let Some(a) = self.sticks.get_mut(i) else { return false };
        if value > a.high {
            a.high = value;
        } else if value < a.low {
            a.low = value;
        } else {
            return false;
        }
        true
    }

    /// Trigger `i` went to `value`. Below its rest, the rest moves down to it; past its full pull, the full
    /// pull moves up to it. Returns whether either moved.
    pub fn widen_trigger(&mut self, i: usize, value: i32) -> bool {
        let Some(t) = self.triggers.get_mut(i) else { return false };
        if value > t.full {
            t.full = value;
        } else if value < t.rest {
            t.rest = value;
        } else {
            return false;
        }
        true
    }
}

/// Where a calibration is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// Waiting for the sticks and triggers to rest, to take the centres and the rests.
    #[default]
    LetGo,
    /// The centres are taken, and the sticks are being turned around their edges.
    Turn,
    /// Every stick axis has been turned far each way, and the triggers are being pulled.
    Pull,
    /// The triggers have been pulled all the way. Let go to finish.
    Release,
}

/// What a calibration shows while it runs: the phase, the stick axes as they are, the ranges reached, and
/// the controller's range to draw them in; then the same for the triggers, a trigger the controller
/// doesn't have with an empty range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Progress {
    pub phase: Phase,
    pub now: [i32; STICK_AXES],
    pub seen: [StickAxis; STICK_AXES],
    pub min: i32,
    pub max: i32,
    pub pulled: [i32; TRIGGERS],
    pub triggers: [TriggerAxis; TRIGGERS],
    pub trigger_ranges: [(i32, i32); TRIGGERS],
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNPULLED: [TriggerAxis; TRIGGERS] = [TriggerAxis { rest: 0, full: 0 }; TRIGGERS];

    #[test]
    fn a_raw_stick_value_maps_through_its_centre_and_extremes() {
        let s = Calibration { sticks: [StickAxis { low: -800, centre: 30, high: 900 }; STICK_AXES], triggers: UNPULLED };
        assert_eq!(s.correct_stick(0, 30, -1024, 1024), 0, "the centre to the middle");
        assert_eq!(s.correct_stick(0, 900, -1024, 1024), 1024, "the high extreme to the end");
        assert_eq!(s.correct_stick(0, -800, -1024, 1024), -1024);
        assert_eq!(s.correct_stick(0, 1300, -1024, 1024), 1024, "past it: clamped");
        assert_eq!(s.correct_stick(0, 465, -1024, 1024), 512, "halfway");
        assert_eq!(s.correct_stick(9, 465, -1024, 1024), 465, "no such axis: as it is");
        let wide = Calibration { sticks: [StickAxis { low: i32::MIN, centre: i32::MAX, high: i32::MAX }; STICK_AXES], triggers: UNPULLED };
        assert_eq!(wide.correct_stick(0, i32::MIN, i32::MIN, i32::MAX), i32::MIN, "the whole of i32: no overflow");
    }

    #[test]
    fn a_stick_extreme_passed_widens() {
        let mut s = Calibration { sticks: [StickAxis { low: -800, centre: 0, high: 800 }; STICK_AXES], triggers: UNPULLED };
        assert!(s.widen_stick(1, 950));
        assert_eq!(s.sticks[1].high, 950);
        assert!(!s.widen_stick(1, 100), "within: nothing");
        assert!(s.widen_stick(1, -900));
        assert_eq!(s.sticks[1].low, -900);
    }

    /// The Thor's triggers, 0..1552, resting at 145 (left) and 71 (right): released they read 0 through
    /// the scatter after a release, and a full pull reads the top.
    #[test]
    fn a_trigger_reads_its_minimum_at_rest_and_its_maximum_at_a_full_pull() {
        let thor = [TriggerAxis { rest: 145, full: 1552 }, TriggerAxis { rest: 71, full: 1552 }];
        let c = Calibration { sticks: [StickAxis::default(); STICK_AXES], triggers: thor };
        for v in 145..=156 {
            assert_eq!(c.correct_trigger(0, v, 0, 1552), 0, "left at {v}: released");
        }
        for v in 71..=80 {
            assert_eq!(c.correct_trigger(1, v, 0, 1552), 0, "right at {v}: released");
        }
        assert_eq!(c.correct_trigger(0, 176, 0, 1552), 0, "the top of the band");
        assert!(c.correct_trigger(0, 180, 0, 1552) > 0, "past it: pulled");
        assert_eq!(c.correct_trigger(0, 1552, 0, 1552), 1552);
        assert_eq!(c.correct_trigger(1, 1552, 0, 1552), 1552);
        assert_eq!(c.correct_trigger(0, 864, 0, 1552), 776, "halfway from the band to the full pull: half");
        assert_eq!(c.correct_trigger(0, 100, 0, 1552), 0, "below the rest: clamped");
        assert_eq!(c.correct_trigger(2, 100, 0, 1552), 100, "no such trigger: as it is");
        assert_eq!(Calibration { triggers: UNPULLED, ..c }.correct_trigger(0, 100, 0, 1552), 100, "none recorded: as it is");
    }

    /// A 0..255 trigger resting at 0 loses only its band, 5 counts, at the bottom.
    #[test]
    fn a_trigger_that_rests_at_its_minimum_keeps_its_range() {
        let c = Calibration { sticks: [StickAxis::default(); STICK_AXES], triggers: [TriggerAxis { rest: 0, full: 255 }; TRIGGERS] };
        assert_eq!(c.correct_trigger(0, 0, 0, 255), 0);
        assert_eq!(c.correct_trigger(0, 5, 0, 255), 0);
        assert!(c.correct_trigger(0, 6, 0, 255) > 0);
        assert_eq!(c.correct_trigger(0, 255, 0, 255), 255);
    }

    #[test]
    fn a_trigger_below_its_rest_or_past_its_full_pull_widens() {
        let mut c = Calibration { sticks: [StickAxis::default(); STICK_AXES], triggers: [TriggerAxis { rest: 150, full: 1500 }; TRIGGERS] };
        assert!(!c.widen_trigger(0, 160), "within: nothing");
        assert!(c.widen_trigger(0, 145));
        assert!(c.widen_trigger(0, 1552));
        assert_eq!(c.triggers[0], TriggerAxis { rest: 145, full: 1552 });
        assert_eq!(c.triggers[1], TriggerAxis { rest: 150, full: 1500 }, "the other as it was");
    }
}
