//! Idle. With no input of any kind for a while, the screens dim; later they go off, then the device
//! sleeps. Any input brings them back. The times are global settings ([`Setting::DimAfter`],
//! [`Setting::ScreenOff`], and [`Setting::SleepOnBattery`] or [`Setting::SleepOnCharger`] by the power
//! source now). Plugging or unplugging the charger changes the sleep time at once, counted from the
//! same last input. The bottom screen also dims by itself while it goes
//! untouched (see [`crate::bottom::Bottom::dimmed_at`]), after the same time, so with the device put down
//! after a touch on it both dim together.
//!
//! Input is read from the input devices themselves: a system thread reads every one, without taking it
//! away from anyone. Input that reaches ClamShell another way, such as the pad driving the screens, also
//! counts. Where the compositor supports the standard Wayland idle protocol, its reports are used as
//! well, so an app that asks it to keep the screen on, such as a video player, holds idle off. If neither
//! the devices nor the compositor can be heard, nothing goes idle.
//!
//! The brightness tab's Screens off button ([`Idle::screens_off`]) turns both screens off at once, as if
//! the time had run out. Input on the devices or to ClamShell brings them back; the compositor's reports
//! don't, so an app keeping the screen on keeps the device awake with them off. Sleep comes as long after
//! as it would after the screens went off by themselves.
//!
//! A press that wakes the screens does nothing else: not a tap, a long press, a level set or a slide.
//!
//! The lid (logind leaves it alone, thor-system's logind.conf): while its switch reads closed, the
//! screens are off, whatever the settings, the compositor or the Screens off button say. Input while it is
//! closed doesn't count, since the lid covers the controls and both screens: it doesn't bring them back,
//! doesn't move the sleep below, and the power key does nothing (see [`crate::power_key`]). Opening the
//! lid counts as input, so the screens come back at once.
//!
//! With the global [`Setting::LidSleep`] on ([`LidClosed::Sleep`]), the device sleeps
//! [`LID_SLEEP_AFTER`] after the closing, or after a wake with the lid still closed. The compositor's
//! reports don't hold it off, since a game keeps the screen on for as long as it runs. With it set to
//! [`LidClosed::ScreensOff`], the device can be carried closed while it works: it sleeps only by its own
//! sleep time, counted from the last input before the closing, which the compositor's input and an app
//! keeping the screen on hold off.
//!
//! The device only sleeps where ClamShell may put it to sleep, which is in the device's own session and
//! never on a desktop that runs ClamShell for testing. A program in front doesn't hold sleep off. One
//! that should, such as a video player, asks the compositor to keep the screen on.

use std::sync::Arc;

use crate::effect::Effect;
use crate::out::{LogLevel, Out};
use crate::settings::{LidClosed, Setting, Values};

/// The compositor reports no input after this many seconds without any.
pub const NOTIFY_AFTER: u64 = 10;
/// How long before the screens dim to ask a runner whose app is shown whether it keeps the screen on.
const ASK_BEFORE: u64 = 10;
/// Presses that end within this long after the screens came back are taken as the wake-up, not as
/// presses. A tap on a dark screen should only light it.
const WAKE_GRACE: u64 = 1;

/// How far idle has gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Stage {
    #[default]
    Awake,
    Dimmed,
    Off,
    Asleep,
}

/// What the input sources say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleEvent {
    /// Whether the input devices are being read. False when they can't be, for lack of permission.
    Watching(bool),
    /// Input on a device. Sent at most every few seconds while input goes on.
    DeviceInput,
    /// The compositor has seen no input for [`NOTIFY_AFTER`] seconds.
    CompositorQuiet,
    /// The compositor sees input again, or an app asks it to keep the screen on.
    CompositorInput,
    /// The app shown keeps the screen on in a way the compositor doesn't hear, as Android's apps do. Its
    /// runner answered this when asked, and it counts as input.
    KeptAwake,
    /// Sleep was due, but the machine was busy, for example downloading or building. It didn't sleep, and
    /// will try again after [`SLEEP_RETRY`].
    Busy,
    /// The lid's switch reads closed (true) or open, as it changes and when it is first read.
    Lid(bool),
}

/// With the lid's switch reading closed and [`Setting::LidSleep`] on, the device sleeps this many seconds
/// after the closing.
pub const LID_SLEEP_AFTER: u64 = 60;

/// How long sleep waits after the machine was found busy.
pub(crate) const SLEEP_RETRY: u64 = 300;

/// What the compositor reports, where it reports anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Reported {
    /// It doesn't report, because it lacks the idle protocol, or hasn't reported yet.
    #[default]
    Silent,
    Busy,
    QuietSince(u64),
}

#[derive(Debug, Default)]
pub struct Idle {
    compositor: Reported,
    /// The input devices are being read.
    watching: bool,
    /// The latest input on a device or to ClamShell itself.
    last_input: u64,
    stage: Stage,
    /// When the screens last came back from off.
    woke_at: Option<u64>,
    /// The start of the idle time a runner was last asked about. A runner is asked once per idle time.
    asked_for: Option<u64>,
    /// No sleep before this time, because the machine was busy when sleep was due.
    sleep_not_before: u64,
    /// When the Screens off button turned the screens off, until input after that.
    turned_off: Option<u64>,
    /// The latest press came down while presses were taken as the wake-up, so what it does is too.
    waking: bool,
    /// Since when the lid's switch has read closed, or the device woke with it closed; none while it
    /// reads open.
    lid_closed_at: Option<u64>,
}

/// What the idle times are, and whether sleeping is allowed now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Policy {
    dim: Option<u64>,
    screen_off: Option<u64>,
    sleep: Option<u64>,
    may_sleep: bool,
    /// The lid closed sleeps ([`Setting::LidSleep`]); otherwise it only turns the screens off.
    lid_sleeps: bool,
}

impl Policy {
    /// Reads the policy from the global settings, in minutes but the dim's in seconds, with 0 meaning
    /// never. The sleep time is the battery's while `on_battery` (discharging), else the charger's.
    pub(crate) fn of(global: &Values, on_battery: bool, may_sleep: bool) -> Policy {
        let secs = |s: Setting| Some(u64::from(global.get(s)) * 60).filter(|&t| t > 0);
        let lid_sleeps = global.choice::<LidClosed>() == LidClosed::Sleep;
        let sleep = secs(if on_battery { Setting::SleepOnBattery } else { Setting::SleepOnCharger });
        Policy { dim: dim_after(global), screen_off: secs(Setting::ScreenOff), sleep, may_sleep, lid_sleeps }
    }
}

/// How long, in seconds, without input before the screens go off ([`Setting::ScreenOff`]), or none for
/// never. The bottom screen goes off after as long untouched.
pub(crate) fn screen_off(global: &Values) -> Option<u64> {
    Policy::of(global, false, false).screen_off
}

/// Whether the screens dim before they go off, by the settings: they dim, and sooner than they go off if
/// they do.
pub(crate) fn dims_before_off(global: &Values) -> bool {
    let off = Policy::of(global, false, false).screen_off;
    dim_after(global).is_some_and(|dim| off.is_none_or(|off| dim < off))
}

/// How long, in seconds, without input before the screens dim, and untouched before the bottom screen
/// dims ([`Setting::DimAfter`]), or none for never.
pub(crate) fn dim_after(global: &Values) -> Option<u64> {
    Some(u64::from(global.get(Setting::DimAfter))).filter(|&t| t > 0)
}

