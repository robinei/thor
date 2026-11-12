//! The Power tab's Sleep, Restart and Shut down.
//!
//! Sleep suspends at once, as idle's sleep does but without asking whether the machine is busy. Restart
//! and Shut down take a second tap within [`CONFIRM_FOR`]: the first turns the button into "Tap again to
//! restart", which goes back by itself. The second closes the running programs as the dock's Quit does,
//! so that games can save, and waits for them for at most [`CLOSE_WAIT`]. Then logind is asked to reboot
//! or power off, after a notice of how many programs didn't close if some didn't. A failure that logind
//! reports comes back as [`crate::Event::PowerFailed`] and is said in a notice.
//!
//! None of it is done where ClamShell isn't the device's own session, as on a desktop that runs it for
//! testing: the programs are still closed, and a notice says that nothing more was done.

use clamshell_library::BuiltinApp;

use crate::bottom::notice::NoticeKind;
use crate::out::{LogLevel, Out};
use crate::{Compositor, Effect, EntryAct, Event, State};

/// How long, in seconds, a first tap on Restart or Shut down waits for the second.
pub const CONFIRM_FOR: u64 = 4;
/// How long, in seconds, the running programs are waited for after they were asked to close. A quit
/// itself gives up after [`crate::session::running::QUIT_WAIT`]; this leaves time for the programs
/// ended then to go.
pub const CLOSE_WAIT: u64 = 15;

pub use clamshell_library::PowerAct;

/// What asked for a power act, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asker {
    /// A tap on the Power tab, or the pad's A on it.
    Tab,
    /// The Tools' entry of the same name.
    Tools,
    /// A press of the power key (see [`crate::power_key`]).
    PowerKey,
}

impl Asker {
    fn says(self) -> &'static str {
        match self {
            Asker::Tab => "the Power tab",
            Asker::Tools => "the Tools' entry",
            Asker::PowerKey => "the power key",
        }
    }
}

/// Where Restart or Shut down is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerStage {
    #[default]
    Ready,
    /// Tapped once; a second tap before `until`, in monotonic seconds, goes on.
    Confirming { act: PowerAct, until: u64 },
    /// The programs were asked to close; logind is asked once they are gone, or at `until`.
    Closing { act: PowerAct, until: u64 },
    /// logind was asked. ClamShell ends with the session, unless logind refuses.
    Asked(PowerAct),
}

/// The Power tab's actions' own state.
#[derive(Debug, Clone, Default)]
pub struct Power {
    stage: PowerStage,
}

impl Power {
    /// Where Restart or Shut down is at `now`. A confirmation not given in time is gone.
    pub fn stage(&self, now: u64) -> PowerStage {
        match self.stage {
            PowerStage::Confirming { until, .. } if now >= until => PowerStage::Ready,
            stage => stage,
        }
    }

    /// The Power tab was left: a confirmation waiting goes. Closing and asking go on.
    pub(crate) fn left_tab(&mut self) {
        if matches!(self.stage, PowerStage::Confirming { .. }) {
            self.stage = PowerStage::Ready;
        }
    }
}

impl State {
    /// Where Restart or Shut down is now.
    pub fn power_stage(&self) -> PowerStage {
        self.power.stage(self.clock.mono())
    }

    /// A tap on Sleep, Restart or Shut down, or the pad's A on it, on the Power tab or as the Tools' entry
    /// of the same name (see [`crate::Session::launch`]). While programs close or logind was asked,
    /// nothing.
    pub(crate) fn on_power(&mut self, act: PowerAct, asker: Asker, out: &mut Out) {
        let now = self.clock.mono();
        match (act, self.power.stage(now)) {
            (_, PowerStage::Closing { .. } | PowerStage::Asked(_)) => {}
            (PowerAct::Sleep, _) => {
                out.log(LogLevel::Info, format!("power: sleep, by {}", asker.says()));
                self.power.stage = PowerStage::Ready;
                self.ask_logind(PowerAct::Sleep, out);
            }
            (act, PowerStage::Confirming { act: waiting, .. }) if act == waiting => self.close_programs(act, now, out),
            (act, _) => self.power.stage = PowerStage::Confirming { act, until: now + CONFIRM_FOR },
        }
    }

