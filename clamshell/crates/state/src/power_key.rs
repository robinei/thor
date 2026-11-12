//! The power key. With the screens on, a press puts the device to sleep, as the Power tab's Sleep does.
//! With them off, by idle or by the Screens off button, a press only brings them back and never sleeps,
//! so a press meant to turn the screens on can't put an awake device to sleep.
//!
//! The press is acted on as it is released, by how the screens were when it came down: the press is
//! input, so the screens may be on again by the release. A release does nothing:
//!
//! - within [`AFTER_RESUME`] of a wake from sleep, so the press that woke the device doesn't put it back
//!   to sleep;
//! - after the key was held [`HOLD`] or longer, since holding it is what turns the device on from
//!   hibernation or off, not a press;
//! - within [`ONCE_WITHIN`] of a release that was acted on, since the key may be on several input devices.
//!
//! With the lid closed the key does nothing, not even light the screens: the lid covers it, so a press is
//! most likely in a bag. A press that came down before the closing does nothing either.
//!
//! Every release says in the log what it did and why, with the screens' idle stage at the press.
//!
//! ClamShell takes the key from logind with a `handle-power-key` lock while it reads it, and with it
//! logind's long press: the input watch powers off when the key is held as long as logind's long press
//! (clamshell-system's `power::key`). Without ClamShell, logind handles the key per logind.conf.

use std::time::Duration;

use crate::State;
use crate::idle::Stage;
use crate::out::{LogLevel, Out};
use crate::power::PowerAct;

/// A release within this many seconds of a wake does nothing.
pub const AFTER_RESUME: u64 = 3;
/// A release within this many seconds of one acted on is the same press, from another device.
pub const ONCE_WITHIN: u64 = 2;
/// A key held this long isn't a press.
pub const HOLD: Duration = Duration::from_secs(1);
/// What the key does, as Help says it beside the buttons. A `\n` starts a line of its own.
pub const SAYS: &str = "sleep; with the screens off,\nwake them; hold 5 s to\npower off";

/// The power key, as the input watch reads it while ClamShell holds it from logind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerKeyEvent {
    /// It came down.
    Pressed,
    /// It came up after being down for `held`.
    Released { held: Duration },
}

/// The press now down.
#[derive(Debug, Clone, Copy)]
struct Down {
    at: u64,
    /// The idle stage then.
    stage: Stage,
    /// The Screens off button had turned the screens off.
    turned_off: bool,
}

impl Down {
    fn dark(self) -> bool {
        self.stage >= Stage::Off || self.turned_off
    }
}

/// What a release does, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Release {
    /// A press with the screens on: it sleeps.
    Sleeps,
    /// Its press wasn't seen, such as one that came down before ClamShell started.
    Unseen,
    /// Within [`AFTER_RESUME`] of a wake.
    AfterResume,
    /// Held [`HOLD`] or longer.
    Held,
    /// Within [`ONCE_WITHIN`] of a release acted on: the same press, from another device.
    Again,
    /// The screens were dark at the press: it only lit them.
    Dark,
}

impl Release {
    /// The reason, for the log.
    fn says(self) -> &'static str {
        match self {
            Release::Sleeps => "sleep",
            Release::Unseen => "nothing: its press wasn't seen",
            Release::AfterResume => "nothing: just after a wake",
            Release::Held => "nothing: held, not pressed",
            Release::Again => "nothing: the same press as the last, from another device",
            Release::Dark => "nothing more: the screens were dark, and it lit them",
        }
    }
}

#[derive(Debug, Default)]
pub struct PowerKey {
    /// The press now down.
    down: Option<Down>,
    /// When a release was last acted on.
    acted_at: Option<u64>,
    /// When the device last woke from sleep.
    resumed_at: Option<u64>,
}

impl PowerKey {
    /// The key came down at `now`, with the screens at idle `stage` and `turned_off` by the Screens off
    /// button or not. The same press from another device, within [`ONCE_WITHIN`], keeps the first one's
    /// screens: by then the first has lit them.
    pub(crate) fn pressed(&mut self, stage: Stage, turned_off: bool, now: u64) {
        if self.down.is_none_or(|d| now >= d.at + ONCE_WITHIN) {
            self.down = Some(Down { at: now, stage, turned_off });
        }
    }