impl Idle {
    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// What a source reported, at `now`.
    pub(crate) fn heard(&mut self, event: IdleEvent, now: u64) {
        match event {
            IdleEvent::Watching(on) => {
                self.watching = on;
                self.input(now);
            }
            IdleEvent::DeviceInput => self.input(now),
            // Asked before the screens dim; an answer after they did doesn't bring them back.
            IdleEvent::KeptAwake if self.stage == Stage::Awake => self.input(now),
            IdleEvent::KeptAwake => {}
            IdleEvent::CompositorQuiet => self.compositor = Reported::QuietSince(now.saturating_sub(NOTIFY_AFTER)),
            IdleEvent::CompositorInput => self.compositor = Reported::Busy,
            IdleEvent::Busy => self.sleep_not_before = now + SLEEP_RETRY,
            IdleEvent::Lid(true) => {
                self.lid_closed_at.get_or_insert(now);
            }
            // Opened: input, so the screens come back.
            IdleEvent::Lid(false) => {
                if self.lid_closed_at.take().is_some() {
                    self.input(now);
                }
            }
        }
    }

    /// Input that reached ClamShell itself at `now`, such as a tap or the pad on its screens.
    pub(crate) fn own_input(&mut self, now: u64) {
        self.input(now);
    }

    /// Input at `now`. It brings back screens the Screens off button turned off, unless it is the press that turned
    /// them off still ending, or the input devices' report of it, within [`WAKE_GRACE`]. With the lid
    /// closed it doesn't count.
    fn input(&mut self, now: u64) {
        if self.lid_closed() {
            return;
        }
        self.last_input = now;
        if self.turned_off.is_some_and(|at| now > at + WAKE_GRACE) {
            self.turned_off = None;
        }
    }

    /// The Screens off button: both screens go off at `now` as if the time without input had run out.
    pub(crate) fn screens_off(&mut self, now: u64) {
        self.turned_off = Some(now);
    }

    /// Whether the Screens off button turned the screens off and no input has come since.
    pub(crate) fn turned_off(&self) -> bool {
        self.turned_off.is_some()
    }

    /// Whether the lid's switch reads closed.
    pub(crate) fn lid_closed(&self) -> bool {
        self.lid_closed_at.is_some()
    }

    /// Back from sleep, or the clock was first read, at `now`. Treated as if there had just been input,
    /// and with the lid closed, as if it had just closed.
    pub(crate) fn resumed(&mut self, now: u64) {
        self.last_input = now;
        if self.lid_closed() {
            self.lid_closed_at = Some(now);
        }
        self.turned_off = None;
        if let Reported::QuietSince(_) = self.compositor {
            self.compositor = Reported::QuietSince(now);
        }
    }

    /// Since when there has been no input. None while there is input, meaning the compositor is busy, or
    /// if no source can tell.
    fn since(&self) -> Option<u64> {
        match self.compositor {
            Reported::Busy => None,
            Reported::QuietSince(t) => Some(t.max(self.last_input)),
            Reported::Silent if self.watching => Some(self.last_input),
            Reported::Silent => None,
        }
    }

    /// How long there has been no input at `now`, or none if no source can tell.
    fn idle_for(&self, now: u64) -> Option<u64> {
        if self.compositor == Reported::Busy {
            return Some(0);
        }
        Some(now.saturating_sub(self.since()?))
    }

    /// Whether to ask the shown app's runner if it keeps the screen on. It is asked [`ASK_BEFORE`] the
    /// screens dim (or go off, if sooner or they never dim), once per idle time.
    pub(crate) fn ask_awake(&mut self, now: u64, policy: Policy) -> bool {
        // Before the screens dim, or go off if that comes first or they never dim.
        let first = [policy.dim, policy.screen_off].into_iter().flatten().min();
        let (Some(since), Some(first)) = (self.since(), first) else {
            return false;
        };
        let due = self.stage == Stage::Awake && now.saturating_sub(since) + ASK_BEFORE >= first && self.asked_for != Some(since);
        if due {
            self.asked_for = Some(since);
        }
        due
    }

    /// The stage `policy` wants at `now`. The screens dim whatever the screen-off time, even with none.
    /// Turned off with the Screens off button, they are off, and the device sleeps as long after as it would after they went
    /// off by themselves, unless the compositor hears input or an app keeping the screen on. With the lid
    /// closed they are off at least, and with its sleep due, it sleeps.
    pub(crate) fn wanted(&self, now: u64, policy: Policy) -> Stage {
        if policy.lid_sleeps && policy.may_sleep && self.lid_sleep_due(now).is_some() && now >= self.sleep_not_before {
            return Stage::Asleep;
        }
        let timed = self.timed(now, policy);
        if self.lid_closed() { timed.max(Stage::Off) } else { timed }
    }

    /// The stage the times want at `now`, and the Screens off button (see [`Idle::wanted`]).
    fn timed(&self, now: u64, policy: Policy) -> Stage {
        if let Some(at) = self.turned_off {
            let after = policy.sleep.map(|sleep| sleep.saturating_sub(policy.screen_off.unwrap_or(0)));
            let sleeps = policy.may_sleep && self.compositor != Reported::Busy && after.is_some_and(|after| now >= at + after) && now >= self.sleep_not_before;
            return if sleeps { Stage::Asleep } else { Stage::Off };
        }
        let Some(t) = self.idle_for(now) else {
            return Stage::Awake;
        };
        if policy.may_sleep && policy.sleep.is_some_and(|sleep| t >= sleep) && now >= self.sleep_not_before {
            return Stage::Asleep;
        }
        if policy.screen_off.is_some_and(|off| t >= off) {
            Stage::Off
        } else if policy.dim.is_some_and(|dim| t >= dim) {
            Stage::Dimmed
        } else {
            Stage::Awake
        }
    }

    /// With the lid closed, how long since it closed (or the device woke with it closed), once that is
    /// [`LID_SLEEP_AFTER`] or more.
    fn lid_sleep_due(&self, now: u64) -> Option<u64> {
        let closed = now.saturating_sub(self.lid_closed_at?);
        (closed >= LID_SLEEP_AFTER).then_some(closed)
    }

    /// Moves to `stage`. Returns the stage it was at.
    pub(crate) fn set(&mut self, stage: Stage, now: u64) -> Stage {
        let was = std::mem::replace(&mut self.stage, stage);
        if was >= Stage::Off && stage < Stage::Off {
            self.woke_at = Some(now);
        }
        was
    }

    /// Whether a press ending at `now`, or what it sets, is the wake-up rather than a press. It is when
    /// the screens are off or just came back, or the press came down then.
    pub(crate) fn swallows_press(&self, now: u64) -> bool {
        self.waking || self.waking_at(now)
    }

    /// Whether a press coming down at `now` would be the wake-up (see [`Idle::pressed`]).
    pub(crate) fn waking_at(&self, now: u64) -> bool {
        self.stage >= Stage::Off || self.woke_at.is_some_and(|t| now <= t + WAKE_GRACE)
    }

    /// A press came down at `now`. While the screens are off or just came back, it is the wake-up, and
    /// so is everything it does until the next press.
    pub(crate) fn pressed(&mut self, now: u64) {
        self.waking = self.waking_at(now);
    }
}