    /// Asks every running program to close, as the dock's Quit does: an entry's windows are closed and
    /// it is ended once they are gone; a window of no entry is closed.
    fn close_programs(&mut self, act: PowerAct, now: u64, out: &mut Out) {
        let session = &self.session;
        let strays: Vec<i64> = session.windows().iter().filter(|w| session.owner_of(w).is_none()).map(|w| w.id).collect();
        let entries = session.running_entries().iter().filter(|r| BuiltinApp::of(&r.id).is_none());
        out.events.extend(entries.map(|r| Event::Entry(r.id.clone(), EntryAct::Quit)));
        if !strays.is_empty() {
            out.effects.push(Effect::Compositor(Compositor::Close(strays)));
        }
        self.power.stage = PowerStage::Closing { act, until: now + CLOSE_WAIT };
    }

    /// The programs still running, or windows of no program still open, while they close.
    fn programs_left(&self) -> impl Iterator<Item = &str> + '_ {
        let session = &self.session;
        let entries = session.running_entries().iter().filter(|r| BuiltinApp::of(&r.id).is_none()).map(|r| &*r.id);
        let strays = session.windows().iter().filter(|w| session.owner_of(w).is_none()).map(|w| w.app_id.as_str());
        entries.chain(strays)
    }

    /// Settle's step after the quits are followed: once the programs closing are gone, or the wait is
    /// over, logind is asked. Programs that didn't close are said and logged, and don't hold it up.
    pub(crate) fn follow_power(&mut self, out: &mut Out) {
        let PowerStage::Closing { act, until } = self.power.stage else {
            return;
        };
        let now = self.clock.mono();
        let left = self.programs_left().count();
        if left > 0 && now < until {
            return;
        }
        if left > 0 {
            let names: Vec<&str> = self.programs_left().collect();
            out.log(LogLevel::Warn, format!("power: {} didn't close in {CLOSE_WAIT} s; going on with {act:?}", names.join(", ")));
            self.bottom.notice_mut().show(NoticeKind::NotClosed(left, act), now);
        }
        self.power.stage = PowerStage::Asked(act);
        self.ask_logind(act, out);
    }

    /// Asks logind for `act`, in the device's own session. Elsewhere it says so and goes back to ready.
    fn ask_logind(&mut self, act: PowerAct, out: &mut Out) {
        if self.session.device_session() {
            out.effects.push(Effect::Power(act));
            return;
        }
        out.log(LogLevel::Info, format!("power: {act:?} not done: not the device's session"));
        self.bottom.notice_mut().show(NoticeKind::NotDeviceSession, self.clock.mono());
        self.power.stage = PowerStage::Ready;
    }

    /// logind refused `act`, or couldn't be reached. The tab is ready again; the reason is said.
    pub(crate) fn power_failed(&mut self, act: PowerAct, why: String) {
        self.power.stage = PowerStage::Ready;
        self.bottom.notice_mut().show(NoticeKind::PowerFailed(act, why), self.clock.mono());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::testkit::*;
    use crate::{Id, Init, PowerId, Tab};

    fn device() -> State {
        let mut s = started(Init { device_session: true, ..init() });
        s.applied(Event::tick(100));
        tap(&mut s, Id::Tab(Tab::Power));
        s
    }

    fn press(s: &mut State, act: PowerAct) -> Vec<Effect> {
        tap(s, Id::Power(PowerId::Act(act)))
    }

    fn power_effects(fx: &[Effect]) -> Vec<PowerAct> {
        fx.iter().filter_map(|e| if let Effect::Power(a) = e { Some(*a) } else { None }).collect()
    }

    #[test]
    fn sleep_suspends_at_once() {
        let mut s = device();
        s.take_log().count();
        assert_eq!(power_effects(&press(&mut s, PowerAct::Sleep)), vec![PowerAct::Sleep]);
        assert_eq!(s.power_stage(), PowerStage::Ready);
        assert_eq!(s.take_log().map(|(_, line)| line).collect::<Vec<_>>(), ["power: sleep, by the Power tab"], "said with why");
    }

    /// Sleep while a restart waits for its second tap: it sleeps, and the restart is no longer waiting.
    #[test]
    fn sleep_drops_a_confirmation_waiting() {
        let mut s = device();
        press(&mut s, PowerAct::Restart);
        assert_eq!(power_effects(&press(&mut s, PowerAct::Sleep)), vec![PowerAct::Sleep]);
        assert_eq!(s.power_stage(), PowerStage::Ready);
    }

    #[test]
    fn restart_and_shut_down_need_a_second_tap() {
        for act in [PowerAct::Restart, PowerAct::ShutDown] {
            let mut s = device();
            assert!(power_effects(&press(&mut s, act)).is_empty());
            assert_eq!(s.power_stage(), PowerStage::Confirming { act, until: 100 + CONFIRM_FOR });
            assert_eq!(power_effects(&press(&mut s, act)), vec![act], "nothing runs, so at once");
            assert_eq!(s.power_stage(), PowerStage::Asked(act));
        }
    }

    #[test]
    fn the_confirmation_goes_back_by_itself() {
        let mut s = device();
        press(&mut s, PowerAct::ShutDown);
        s.applied(Event::tick(100 + CONFIRM_FOR - 1));
        assert!(matches!(s.power_stage(), PowerStage::Confirming { .. }));
        s.applied(Event::tick(100 + CONFIRM_FOR));
        assert_eq!(s.power_stage(), PowerStage::Ready);
        assert!(power_effects(&press(&mut s, PowerAct::ShutDown)).is_empty(), "a tap after it went back is a first tap");
        assert!(matches!(s.power_stage(), PowerStage::Confirming { act: PowerAct::ShutDown, .. }));
    }

    /// A tap on the other one waits for its own second tap; leaving the tab drops the confirmation.
    #[test]
    fn the_other_button_or_leaving_the_tab_starts_over() {
        let mut s = device();
        press(&mut s, PowerAct::Restart);
        assert!(power_effects(&press(&mut s, PowerAct::ShutDown)).is_empty());
        assert!(matches!(s.power_stage(), PowerStage::Confirming { act: PowerAct::ShutDown, .. }));
        tap(&mut s, Id::Tab(Tab::Sysinfo));
        assert_eq!(s.power_stage(), PowerStage::Ready);
    }

    /// The programs are asked to close first, so that games can save, and logind is asked only once
    /// they are gone. Taps meanwhile do nothing.
    #[test]
    fn programs_close_before_the_power_goes_off() {
        let mut s = device();
        // A terminal of no program (opened with the Library in front, so no program claims it), and a game.
        s.observed(vec![win(7, "foot")]);
        tap(&mut s, Id::Tab(Tab::Power));
        let unit = launch(&mut s, "zelda-lttp");
        s.observed(vec![win(7, "foot"), win_of(6, "zelda", &unit)]);
        press(&mut s, PowerAct::ShutDown);
        let fx = press(&mut s, PowerAct::ShutDown);
        assert_eq!(fx, vec![Effect::Compositor(Compositor::Close(vec![7])), Effect::Compositor(Compositor::Close(vec![6]))]);
        assert!(matches!(s.power_stage(), PowerStage::Closing { act: PowerAct::ShutDown, .. }));
        assert!(power_effects(&press(&mut s, PowerAct::Sleep)).is_empty(), "under way");
        // The windows close; the entry is ended, and the power goes off once it is gone.
        assert!(power_effects(&s.observed(vec![win_of(6, "zelda", &unit)])).is_empty(), "the game is still there");
        let fx = s.observed(vec![]);
        assert!(fx.iter().any(|e| matches!(e, Effect::EndRun { .. })) && power_effects(&fx).is_empty(), "{fx:?}");
        assert_eq!(power_effects(&end(&mut s, "zelda-lttp")), vec![PowerAct::ShutDown]);
        assert!(!matches!(notice(&s), Some(NoticeKind::NotClosed(..))), "all closed");
    }

    /// A program that doesn't close holds it up for [`CLOSE_WAIT`] at most; then a notice says so and it
    /// goes on.
    #[test]
    fn a_program_that_doesnt_close_is_said_and_doesnt_hold_it_up() {
        let mut s = device();
        launch(&mut s, "zelda-lttp");
        press(&mut s, PowerAct::Restart);
        let fx = press(&mut s, PowerAct::Restart);
        assert!(matches!(fx.as_slice(), [Effect::EndRun { .. }]), "no window, so ended at once: {fx:?}");
        assert!(power_effects(&s.applied(Event::tick(100 + CLOSE_WAIT - 1))).is_empty());
        assert_eq!(power_effects(&s.applied(Event::tick(100 + CLOSE_WAIT))), vec![PowerAct::Restart]);
        assert_eq!(notice(&s), Some(NoticeKind::NotClosed(1, PowerAct::Restart)));
        assert!(s.take_log().any(|(level, line)| level == LogLevel::Warn && line.contains("zelda-lttp")));
    }

    #[test]
    fn a_refusal_is_said_and_the_tab_is_ready_again() {
        let mut s = device();
        press(&mut s, PowerAct::ShutDown);
        press(&mut s, PowerAct::ShutDown);
        s.applied(Event::PowerFailed(PowerAct::ShutDown, "Interactive authentication required.".into()));
        assert_eq!(s.power_stage(), PowerStage::Ready);
        assert_eq!(notice(&s), Some(NoticeKind::PowerFailed(PowerAct::ShutDown, "Interactive authentication required.".into())));
    }

    /// The Tools' Sleep, Restart and Shut down are the Power tab's: the same confirmation, which either
    /// gives.
    #[test]
    fn the_tools_entries_go_the_same_way() {
        let tools = || {
            let mut library = clamshell_library::demo::library();
            for (id, act) in [("tool:sleep", PowerAct::Sleep), ("tool:restart", PowerAct::Restart), ("tool:shut-down", PowerAct::ShutDown)] {
                library.entries_mut().push(crate::Entry { launch: crate::Launch::Tool(clamshell_library::Tool::Power(act)), ..crate::Entry::new(id, id) });
            }
            let mut s = started(Init { device_session: true, library: Some(library), ..init() });
            s.applied(Event::tick(100));
            s
        };
        let mut s = tools();
        let run = |s: &mut State, id: &str| s.applied(Event::Entry(id.into(), EntryAct::Play));
        s.take_log().count();
        assert_eq!(power_effects(&run(&mut s, "tool:sleep")), vec![PowerAct::Sleep]);
        assert!(s.take_log().any(|(_, line)| line == "power: sleep, by the Tools' entry"), "said with why");
        assert!(power_effects(&run(&mut s, "tool:restart")).is_empty());
        assert!(matches!(s.power_stage(), PowerStage::Confirming { act: PowerAct::Restart, .. }));
        assert_eq!(power_effects(&run(&mut s, "tool:restart")), vec![PowerAct::Restart]);
        // Asked on the Power tab, confirmed from the Tools.
        let mut s = tools();
        press(&mut s, PowerAct::ShutDown);
        assert_eq!(power_effects(&run(&mut s, "tool:shut-down")), vec![PowerAct::ShutDown]);
    }

    /// On a desktop the programs are still closed, but logind isn't asked.
    #[test]
    fn outside_the_devices_session_nothing_is_asked_of_logind() {
        let mut s = state();
        s.applied(Event::tick(100));
        launch(&mut s, "zelda-lttp");
        assert!(power_effects(&tap(&mut s, Id::Power(PowerId::Act(PowerAct::Sleep)))).is_empty());
        assert_eq!(notice(&s), Some(NoticeKind::NotDeviceSession));
        tap(&mut s, Id::Power(PowerId::Act(PowerAct::Restart)));
        let fx = tap(&mut s, Id::Power(PowerId::Act(PowerAct::Restart)));
        assert!(matches!(fx.as_slice(), [Effect::EndRun { .. }]), "{fx:?}");
        assert!(power_effects(&end(&mut s, "zelda-lttp")).is_empty());
        assert_eq!(s.power_stage(), PowerStage::Ready);
    }
}