    /// The press now down is forgotten, as the lid closed.
    fn forget(&mut self) {
        self.down = None;
    }

    /// The device woke from sleep at `now`.
    pub(crate) fn resumed(&mut self, now: u64) {
        self.resumed_at = Some(now);
    }

    /// The key came up at `now` after `held`: what that does, and the press it ends.
    fn released(&mut self, held: Duration, now: u64) -> (Release, Option<Down>) {
        let Some(down) = self.down.take() else {
            return (Release::Unseen, None);
        };
        let release = if self.resumed_at.is_some_and(|at| now < at + AFTER_RESUME) {
            Release::AfterResume
        } else if held >= HOLD {
            Release::Held
        } else if self.acted_at.is_some_and(|at| now < at + ONCE_WITHIN) {
            Release::Again
        } else {
            self.acted_at = Some(now);
            if down.dark() { Release::Dark } else { Release::Sleeps }
        };
        (release, Some(down))
    }
}

impl State {
    /// The power key. Its press is input; a release that is a press with the screens on sleeps through the
    /// Power tab's Sleep (see the module doc). Each release is logged with what it did.
    pub(crate) fn on_power_key(&mut self, event: PowerKeyEvent, out: &mut Out) {
        let now = self.clock.mono();
        if self.idle.lid_closed() {
            self.power_key.forget();
            if let PowerKeyEvent::Released { held } = event {
                out.log(LogLevel::Info, format!("power key: up after {} ms: nothing: the lid is closed", held.as_millis()));
            }
            return;
        }
        match event {
            PowerKeyEvent::Pressed => {
                self.power_key.pressed(self.idle.stage(), self.idle.turned_off(), now);
                self.idle.own_input(now);
            }
            PowerKeyEvent::Released { held } => {
                let (release, down) = self.power_key.released(held, now);
                let screens = down.map_or_else(String::new, |d| {
                    let off = if d.turned_off { ", turned off by the Screens off button" } else { "" };
                    format!(", pressed with the screens {:?}{off}", d.stage)
                });
                out.log(LogLevel::Info, format!("power key: up after {} ms{screens}: {}", held.as_millis(), release.says()));
                if release == Release::Sleeps {
                    self.on_power(PowerAct::Sleep, crate::power::Asker::PowerKey, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::idle::{IdleEvent, Stage};
    use crate::testkit::Applied;
    use crate::{Compositor, Effect, Event, Id, Init, PointerEvent};

    const SHORT: Duration = Duration::from_millis(200);

    fn press(s: &mut State, held: Duration) -> Vec<Effect> {
        let mut fx = s.applied(Event::PowerKey(PowerKeyEvent::Pressed));
        fx.extend(s.applied(Event::PowerKey(PowerKeyEvent::Released { held })));
        fx
    }

    fn sleeps(fx: &[Effect]) -> bool {
        fx.contains(&Effect::Power(PowerAct::Sleep))
    }

    /// The device's session, its clock at 1000 and the input devices read.
    fn device() -> State {
        let mut s = State::new(Init { device_session: true, ..crate::testkit::init() });
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s
    }

    /// With the screens on, dimmed too, a press sleeps through the Power tab's Sleep: logind is asked once,
    /// at the release.
    #[test]
    fn with_the_screens_on_a_press_sleeps_at_its_release() {
        let mut s = device();
        assert!(!sleeps(&s.applied(Event::PowerKey(PowerKeyEvent::Pressed))), "not at the press");
        let fx = s.applied(Event::PowerKey(PowerKeyEvent::Released { held: SHORT }));
        assert_eq!(fx.iter().filter(|e| matches!(e, Effect::Power(_))).count(), 1, "{fx:?}");
        assert!(sleeps(&fx));
        s.applied(Event::Resumed);
        s.applied(Event::tick(1100));
        s.applied(Event::tick(1160));
        assert_eq!(s.idle().stage(), Stage::Dimmed);
        assert!(sleeps(&press(&mut s, SHORT)), "dimmed is on");
    }

    /// With the screens off by idle, a press lights them and doesn't sleep, though they are on by its
    /// release.
    #[test]
    fn with_the_screens_off_by_idle_a_press_only_wakes_them() {
        let mut s = device();
        s.applied(Event::tick(1300));
        assert_eq!(s.idle().stage(), Stage::Off);
        let fx = s.applied(Event::PowerKey(PowerKeyEvent::Pressed));
        assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })), "lit at the press: {fx:?}");
        assert_eq!(s.idle().stage(), Stage::Awake);
        assert!(!sleeps(&s.applied(Event::PowerKey(PowerKeyEvent::Released { held: SHORT }))));
        // The next press, with them on, sleeps.
        s.applied(Event::tick(1305));
        assert!(sleeps(&press(&mut s, SHORT)));
    }

    /// With the screens turned off by the Screens off button, the same.
    #[test]
    fn with_the_screens_turned_off_a_press_only_wakes_them() {
        let mut s = device();
        s.applied(PointerEvent::Down(Id::ScreensOff, None).into());
        s.applied(PointerEvent::Activate(Id::ScreensOff).into());
        s.applied(PointerEvent::Up(Id::ScreensOff).into());
        s.applied(Event::tick(1010));
        assert!(s.idle().turned_off());
        let fx = press(&mut s, SHORT);
        assert!(!sleeps(&fx) && fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })), "{fx:?}");
        assert_eq!(s.idle().stage(), Stage::Awake);
    }

    /// The press that woke the device does nothing, nor any within 3 s of the wake; one after that sleeps.
    #[test]
    fn within_three_seconds_of_a_wake_a_press_does_nothing() {
        let mut s = device();
        s.applied(Event::Resumed);
        assert!(!sleeps(&press(&mut s, SHORT)), "the press that woke it");
        s.applied(Event::tick(1002));
        assert!(!sleeps(&press(&mut s, SHORT)));
        s.applied(Event::tick(1003));
        assert!(sleeps(&press(&mut s, SHORT)));
    }

    /// The key on two devices: their presses and releases, in either order, are one press, which sleeps
    /// once. A press 2 s after the one acted on is a press again.
    #[test]
    fn two_releases_within_two_seconds_count_once() {
        let mut s = device();
        let fx = press(&mut s, SHORT);
        assert!(sleeps(&fx));
        assert!(!sleeps(&press(&mut s, SHORT)), "the other device's, in turn");
        s.applied(Event::tick(1001));
        assert!(!sleeps(&press(&mut s, SHORT)), "within 2 s");
        s.applied(Event::tick(1010));
        // Both down, then both up.
        s.applied(Event::PowerKey(PowerKeyEvent::Pressed));
        s.applied(Event::PowerKey(PowerKeyEvent::Pressed));
        let mut fx = s.applied(Event::PowerKey(PowerKeyEvent::Released { held: SHORT }));
        fx.extend(s.applied(Event::PowerKey(PowerKeyEvent::Released { held: SHORT })));
        assert_eq!(fx.iter().filter(|e| matches!(e, Effect::Power(_))).count(), 1, "{fx:?}");
    }

    /// The key on two devices with the screens off: the first press lights them, and the second device's
    /// press, coming after, still counts as on dark screens, so neither release sleeps.
    #[test]
    fn the_second_devices_press_keeps_the_first_ones_dark_screens() {
        let mut s = device();
        s.applied(Event::tick(1300));
        s.applied(Event::PowerKey(PowerKeyEvent::Pressed));
        s.applied(Event::PowerKey(PowerKeyEvent::Pressed));
        assert!(!sleeps(&s.applied(Event::PowerKey(PowerKeyEvent::Released { held: SHORT }))));
        assert!(!sleeps(&s.applied(Event::PowerKey(PowerKeyEvent::Released { held: SHORT }))));
    }

    /// A key held a second or longer isn't a press: its release doesn't sleep, including that of the
    /// long press the input watch powered off at. It doesn't count as the press acted on either.
    #[test]
    fn a_hold_is_not_a_press() {
        let mut s = device();
        assert!(!sleeps(&press(&mut s, HOLD)));
        assert!(!sleeps(&press(&mut s, Duration::from_secs(5))), "the long press");
        assert!(sleeps(&press(&mut s, Duration::from_millis(999))), "a press at once after");
    }

    /// A release without its press, such as one that came down before ClamShell started, does nothing.
    /// A press whose release was missed is replaced by the next one.
    #[test]
    fn a_release_without_its_press_does_nothing() {
        let mut s = device();
        assert!(!sleeps(&s.applied(Event::PowerKey(PowerKeyEvent::Released { held: SHORT }))));
        s.applied(Event::tick(1300));
        s.applied(Event::PowerKey(PowerKeyEvent::Pressed));
        s.applied(Event::tick(1310));
        assert!(sleeps(&press(&mut s, SHORT)), "the press on dark screens, its release missed, is gone");
    }

    /// Outside the device's session, the press says that it didn't sleep, as the Power tab's Sleep does.
    #[test]
    fn outside_the_devices_session_nothing_sleeps() {
        let mut s = crate::testkit::state();
        s.applied(Event::tick(1000));
        let fx = press(&mut s, SHORT);
        assert!(!fx.iter().any(|e| matches!(e, Effect::Power(_))), "{fx:?}");
        assert_eq!(s.bottom().notice().map(|n| &n.what), Some(&crate::bottom::notice::NoticeKind::NotDeviceSession));
    }

    /// With the lid closed a press does nothing: no sleep, the screens stay off, logged. One that came
    /// down before the closing does nothing either. Opened, the key acts again.
    #[test]
    fn with_the_lid_closed_a_press_does_nothing() {
        let mut s = device();
        s.applied(Event::Idle(IdleEvent::Lid(true)));
        log(&mut s);
        let fx = press(&mut s, SHORT);
        assert!(!sleeps(&fx) && !fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: true, .. }))), "{fx:?}");
        assert_eq!(s.idle().stage(), Stage::Off);
        assert_eq!(log(&mut s), ["power key: up after 200 ms: nothing: the lid is closed"]);
        s.applied(Event::Idle(IdleEvent::Lid(false)));
        s.applied(Event::tick(1010));
        s.applied(Event::PowerKey(PowerKeyEvent::Pressed));
        s.applied(Event::Idle(IdleEvent::Lid(true)));
        assert!(!sleeps(&s.applied(Event::PowerKey(PowerKeyEvent::Released { held: SHORT }))), "pressed before the closing");
        s.applied(Event::Idle(IdleEvent::Lid(false)));
        s.applied(Event::tick(1020));
        assert!(sleeps(&press(&mut s, SHORT)), "opened");
    }

    fn log(s: &mut State) -> Vec<String> {
        s.take_log().map(|(_, line)| line).collect()
    }

    /// Every release says what it did, with the screens at its press.
    #[test]
    fn each_release_is_logged_with_why() {
        let mut s = device();
        log(&mut s);
        s.applied(Event::PowerKey(PowerKeyEvent::Released { held: SHORT }));
        assert_eq!(log(&mut s), ["power key: up after 200 ms: nothing: its press wasn't seen"]);
        assert!(sleeps(&press(&mut s, SHORT)));
        assert_eq!(log(&mut s), ["power key: up after 200 ms, pressed with the screens Awake: sleep", "power: sleep, by the power key"]);
        press(&mut s, HOLD);
        assert_eq!(log(&mut s), ["power key: up after 1000 ms, pressed with the screens Awake: nothing: held, not pressed"]);
        s.applied(Event::tick(1300));
        press(&mut s, SHORT);
        assert_eq!(log(&mut s), ["power key: up after 200 ms, pressed with the screens Off: nothing more: the screens were dark, and it lit them"]);
        press(&mut s, SHORT);
        assert_eq!(log(&mut s), ["power key: up after 200 ms, pressed with the screens Awake: nothing: the same press as the last, from another device"]);
        s.applied(Event::Resumed);
        press(&mut s, SHORT);
        assert_eq!(log(&mut s), ["power key: up after 200 ms, pressed with the screens Awake: nothing: just after a wake"]);
    }
}