impl Idle {
    /// Updates idle for how things are now, at `now`. The stage moves on to dimmed, screens off or
    /// sleep, or back on any input; the screens get what they need for it after the event (see
    /// [`crate::sync::Sent::idle`]). `refreshing` is a refresh rate calibration running, and `awake` the
    /// shown app's runner's command that says whether it keeps the screen on (see
    /// [`crate::Session::awake_command`]).
    pub(crate) fn follow(&mut self, now: u64, policy: Policy, refreshing: bool, awake: Option<Arc<[String]>>, out: &mut Out) {
        // While the top screen's refresh rate is being calibrated, it is measured on the screen, so the
        // screen is kept on.
        if refreshing {
            self.own_input(now);
        }
        // An app shown that keeps the screen on without the compositor hearing it, as Android's do.
        if let Some(awake) = awake
            && self.ask_awake(now, policy)
        {
            out.effects.push(Effect::AskAwake(awake.to_vec()));
        }
        let wanted = self.wanted(now, policy);
        if wanted != self.stage {
            if wanted == Stage::Asleep {
                out.log(LogLevel::Info, self.sleep_reason(now, policy));
            }
            // Only the lid turns them off.
            if wanted == Stage::Off && self.stage < Stage::Off && self.timed(now, policy) < Stage::Off {
                out.log(LogLevel::Info, "idle: screens off, the lid closed".to_owned());
            }
            self.set(wanted, now);
        }
    }

    /// Why idle sleeps at `now`, with the times, for the log.
    fn sleep_reason(&self, now: u64, policy: Policy) -> String {
        let mins = |t: Option<u64>| t.map_or_else(|| "never".to_owned(), |t| format!("{} min", t / 60));
        let times = format!("screens off after {}, sleep after {}", mins(policy.screen_off), mins(policy.sleep));
        if let Some(closed) = self.lid_sleep_due(now).filter(|_| policy.lid_sleeps) {
            return format!("idle: sleep, {closed} s with the lid closed");
        }
        match self.turned_off {
            Some(at) => format!("idle: sleep, {} s after the Screens off button ({times})", now.saturating_sub(at)),
            None => {
                let quiet = self.idle_for(now).unwrap_or(0);
                format!("idle: sleep, no input for {quiet} s ({times}; the compositor {:?})", self.compositor)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Compositor;
    use crate::State;
    use crate::testkit::Applied;

    /// The default dim time.
    const DIM_AFTER: u64 = 60;

    fn policy(off: u64, sleep: u64, may_sleep: bool) -> Policy {
        Policy { dim: Some(DIM_AFTER), screen_off: (off > 0).then_some(off * 60), sleep: (sleep > 0).then_some(sleep * 60), may_sleep, lid_sleeps: true }
    }

    #[test]
    fn from_the_devices_alone_dims_then_goes_off_then_sleeps() {
        let mut idle = Idle::default();
        let p = policy(5, 15, true);
        idle.heard(IdleEvent::Watching(true), 90);
        assert_eq!(idle.wanted(90 + 59, p), Stage::Awake);
        assert_eq!(idle.wanted(90 + 60, p), Stage::Dimmed, "a minute without input");
        assert_eq!(idle.wanted(90 + 299, p), Stage::Dimmed);
        assert_eq!(idle.wanted(90 + 300, p), Stage::Off);
        assert_eq!(idle.wanted(90 + 900, p), Stage::Asleep);
        assert_eq!(idle.wanted(90 + 900, policy(5, 15, false)), Stage::Off, "not allowed to sleep");
        assert_eq!(idle.wanted(90 + 900, policy(0, 0, true)), Stage::Dimmed, "never off, but dimmed");
        idle.heard(IdleEvent::DeviceInput, 1000);
        assert_eq!(idle.wanted(1010, p), Stage::Awake, "input");
    }

    #[test]
    fn nothing_goes_idle_unheard() {
        let idle = Idle::default();
        assert_eq!(idle.wanted(100_000, policy(5, 15, true)), Stage::Awake, "no source can tell");
    }

    #[test]
    fn the_compositor_holds_idle_off_while_it_sees_input_or_an_app_asks() {
        let mut idle = Idle::default();
        let p = policy(5, 0, true);
        idle.heard(IdleEvent::Watching(true), 0);
        idle.heard(IdleEvent::CompositorInput, 100);
        assert_eq!(idle.wanted(5000, p), Stage::Awake, "a video plays: the compositor says busy");
        idle.heard(IdleEvent::CompositorQuiet, 5000);
        assert_eq!(idle.wanted(5010, p), Stage::Awake);
        assert_eq!(idle.wanted(4990 + 300, p), Stage::Off);
        // The devices still count, such as the controller, since a joystick isn't the compositor's input.
        idle.heard(IdleEvent::DeviceInput, 5200);
        assert_eq!(idle.wanted(5250, p), Stage::Awake);
    }

    #[test]
    fn a_press_on_dark_screens_only_wakes_them() {
        let mut idle = Idle::default();
        idle.set(Stage::Off, 100);
        assert!(idle.swallows_press(100));
        idle.set(Stage::Awake, 200);
        assert!(idle.swallows_press(201), "just woke");
        assert!(!idle.swallows_press(203));
    }

    #[test]
    fn the_state_dims_turns_the_screens_off_and_back_and_sleeps_only_when_allowed() {
        use crate::status::Status;
        use crate::testkit::state;
        use crate::{Event, Reading};
        let brightness = |e: &[Effect]| {
            e.iter().find_map(|e| match e {
                Effect::Brightness { level, .. } => Some(*level),
                _ => None,
            })
        };
        let mut s = state();
        s.applied(Reading::Status(Status { brightness: Some(60), ..Status::default() }).into());
        s.applied(crate::LevelEvent::Set(crate::Level::Brightness, 60).into());
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        // Defaults: screens off after 5 minutes, sleep after 15.
        assert_eq!(brightness(&s.applied(Event::tick(1059))), None);
        assert_eq!(brightness(&s.applied(Event::tick(1060))), Some(20), "dimmed to a third after a minute");
        assert_eq!(
            s.applied(Event::tick(1300)),
            vec![
                // The bottom screen, untouched as long, goes off with them.
                Effect::Compositor(Compositor::Outputs { top: false, bottom: false }),
                // The controllers slowed while the screens are off.
                Effect::PadIdle(true),
                Effect::Watch(crate::Watch::Status, false)
            ]
        );
        assert!(!s.applied(Event::tick(1900)).contains(&Effect::Sleep), "not the device's session");
        // On input the screens come back at their brightness, and the press that woke them does nothing.
        let fx = s.applied(Event::Idle(IdleEvent::DeviceInput));
        assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })) && brightness(&fx) == Some(60), "{fx:?}");
        assert!(fx.contains(&Effect::Watch(crate::Watch::Status, true)), "the bar's status too: {fx:?}");
        assert!(fx.contains(&Effect::PadIdle(false)), "the controllers at their full rate: {fx:?}");
        // In the device's session it sleeps.
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        crate::testkit::on_battery(&mut s, true);
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.take_log().count();
        assert!(s.applied(Event::tick(1900)).contains(&Effect::Sleep));
        let log: Vec<String> = s.take_log().map(|(_, line)| line).collect();
        assert_eq!(log, ["idle: sleep, no input for 900 s (screens off after 5 min, sleep after 15 min; the compositor Silent)"], "said with why");
    }

    /// A refresh rate calibration measures on the main screen, so while it runs idle stays awake, and
    /// once it is done idle counts from then.
    #[test]
    fn a_running_refresh_calibration_keeps_idle_awake() {
        use crate::{DeviceId, Event, Id, PointerEvent};
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(PointerEvent::Activate(Id::Device(DeviceId::Refresh)).into());
        assert!(s.device_view().calibrating());
        let fx = s.applied(Event::tick(1900));
        assert_eq!(s.idle().stage(), Stage::Awake, "{fx:?}");
        s.applied(Event::RefreshCalibrated(Ok("done".into())));
        s.applied(Event::tick(1900 + 299));
        assert_eq!(s.idle().stage(), Stage::Dimmed, "counted from the calibration's end");
    }

    #[test]
    fn an_app_shown_that_keeps_the_screen_on_its_own_way_is_asked_before_dimming() {
        use crate::Event;
        let runner = clamshell_library::RunnerOf {
            handover: true,
            awake: vec!["awake".to_owned()].into(),
            ..clamshell_library::RunnerOf::new("android", "Android", true)
        };
        let mut library = clamshell_library::demo::library();
        if let Some(g) = library.entries_mut().iter_mut().find(|g| &*g.id == "desktop:firefox") {
            g.runner = Some(runner);
        }
        let mut s = State::new(crate::Init { library: Some(library), ..crate::testkit::init() });
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        crate::testkit::launch_now(&mut s, "desktop:firefox");
        crate::testkit::start(&mut s, "desktop:firefox");
        crate::testkit::end(&mut s, "desktop:firefox");
        s.observed(vec![crate::testkit::win(6, "firefox")]);
        let ask = Effect::AskAwake(vec!["awake".into()]);
        // Asked once, 10 s before the screens dim, which they do after a minute without input.
        assert!(!s.applied(Event::tick(1049)).contains(&ask));
        assert!(s.applied(Event::tick(1050)).contains(&ask));
        assert!(!s.applied(Event::tick(1051)).contains(&ask), "once");
        // It keeps the screen on, which counts as input, so it doesn't dim. It is asked again as the next
        // dimming nears.
        s.applied(Event::Idle(IdleEvent::KeptAwake));
        s.applied(Event::tick(1070));
        assert_eq!(s.idle().stage(), Stage::Awake);
        assert!(s.applied(Event::tick(1051 + 50)).contains(&ask));
        // With no answer, it dims as usual. An app that isn't shown isn't asked.
        s.applied(Event::tick(1051 + 60));
        assert_eq!(s.idle().stage(), Stage::Dimmed);
        let mut s = crate::testkit::state();
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        assert!(!s.applied(Event::tick(1050)).contains(&ask));
    }

    /// With the screens never dimming, or going off before they would, the runner is asked before they go
    /// off.
    #[test]
    fn without_a_dim_first_the_runner_is_asked_before_the_screens_go_off() {
        let mut idle = Idle::default();
        idle.heard(IdleEvent::Watching(true), 0);
        let never = Policy { dim: None, ..policy(5, 0, true) };
        assert!(!idle.ask_awake(289, never));
        assert!(idle.ask_awake(290, never));
        let mut idle = Idle::default();
        idle.heard(IdleEvent::Watching(true), 0);
        let later = Policy { dim: Some(600), ..policy(5, 0, true) };
        assert!(idle.ask_awake(290, later), "the screens go off before the dim");
    }

    #[test]
    fn a_busy_machine_sleeps_later() {
        use crate::Event;
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        crate::testkit::on_battery(&mut s, true);
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        assert!(s.applied(Event::tick(1900)).contains(&Effect::Sleep));
        // Busy, such as with a download: it doesn't sleep, the screens stay off, and sleep is tried again
        // after the retry time.
        let fx = s.applied(Event::Idle(IdleEvent::Busy));
        assert!(!fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: true, .. }))), "{fx:?}");
        assert_eq!(s.idle().stage(), Stage::Off);
        assert!(!s.applied(Event::tick(1900 + SLEEP_RETRY - 1)).contains(&Effect::Sleep));
        assert!(s.applied(Event::tick(1900 + SLEEP_RETRY)).contains(&Effect::Sleep));
    }

    /// Closing the lid turns the screens off at once, whether it sleeps or not, whatever the compositor
    /// says and where the device may not sleep. Input while it is closed doesn't bring them back.
    #[test]
    fn closing_the_lid_turns_the_screens_off_at_once_and_input_keeps_them_off() {
        for lid_sleeps in [true, false] {
            let mut idle = Idle::default();
            let p = Policy { lid_sleeps, ..policy(5, 15, true) };
            idle.heard(IdleEvent::Watching(true), 0);
            idle.heard(IdleEvent::DeviceInput, 50);
            assert_eq!(idle.wanted(100, p), Stage::Awake);
            idle.heard(IdleEvent::Lid(true), 100);
            assert_eq!(idle.wanted(100, p), Stage::Off, "at once ({lid_sleeps})");
            assert_eq!(idle.wanted(100, Policy { may_sleep: false, ..p }), Stage::Off, "where it may not sleep");
            idle.heard(IdleEvent::CompositorInput, 110);
            assert_eq!(idle.wanted(110, p), Stage::Off, "a game keeping the screen on");
            idle.heard(IdleEvent::DeviceInput, 120);
            idle.own_input(121);
            idle.heard(IdleEvent::KeptAwake, 122);
            assert_eq!(idle.wanted(122, p), Stage::Off, "input while closed");
        }
    }

    /// With the lid closed and Sleep when lid closed on, the device sleeps a minute after the closing.
    /// Input doesn't move it, nor does a second report of the closing, and the compositor's input doesn't
    /// hold it off. Back from sleep with the lid still closed, a minute again from the wake.
    #[test]
    fn with_lid_sleep_on_it_sleeps_a_minute_after_the_closing() {
        let mut idle = Idle::default();
        let p = policy(5, 15, true);
        idle.heard(IdleEvent::Watching(true), 0);
        idle.heard(IdleEvent::Lid(true), 100);
        assert_eq!(idle.wanted(100 + LID_SLEEP_AFTER - 1, p), Stage::Off);
        assert_eq!(idle.wanted(100 + LID_SLEEP_AFTER, p), Stage::Asleep, "a minute after the closing");
        assert_eq!(idle.wanted(100 + LID_SLEEP_AFTER, policy(5, 15, false)), Stage::Off, "not allowed to sleep");
        idle.heard(IdleEvent::DeviceInput, 150);
        idle.heard(IdleEvent::Lid(true), 155);
        idle.heard(IdleEvent::CompositorInput, 156);
        assert_eq!(idle.wanted(100 + LID_SLEEP_AFTER, p), Stage::Asleep, "input, a second closing, a busy compositor");
        idle.resumed(1000);
        assert_eq!(idle.wanted(1000, p), Stage::Off, "woken, the lid closed");
        assert_eq!(idle.wanted(1000 + LID_SLEEP_AFTER - 1, p), Stage::Off);
        assert_eq!(idle.wanted(1000 + LID_SLEEP_AFTER, p), Stage::Asleep);
    }

    /// Opening the lid is input: the screens are back at once, and only idle's own times follow. Open
    /// when first read, or opened again, isn't input. Screens the Screens off button turned off come back
    /// with the opening too.
    #[test]
    fn opening_the_lid_is_input_and_brings_the_screens_back() {
        let mut idle = Idle::default();
        let p = policy(5, 15, true);
        idle.heard(IdleEvent::Watching(true), 0);
        idle.heard(IdleEvent::Lid(true), 0);
        idle.set(Stage::Off, 0);
        idle.heard(IdleEvent::Lid(false), 30);
        assert_eq!(idle.wanted(30, p), Stage::Awake, "opened: input");
        assert_eq!(idle.wanted(30 + LID_SLEEP_AFTER, p), Stage::Dimmed, "no lid sleep with it open, only the dim");
        assert_eq!(idle.wanted(30 + 900, p), Stage::Asleep, "idle's own times again");
        let mut idle = Idle::default();
        idle.heard(IdleEvent::Watching(true), 0);
        idle.heard(IdleEvent::Lid(false), 300);
        idle.heard(IdleEvent::Lid(false), 301);
        assert_eq!(idle.wanted(301, p), Stage::Off, "not input");
        let mut idle = Idle::default();
        idle.heard(IdleEvent::Watching(true), 0);
        idle.screens_off(10);
        idle.heard(IdleEvent::Lid(true), 20);
        idle.heard(IdleEvent::Lid(false), 30);
        assert!(!idle.turned_off());
        assert_eq!(idle.wanted(30, p), Stage::Awake, "the Screens off button's off ended by the opening");
    }

    /// With Sleep when lid closed off, the device sleeps only by idle's own sleep time, counted from the
    /// last input before the closing; the compositor's input or an app keeping the screen on holds it
    /// off with the screens off.
    #[test]
    fn with_lid_sleep_off_sleep_keeps_idles_own_time() {
        let mut idle = Idle::default();
        let p = Policy { lid_sleeps: false, ..policy(5, 15, true) };
        idle.heard(IdleEvent::Watching(true), 0);
        idle.heard(IdleEvent::Lid(true), 100);
        assert_eq!(idle.wanted(100 + LID_SLEEP_AFTER, p), Stage::Off, "no lid sleep");
        idle.heard(IdleEvent::DeviceInput, 300);
        assert_eq!(idle.wanted(899, p), Stage::Off);
        assert_eq!(idle.wanted(900, p), Stage::Asleep, "the sleep time from the input before the closing");
        assert_eq!(idle.wanted(900, Policy { sleep: None, ..p }), Stage::Off, "no sleep time: off for good");
        assert_eq!(idle.wanted(900, Policy { may_sleep: false, ..p }), Stage::Off);
        idle.heard(IdleEvent::CompositorInput, 300);
        assert_eq!(idle.wanted(5000, p), Stage::Off, "an app keeping the screen on keeps the device awake");
        idle.heard(IdleEvent::Lid(false), 5100);
        assert_eq!(idle.wanted(5100, p), Stage::Awake);
    }

    /// The sleep time is the battery's while discharging, else the charger's, each 0 for never.
    #[test]
    fn the_sleep_time_is_the_power_sources() {
        let mut global = Values::default();
        assert_eq!(Policy::of(&global, true, true).sleep, Some(15 * 60), "on battery, by default");
        assert_eq!(Policy::of(&global, false, true).sleep, Some(30 * 60), "on the charger, by default");
        global.set(Setting::SleepOnBattery, 5);
        global.set(Setting::SleepOnCharger, 0);
        assert_eq!(Policy::of(&global, true, true).sleep, Some(5 * 60));
        assert_eq!(Policy::of(&global, false, true).sleep, None, "no sleep on the charger");
        assert_eq!(Policy::of(&global, true, true).screen_off, Policy::of(&global, false, true).screen_off, "one screens-off time");
    }

    /// Through the state: unplugged or plugged in, the other source's sleep time applies at once, from
    /// the same last input. Unplugged 20 minutes into an idle time on the charger, it sleeps then, past
    /// the battery's 15; plugged in 10 minutes into one on battery, it sleeps at the charger's 30, not at
    /// 15. With no status reading, as on a desktop, it is on the charger.
    #[test]
    fn plugging_or_unplugging_the_charger_moves_the_sleep_to_the_sources_time() {
        use crate::Event;
        use crate::testkit::on_battery;
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        assert!(!s.applied(Event::tick(1000 + 900)).contains(&Effect::Sleep), "no reading: on the charger");
        on_battery(&mut s, false);
        assert!(!s.applied(Event::tick(1000 + 1200)).contains(&Effect::Sleep), "on the charger");
        assert_eq!(s.idle().stage(), Stage::Off);
        s.take_log().count();
        assert!(on_battery(&mut s, true).contains(&Effect::Sleep), "unplugged: past the battery's time");
        let log: Vec<String> = s.take_log().map(|(_, line)| line).collect();
        assert_eq!(log, ["idle: sleep, no input for 1200 s (screens off after 5 min, sleep after 15 min; the compositor Silent)"]);

        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        on_battery(&mut s, true);
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(Event::tick(1000 + 600));
        assert!(!on_battery(&mut s, false).contains(&Effect::Sleep), "plugged in");
        assert!(!s.applied(Event::tick(1000 + 900)).contains(&Effect::Sleep), "not at the battery's time");
        assert!(!s.applied(Event::tick(1000 + 1799)).contains(&Effect::Sleep));
        assert!(s.applied(Event::tick(1000 + 1800)).contains(&Effect::Sleep), "at the charger's, from the same input");
    }

    /// Through the state, with Sleep when lid closed on: the closing turns both screens off at once,
    /// logged; input doesn't light them; a minute after the closing it sleeps, logged; Busy postpones that
    /// by the retry time.
    #[test]
    fn the_lid_through_the_state_turns_the_screens_off_then_sleeps() {
        use crate::Event;
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.take_log().count();
        let fx = s.applied(Event::Idle(IdleEvent::Lid(true)));
        assert!(fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: false, .. }))), "{fx:?}");
        let log: Vec<String> = s.take_log().map(|(_, line)| line).collect();
        assert_eq!(log, ["idle: screens off, the lid closed"]);
        s.applied(Event::tick(1010));
        let fx = s.applied(Event::Idle(IdleEvent::DeviceInput));
        assert!(!fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: true, .. }))), "{fx:?}");
        assert_eq!(s.idle().stage(), Stage::Off);
        assert!(s.take_log().next().is_none(), "logged once");
        assert!(!s.applied(Event::tick(1000 + LID_SLEEP_AFTER - 1)).contains(&Effect::Sleep));
        assert!(s.applied(Event::tick(1000 + LID_SLEEP_AFTER)).contains(&Effect::Sleep));
        let log: Vec<String> = s.take_log().map(|(_, line)| line).collect();
        assert_eq!(log, ["idle: sleep, 60 s with the lid closed"]);
        s.applied(Event::Idle(IdleEvent::Busy));
        let at = 1000 + LID_SLEEP_AFTER;
        assert!(!s.applied(Event::tick(at + SLEEP_RETRY - 1)).contains(&Effect::Sleep));
        assert!(s.applied(Event::tick(at + SLEEP_RETRY)).contains(&Effect::Sleep));
    }

    /// Through the state, with Sleep when lid closed off: off at once, logged, and no sleep; opening brings
    /// both screens back at once; closed again, off at once, and the sleep time sleeps, logged as idle's
    /// own.
    #[test]
    fn with_lid_sleep_off_the_state_turns_the_screens_off_and_opening_brings_them_back() {
        use crate::Event;
        use crate::settings::{Choice, LidClosed};
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        crate::testkit::on_battery(&mut s, true);
        s.settings_mut().global.set(Setting::LidSleep, LidClosed::ScreensOff.value());
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.take_log().count();
        let fx = s.applied(Event::Idle(IdleEvent::Lid(true)));
        assert!(fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: false, .. }))), "{fx:?}");
        assert!(!s.applied(Event::tick(1000 + LID_SLEEP_AFTER)).contains(&Effect::Sleep));
        assert_eq!(s.idle().stage(), Stage::Off);
        let log: Vec<String> = s.take_log().map(|(_, line)| line).collect();
        assert_eq!(log, ["idle: screens off, the lid closed"]);
        let fx = s.applied(Event::Idle(IdleEvent::Lid(false)));
        assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })), "{fx:?}");
        assert_eq!(s.idle().stage(), Stage::Awake);
        s.applied(Event::tick(1100));
        s.applied(Event::Idle(IdleEvent::DeviceInput));
        let fx = s.applied(Event::Idle(IdleEvent::Lid(true)));
        assert!(fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: false, .. }))), "{fx:?}");
        s.applied(Event::tick(1200));
        s.applied(Event::Idle(IdleEvent::DeviceInput));
        s.take_log().count();
        assert!(!s.applied(Event::tick(1100 + 899)).contains(&Effect::Sleep));
        assert!(s.applied(Event::tick(1100 + 900)).contains(&Effect::Sleep), "from the input before the closing");
        let log: Vec<String> = s.take_log().map(|(_, line)| line).collect();
        assert!(log.len() == 1 && log.iter().all(|l| l.starts_with("idle: sleep, no input for 900 s")), "{log:?}");
    }

    /// The brightness tab's switch flips the global setting, by a tap or a long press, and saves it.
    #[test]
    fn the_lid_switch_flips_sleep_when_lid_closed_and_saves() {
        use crate::settings::{LidClosed, Values};
        use crate::testkit::{long, state, tap};
        use crate::{Id, SettingsId};
        let mut s = state();
        let id = Id::Settings(SettingsId::Switch(Setting::LidSleep));
        let lid = |s: &State| s.prefs().settings().global.choice::<LidClosed>();
        assert_eq!(Values::default().choice::<LidClosed>(), LidClosed::Sleep, "on by default");
        let fx = tap(&mut s, id.clone());
        assert_eq!(lid(&s), LidClosed::ScreensOff);
        assert!(fx.iter().any(|e| matches!(e, Effect::Save(crate::Save::Settings(_)))), "{fx:?}");
        long(&mut s, id);
        assert_eq!(lid(&s), LidClosed::Sleep, "a long press flips it too");
    }

    #[test]
    fn what_is_heard_before_the_clock_is_known_counts_from_its_first_tick() {
        use crate::Event;
        let mut s = crate::testkit::state();
        // At start the compositor reports quiet before the clock thread's first tick.
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(Event::Idle(IdleEvent::CompositorQuiet));
        let fx = s.applied(Event::tick(1_792_060_000));
        assert!(!fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: false, .. }))), "not off at once: {fx:?}");
        assert_eq!(s.idle().stage(), Stage::Awake);
    }

    #[test]
    fn a_step_of_the_wall_clock_is_no_time_gone_by() {
        use crate::Event;
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        crate::testkit::on_battery(&mut s, true);
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        // The clock is set a day forward, by hand or by NTP, and it is neither asleep nor off.
        let fx = s.applied(Event::Tick { unix_secs: 1000 + 86_400, mono_secs: 1001 });
        assert!(!fx.contains(&Effect::Sleep) && !fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: false, .. }))), "{fx:?}");
        assert_eq!(s.idle().stage(), Stage::Awake);
        // Set back again, idle still counts on.
        assert!(s.applied(Event::Tick { unix_secs: 500, mono_secs: 1900 }).contains(&Effect::Sleep));
    }

    /// The Screens off button as a finger or the pad's A presses it: down, activated, up.
    fn press_screens_off(s: &mut State) -> Vec<Effect> {
        use crate::{Id, PointerEvent};
        let mut fx = s.applied(PointerEvent::Down(Id::ScreensOff, None).into());
        fx.extend(s.applied(PointerEvent::Activate(Id::ScreensOff).into()));
        fx.extend(s.applied(PointerEvent::Up(Id::ScreensOff).into()));
        fx
    }

    /// The Screens off button turns both screens off at once, the bottom one too though it was just
    /// touched. The press's own input, and the devices' report of it within a second, don't bring them
    /// back; input after that does, both screens at once.
    #[test]
    fn the_screens_off_button_turns_both_screens_off_until_input() {
        use crate::Event;
        let mut s = crate::testkit::state();
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(Event::BottomTouched);
        let fx = press_screens_off(&mut s);
        assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: false, bottom: false })), "{fx:?}");
        assert_eq!(s.idle().stage(), Stage::Off);
        s.applied(Event::Idle(IdleEvent::DeviceInput));
        s.applied(Event::tick(1001));
        s.applied(Event::Idle(IdleEvent::DeviceInput));
        assert_eq!(s.idle().stage(), Stage::Off, "the press itself, reported late");
        s.applied(Event::tick(1030));
        assert_eq!(s.idle().stage(), Stage::Off);
        let fx = s.applied(Event::Idle(IdleEvent::DeviceInput));
        assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })), "{fx:?}");
        assert_eq!(s.idle().stage(), Stage::Awake);
        // A key, or a press on ClamShell's screens, does it too.
        press_screens_off(&mut s);
        s.applied(Event::tick(1040));
        s.applied(Event::HardwareKey(crate::HardwareKey::VolumeUp));
        assert_eq!(s.idle().stage(), Stage::Awake, "a key");
    }

    /// The controllers report slowly exactly while the screens are off, however they went off: by time, by
    /// the Screens off button, with the lid; and at their full rate again as the screens come back, by
    /// input, opening the lid or waking from sleep. Each change is sent once.
    #[test]
    fn the_controllers_report_slowly_while_the_screens_are_off() {
        use crate::Event;
        let pad_idle = |fx: &[Effect]| fx.iter().filter_map(|e| if let Effect::PadIdle(idle) = e { Some(*idle) } else { None }).collect::<Vec<_>>();
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        assert!(pad_idle(&s.applied(Event::tick(1060))).is_empty(), "dimmed: still at the full rate");
        assert_eq!(pad_idle(&s.applied(Event::tick(1300))), [true], "the screens off by time");
        assert!(pad_idle(&s.applied(Event::tick(1301))).is_empty(), "once");
        assert_eq!(pad_idle(&s.applied(Event::Idle(IdleEvent::DeviceInput))), [false], "input brings them back");
        s.applied(Event::tick(1310));
        assert_eq!(pad_idle(&press_screens_off(&mut s)), [true], "the Screens off button");
        s.applied(Event::tick(1320));
        assert_eq!(pad_idle(&s.applied(Event::Idle(IdleEvent::DeviceInput))), [false]);
        assert_eq!(pad_idle(&s.applied(Event::Idle(IdleEvent::Lid(true)))), [true], "the lid closed");
        assert!(pad_idle(&s.applied(Event::Idle(IdleEvent::DeviceInput))).is_empty(), "input under the lid");
        assert_eq!(pad_idle(&s.applied(Event::Idle(IdleEvent::Lid(false)))), [false], "the lid opened");
        s.applied(Event::Idle(IdleEvent::Lid(true)));
        assert!(s.applied(Event::tick(1320 + LID_SLEEP_AFTER)).contains(&Effect::Sleep));
        s.applied(Event::Idle(IdleEvent::Lid(false)));
        assert_eq!(s.idle().stage(), Stage::Awake);
        // A pad thread started again is told again, whatever it was told.
        assert_eq!(pad_idle(&s.applied(Event::Restarted(crate::Thread::Pad))), [false], "full rate");
        s.applied(Event::tick(1400));
        press_screens_off(&mut s);
        assert_eq!(pad_idle(&s.applied(Event::Restarted(crate::Thread::Pad))), [true], "slowed");
        assert_eq!(pad_idle(&s.applied(Event::Resumed)), [false], "woken from sleep");
    }

    /// Turned off with the button, the device sleeps as long after as it would after the screens went off by
    /// themselves (the defaults: off after 5 minutes, sleep after 15, so 10 minutes later). An app keeping
    /// the screen on, which the compositor reports as input, keeps it awake with the screens off.
    #[test]
    fn after_the_screens_off_button_sleep_comes_as_after_the_screens_off_time() {
        use crate::Event;
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        crate::testkit::on_battery(&mut s, true);
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(Event::Idle(IdleEvent::CompositorQuiet));
        press_screens_off(&mut s);
        assert!(!s.applied(Event::tick(1000 + 599)).contains(&Effect::Sleep));
        s.take_log().count();
        assert!(s.applied(Event::tick(1000 + 600)).contains(&Effect::Sleep), "10 minutes after");
        let log: Vec<String> = s.take_log().map(|(_, line)| line).collect();
        assert_eq!(log, ["idle: sleep, 600 s after the Screens off button (screens off after 5 min, sleep after 15 min)"], "said with why");
        // A video playing: the compositor hears it, and the screens stay off without sleeping.
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        crate::testkit::on_battery(&mut s, true);
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        press_screens_off(&mut s);
        let fx = s.applied(Event::Idle(IdleEvent::CompositorInput));
        assert!(!fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: true, .. }))), "{fx:?}");
        assert!(!s.applied(Event::tick(1000 + 5000)).contains(&Effect::Sleep));
        assert_eq!(s.idle().stage(), Stage::Off);
        // Once it stops, sleep comes, as it is long past due.
        assert!(s.applied(Event::Idle(IdleEvent::CompositorQuiet)).contains(&Effect::Sleep));
    }

    /// The touch that wakes the screens does nothing else for as long as it is down: no tap, no level
    /// set where it came down or as it moves, no slide. The next press, a second later, acts.
    #[test]
    fn the_press_that_wakes_the_screens_sets_nothing() {
        use crate::status::Status;
        use crate::{Control, Event, Id, Level, LevelEvent, PointerEvent, Reading, Slide};
        let mut s = crate::testkit::state();
        s.applied(Reading::Status(Status { brightness: Some(60), ..Status::default() }).into());
        s.applied(LevelEvent::Set(Level::Brightness, 60).into());
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(PointerEvent::Activate(Id::Tab(crate::Tab::Brightness)).into());
        press_screens_off(&mut s);
        s.applied(Event::tick(1010));
        let level = Id::Level(Level::Brightness);
        let fx = s.applied(PointerEvent::Down(level.clone(), None).into());
        assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })), "woken: {fx:?}");
        s.applied(LevelEvent::Set(Level::Brightness, 10).into());
        s.applied(Event::tick(1015));
        s.applied(LevelEvent::Set(Level::Brightness, 20).into());
        s.applied(PointerEvent::Activate(level.clone()).into());
        s.applied(PointerEvent::Up(level.clone()).into());
        assert_eq!(s.levels().level(Level::Brightness), Some(60), "set nothing, even after the grace");
        // On a slider: it doesn't start.
        let slider = Id::Control(Control::Setting(crate::settings::Setting::DimAfter));
        press_screens_off(&mut s);
        s.applied(Event::tick(1020));
        s.applied(PointerEvent::Down(slider.clone(), None).into());
        s.applied(Slide::Start { control: Control::Setting(crate::settings::Setting::DimAfter), x: 300.0, width: 600.0 }.into());
        assert!(s.held_slider().is_none(), "no slide");
        s.applied(Slide::To { x: 0.0 }.into());
        s.applied(Slide::End.into());
        assert_eq!(s.prefs().settings().global.get(crate::settings::Setting::DimAfter), DIM_AFTER as u16);
        // The next press acts.
        s.applied(Event::tick(1030));
        s.applied(PointerEvent::Down(level.clone(), None).into());
        s.applied(LevelEvent::Set(Level::Brightness, 10).into());
        assert_eq!(s.levels().level(Level::Brightness), Some(10));
    }

    /// At State level: a tap on dark screens wakes them and does nothing else, as does one within a
    /// second of their coming back; a tap after that acts.
    #[test]
    fn a_tap_on_dark_screens_wakes_them_and_does_nothing_else() {
        use crate::Event;
        use crate::testkit::{entry, state, tap};
        let mut s = state();
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(Event::tick(1300));
        assert_eq!(s.idle().stage(), Stage::Off);
        let fx = tap(&mut s, entry("metroid-zm"));
        assert_eq!(s.library_view().selected().map(|g| &**g), Some("zelda-lttp"), "not selected");
        assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })), "woken: {fx:?}");
        s.applied(Event::tick(1301));
        tap(&mut s, entry("metroid-zm"));
        assert_eq!(s.library_view().selected().map(|g| &**g), Some("zelda-lttp"), "within a second of waking");
        s.applied(Event::tick(1302));
        tap(&mut s, entry("metroid-zm"));
        assert_eq!(s.library_view().selected().map(|g| &**g), Some("metroid-zm"), "then it acts");
    }

    /// The input devices no longer read, with a compositor that doesn't report, nothing can tell idle, so
    /// it doesn't go on: dimmed screens come back and stay.
    #[test]
    fn with_the_devices_no_longer_read_nothing_goes_idle() {
        use crate::Event;
        use crate::status::Status;
        let mut s = crate::testkit::state();
        s.applied(crate::Reading::Status(Status { brightness: Some(60), ..Status::default() }).into());
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(Event::tick(1270));
        assert_eq!(s.idle().stage(), Stage::Dimmed);
        let fx = s.applied(Event::Idle(IdleEvent::Watching(false)));
        assert_eq!(s.idle().stage(), Stage::Awake);
        assert!(fx.iter().any(|e| matches!(e, Effect::Brightness { level: 60, .. })), "undimmed: {fx:?}");
        s.applied(Event::tick(5000));
        assert_eq!(s.idle().stage(), Stage::Awake, "still");
    }

    /// A suspend that fails without the machine being busy (logind refused; the system thread logs it)
    /// isn't tried again: the state stays asleep with the screens off, asks nothing more, and the next
    /// input brings the screens back.
    #[test]
    fn a_suspend_that_failed_waits_for_input() {
        use crate::Event;
        let mut s = State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        crate::testkit::on_battery(&mut s, true);
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        assert!(s.applied(Event::tick(1900)).contains(&Effect::Sleep));
        assert!(s.applied(Event::tick(5000)).is_empty(), "not asked again");
        assert_eq!(s.idle().stage(), Stage::Asleep);
        let fx = s.applied(Event::Idle(IdleEvent::DeviceInput));
        assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })), "{fx:?}");
    }

    /// The bottom screen dims a minute after its last touch, the top screen a minute after the last input
    /// of any kind. Put down after a touch on the bottom screen, both dim at once. Input of any kind then
    /// lights the top screen at once; only a touch lights the bottom one.
    #[test]
    fn put_down_after_a_bottom_touch_both_screens_dim_at_once() {
        use crate::Event;
        use crate::status::Status;
        let mut s = crate::testkit::state();
        s.applied(crate::Reading::Status(Status { brightness: Some(60), ..Status::default() }).into());
        s.applied(crate::LevelEvent::Set(crate::Level::Brightness, 60).into());
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(Event::tick(1030));
        s.applied(Event::BottomTouched);
        s.applied(Event::tick(1030 + DIM_AFTER - 1));
        assert!(s.idle().stage() == Stage::Awake && !s.bottom_dimmed());
        let fx = s.applied(Event::tick(1030 + DIM_AFTER));
        assert!(s.idle().stage() == Stage::Dimmed && s.bottom_dimmed(), "both at once");
        assert!(fx.iter().any(|e| matches!(e, Effect::Brightness { level: 20, .. })), "{fx:?}");
        let fx = s.applied(Event::Idle(IdleEvent::DeviceInput));
        assert_eq!(s.idle().stage(), Stage::Awake, "the pad lights the top screen");
        assert!(fx.iter().any(|e| matches!(e, Effect::Brightness { level: 60, .. })), "{fx:?}");
        assert!(s.bottom_dimmed(), "but not the bottom one");
        s.applied(Event::BottomTouched);
        assert!(!s.bottom_dimmed());
    }

    /// Playing with the pad, the top screen stays lit and the untouched bottom screen dims.
    #[test]
    fn pad_input_keeps_the_top_lit_but_lets_the_bottom_dim() {
        use crate::{Event, Id, LibraryViewId, PointerEvent};
        let mut s = crate::testkit::state();
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        for t in (1020..=1000 + 3 * DIM_AFTER).step_by(20) {
            s.applied(Event::tick(t));
            // The pad in a game, which the input thread hears, and on ClamShell's main screen.
            s.applied(Event::Idle(IdleEvent::DeviceInput));
            s.applied(PointerEvent::Focus(Id::LibraryView(LibraryViewId::Launch)).into());
        }
        assert_eq!(s.idle().stage(), Stage::Awake);
        assert!(s.bottom_dimmed());
    }

    /// An app that keeps the screen on, such as a video player asking the compositor, keeps the top screen
    /// lit without input; the untouched bottom screen dims.
    #[test]
    fn an_app_keeping_the_screen_on_keeps_the_top_lit() {
        use crate::Event;
        let mut s = crate::testkit::state();
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(Event::Idle(IdleEvent::CompositorInput));
        s.applied(Event::tick(1000 + 10 * DIM_AFTER));
        assert_eq!(s.idle().stage(), Stage::Awake);
        assert!(s.bottom_dimmed());
        // Once it no longer does, the top screen dims a minute after the last input.
        s.applied(Event::Idle(IdleEvent::CompositorQuiet));
        s.applied(Event::tick(1000 + 10 * DIM_AFTER + DIM_AFTER - NOTIFY_AFTER));
        assert_eq!(s.idle().stage(), Stage::Dimmed);
    }

    /// The dim time is a global setting, slid on the brightness tab through its values with no Default
    /// stop, written as it slides and saved when let go. It moves both dims: the screens' without input and
    /// the bottom screen's untouched. Never dims neither.
    #[test]
    fn the_dim_time_moves_both_dims() {
        use crate::effect::Save;
        use crate::{Control, Event, Slide};
        let mut s = crate::testkit::state();
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        // By `stops` along the track.
        let slide = |s: &mut State, stops: f32| {
            s.applied(Slide::Start { control: Control::Setting(Setting::DimAfter), x: 300.0, width: 600.0 }.into());
            let length = s.held_slider().map_or(0.0, |sl| sl.length);
            s.applied(Slide::To { x: 300.0 + stops * length / 6.0 }.into());
            s.applied(Slide::End.into())
        };
        assert_eq!(s.setting_stops(Setting::DimAfter), Setting::DimAfter.choices().len(), "no Default");
        // From a minute, one stop down: 30 s.
        let fx = slide(&mut s, -1.0);
        assert_eq!(s.prefs().settings().global.get(Setting::DimAfter), 30);
        assert!(fx.iter().any(|e| matches!(e, Effect::Save(Save::Settings(_)))), "saved: {fx:?}");
        s.applied(Event::tick(1029));
        assert!(s.idle().stage() == Stage::Awake && !s.bottom_dimmed());
        s.applied(Event::tick(1030));
        assert!(s.idle().stage() == Stage::Dimmed && s.bottom_dimmed(), "both after 30 s");
        // To the end: never.
        slide(&mut s, 10.0);
        assert_eq!(s.prefs().settings().global.get(Setting::DimAfter), 0);
        s.applied(Event::tick(1200));
        assert!(s.idle().stage() == Stage::Awake && !s.bottom_dimmed(), "never");
        assert_eq!(
            s.applied(Event::tick(1300)).iter().filter(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: false, .. }))).count(),
            1,
            "the screens still go off"
        );
    }

    /// The screens-off time is slid the same way, through its values. With the dim no sooner, the screens
    /// go off without dimming, and the brightness tab shows the dim time as not coming. A key is input.
    #[test]
    fn the_screens_off_time_is_slid_and_a_dim_after_it_never_comes() {
        use crate::{Control, Event, HardwareKey, Slide};
        let mut s = crate::testkit::state();
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        assert!(s.dims_before_off());
        // From 5 minutes to the first stop, 1 minute; the dim to 2 minutes.
        s.applied(Slide::Start { control: Control::Setting(Setting::ScreenOff), x: 300.0, width: 600.0 }.into());
        s.applied(Slide::To { x: -5000.0 }.into());
        s.applied(Slide::End.into());
        assert_eq!(s.prefs().settings().global.get(Setting::ScreenOff), 1);
        s.settings_mut().global.set(Setting::DimAfter, 120);
        assert!(!s.dims_before_off());
        s.applied(Event::tick(1059));
        assert_eq!(s.idle().stage(), Stage::Awake);
        s.applied(Event::tick(1060));
        assert_eq!(s.idle().stage(), Stage::Off, "off without dimming");
        s.applied(Event::HardwareKey(HardwareKey::VolumeUp));
        assert_eq!(s.idle().stage(), Stage::Awake, "a key is input");
    }

    /// A touch on the bottom screen is input, counted at the touch itself rather than at the input
    /// thread's next report.
    #[test]
    fn a_bottom_touch_is_input() {
        use crate::Event;
        let mut s = crate::testkit::state();
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        s.applied(Event::tick(1200));
        s.applied(Event::BottomTouched);
        s.applied(Event::tick(1200 + 299));
        assert_eq!(s.idle().stage(), Stage::Dimmed, "counted from the touch");
        s.applied(Event::tick(1200 + 300));
        assert_eq!(s.idle().stage(), Stage::Off);
    }

    #[test]
    fn back_from_sleep_counts_from_the_wake() {
        let mut idle = Idle::default();
        let p = policy(5, 15, true);
        idle.heard(IdleEvent::Watching(true), 100);
        idle.resumed(5000);
        assert_eq!(idle.wanted(5010, p), Stage::Awake);
        assert_eq!(idle.wanted(5300, p), Stage::Off);
    }

    /// The runner's answer that it keeps the screen on counts only while the screens are awake: one that
    /// comes after they dimmed doesn't bring them back.
    #[test]
    fn a_late_kept_awake_leaves_the_screens_dimmed() {
        let mut s = crate::State::new(crate::Init { device_session: true, ..crate::testkit::init() });
        s.applied(crate::Event::tick(1000));
        s.applied(crate::Event::Idle(crate::idle::IdleEvent::Watching(true)));
        s.applied(crate::Event::tick(1400));
        assert!(s.idle().stage() >= crate::idle::Stage::Dimmed);
        s.applied(crate::Event::Idle(crate::idle::IdleEvent::KeptAwake));
        assert!(s.idle().stage() >= crate::idle::Stage::Dimmed, "{:?}", s.idle().stage());
    }
}
