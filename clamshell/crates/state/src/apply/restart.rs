//! A system thread started again after a panic (see clamshell-system's `os::worker::restarted`) has lost
//! what it held and the command it was carrying out. What the state had sent it and still stands is sent
//! again; a request it was carrying out ends as failed where the state waits for one. What is lost and
//! not recovered is said for each thread below.

use crate::out::Out;
use crate::sync::Resend;
use crate::{Effect, Save, State, Thread};

impl State {
    pub(crate) fn restarted(&mut self, thread: Thread, now: u64, out: &mut Out) {
        // A radio's attempt under way is lost with its thread: its busy mark goes.
        match thread {
            Thread::Wifi => self.radios.restarted(true),
            Thread::Bluetooth | Thread::BluetoothConnect => self.radios.restarted(false),
            // A sleep it was asked for may not have happened. It is taken as refused for now (Busy), and
            // asked again after the retry, by when a wake would have come had the device slept.
            Thread::System if self.idle.stage() == crate::idle::Stage::Asleep => {
                self.idle.heard(crate::idle::IdleEvent::Busy, now);
            }
            _ => {}
        }
        match thread {
            // The keymap, the route, the activity watch and the settings applied (the rumble's strength).
            // The pad thread keeps its virtual controllers, the sticks' calibrations and the players through a
            // restart. The controllers it held are said to be gone as it starts again, and found again.
            // Watches: those the thread serves, as it starts (see `Sent::resend`). The system thread also reads the
            // time as views open, and is asked to sleep again if it was last asked; a screenshot or a
            // notification it was handling is lost.
            Thread::Pad
            | Thread::Tuning
            | Thread::Mixer
            | Thread::Battery
            | Thread::Metrics
            | Thread::Status
            | Thread::Clock
            | Thread::Wifi
            | Thread::Bluetooth
            | Thread::System
            | Thread::Browse
            | Thread::Brightness
            | Thread::Lights
            | Thread::Touchpad => self.sent.resend(Resend::Restarted(thread)),
            // Everything saved, written again. A play being recorded is lost.
            Thread::Store => self.save_everything(out),
            Thread::Icons => self.session.find_icons_again(out),
            Thread::Files => self.library_view.files_interrupted(self.bottom.notice_mut(), now, out),
            Thread::Freezer => self.session.freeze_again(out),
            // A launch being started is its own thread, which ends as failed if it panics; a video's
            // position being read is lost (its progress bar isn't updated once).
            Thread::Launcher => {}
            // A Bluetooth connection under way ends (its busy mark went above); it can be tapped again.
            Thread::BluetoothConnect => {}
            // The sound commands it hadn't carried out are gone with it: the readings stand.
            Thread::Sound => self.levels.sound_restarted(),
            // Nothing the state sent them stands: they read the system afresh as they start (the units
            // are listed again, input devices and the clipboard watched again, the saved clipboard
            // offered again). The control pipe's line being read is lost.
            Thread::PadDevices | Thread::Control | Thread::Tray | Thread::Units | Thread::InputWatch | Thread::Clipboard | Thread::Sleep => {}
            // Nothing: the notifications are the state's, and the thread holds only its bus name, which it
            // asks for again. Its ids come from a counter that outlives it, so it doesn't give out an id
            // the state still holds. A signal it was emitting is lost.
            Thread::Notifications => {}
            // The effect on a program it was carrying out is lost (an end, an adoption, a runner's pause
            // or resume, an enqueue); those waiting behind it are carried out.
            Thread::Processes => {}
            // A change or read that panics is answered as failed by the thread itself (see Setup), so
            // nothing waits for it.
            Thread::Account => {}
            // Its requests' calls are gone with it: none is answered, and a pick for one ends.
            Thread::Portal => self.portal_restarted(),
            // The writes it hadn't read back won't be: what was read shows, and the library is read again.
            Thread::Rescan => {
                self.library_view.writes_lost();
                out.effects.push(Effect::Tool(clamshell_library::Tool::Rescan));
            }
        }
    }

    /// Saves everything the store holds that the state saves.
    fn save_everything(&self, out: &mut Out) {
        out.effects.extend([
            self.prefs.save_effect(),
            self.keymapping.save_effect(),
            self.curving.save_effect(),
            self.lighting.save_effect(),
            Effect::Save(Save::Resume(self.resume())),
            self.levels.brightness_save(),
            self.session.window_rules_save(),
            self.dock.save_effect(),
            self.session.autostart_save(),
            Effect::Save(Save::TwelveHour(self.sys.twelve_hour())),
            Effect::Save(Save::Calibrations(self.device_view.calibrations().clone())),
            self.device_view.controllers_save(),
        ]);
        // The favourites are derived from the library: before it is read they would be none.
        if self.library_view.read() {
            out.effects.push(Effect::Save(Save::Favourites(self.library_view.library().favourite_ids().map(str::to_owned).collect())));
        }
        if !self.setup.first_start() {
            out.effects.push(Effect::Save(Save::FirstStartDone));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::idle::Stage;
    use crate::sync::Resend;
    use crate::testkit::*;
    use crate::{Effect, Event, Id, Init, Save, Tab, Thread, Watch};

    #[test]
    fn a_restarted_pad_is_sent_its_keymap_route_and_settings() {
        let mut s = started(init());
        let fx = s.applied(Event::Restarted(Thread::Pad));
        assert!(fx.iter().any(|e| matches!(e, Effect::Keymap(_, _))), "{fx:?}");
        assert!(fx.iter().any(|e| matches!(e, Effect::PadRoute(_))), "{fx:?}");
        assert!(fx.iter().any(|e| matches!(e, Effect::PadActivity(_))), "{fx:?}");
        assert!(fx.contains(&Effect::PadIdle(false)), "{fx:?}");
        assert!(fx.iter().any(|e| matches!(e, Effect::Apply { .. })), "{fx:?}");
        assert!(s.applied(Event::tick(1)).is_empty(), "once");
    }

    #[test]
    fn a_restarted_reader_is_sent_the_watches() {
        let mut s = started(init());
        tap(&mut s, Id::Tab(Tab::Volume));
        let fx = s.applied(Event::Restarted(Thread::Mixer));
        assert_eq!(fx, vec![Effect::Watch(Watch::Audio, true)], "only what it lost");
    }

    /// A reader started again while the tab changes in the same event (here the restart is noted before a
    /// tap, as when the event's settle changes the tab) is sent the new tab's watch, and the tab left still
    /// has its watch turned off: its reader, another, kept it on.
    #[test]
    fn a_tab_left_as_a_reader_restarts_has_its_watch_turned_off() {
        let mut s = started(init());
        tap(&mut s, Id::Tab(Tab::Volume));
        s.sent.resend(Resend::Restarted(Thread::Metrics));
        let fx = tap(&mut s, Id::Tab(Tab::Wifi));
        assert!(fx.contains(&Effect::Watch(Watch::Audio, false)) && fx.contains(&Effect::Watch(Watch::Wifi, true)), "{fx:?}");
        assert!(s.applied(Event::tick(1)).is_empty(), "once");
    }

    /// The settings thread applies the settings in force; started again, it is sent them, once.
    #[test]
    fn a_restarted_tuning_thread_is_sent_the_settings_in_force() {
        let mut s = started(init());
        let settings = s.prefs().settings().global;
        assert_eq!(s.applied(Event::Restarted(Thread::Tuning)), vec![Effect::Apply { entry: None, settings }]);
        assert!(s.applied(Event::tick(1)).is_empty(), "once");
    }

    /// Each reader started again is sent the watch of the tab open that it serves (see the system crate's
    /// `Handles::watch`), which it lost. The status, metrics and Bluetooth threads start with the screens on, so they
    /// are told only when the screens are off.
    #[test]
    fn each_restarted_reader_is_sent_its_tabs_watch() {
        let cases = [
            (Thread::Mixer, Tab::Volume, Watch::Audio),
            (Thread::Mixer, Tab::Brightness, Watch::Backlights),
            (Thread::Wifi, Tab::Wifi, Watch::Wifi),
            (Thread::Bluetooth, Tab::Bluetooth, Watch::Bluetooth),
            (Thread::Battery, Tab::Power, Watch::Battery),
            (Thread::Metrics, Tab::Sysinfo, Watch::Metrics),
            (Thread::System, Tab::Time, Watch::Time),
        ];
        for (thread, tab, watch) in cases {
            let mut s = started(init());
            tap(&mut s, Id::Tab(tab));
            let fx = s.applied(Event::Restarted(thread));
            assert!(fx.contains(&Effect::Watch(watch, true)), "{thread:?}: {fx:?}");
            assert!(!fx.iter().any(|e| matches!(e, Effect::Watch(w, false) if *w == watch)), "{thread:?}: {fx:?}");
        }
        let mut s = started(init());
        assert!(!s.applied(Event::Restarted(Thread::Status)).iter().any(|e| matches!(e, Effect::Watch(..))), "it starts watching");
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(crate::idle::IdleEvent::Watching(true)));
        s.applied(Event::tick(1300));
        let fx = s.applied(Event::Restarted(Thread::Status));
        assert!(fx.contains(&Effect::Watch(Watch::Status, false)), "the screens off: {fx:?}");
        // The metrics, Bluetooth and clock threads are told the screens are off too, as they start with them
        // on.
        for thread in [Thread::Metrics, Thread::Bluetooth, Thread::Clock] {
            let fx = s.applied(Event::Restarted(thread));
            assert!(fx.contains(&Effect::Watch(Watch::Status, false)), "{thread:?}, the screens off: {fx:?}");
        }
    }

    /// The system thread reads the account while Setup shows (or the Device view is open); started again,
    /// it is told to read it again.
    #[test]
    fn a_restarted_system_thread_is_sent_the_account_watch() {
        let mut s = started(crate::Init { first_start: true, ..init() });
        s.applied(Event::tick(1));
        assert!(s.session().runs_app(crate::BuiltinApp::Setup), "Setup runs, and reads the account");
        let fx = s.applied(Event::Restarted(Thread::System));
        assert!(fx.contains(&Effect::Watch(Watch::Account, true)), "{fx:?}");
        assert!(!s.applied(Event::Restarted(Thread::Pad)).contains(&Effect::Watch(Watch::Account, true)), "only the readers' restart");
    }

    #[test]
    fn a_restarted_system_thread_is_asked_to_sleep_again_after_the_retry() {
        let mut s = started(crate::Init { device_session: true, ..init() });
        crate::testkit::on_battery(&mut s, true);
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(crate::idle::IdleEvent::Watching(true)));
        assert!(s.applied(Event::tick(1900)).contains(&Effect::Sleep));
        assert_eq!(s.idle().stage(), Stage::Asleep);
        // Not at once: had the device slept, its wake would come first. After the retry, if still asleep.
        assert!(!s.applied(Event::Restarted(Thread::System)).contains(&Effect::Sleep));
        assert!(!s.applied(Event::Restarted(Thread::Mixer)).contains(&Effect::Sleep), "only the system thread sleeps");
        assert!(s.applied(Event::tick(1900 + crate::idle::SLEEP_RETRY)).contains(&Effect::Sleep));
    }

    /// Every kind of save is sent: the match below names each, so a new kind can't be left out of
    /// `save_everything` without this test failing to build or failing.
    #[test]
    fn a_restarted_store_is_sent_everything_saved() {
        let mut s = started(init());
        let fx = s.applied(Event::Restarted(Thread::Store));
        let kind = |save: &Save| match save {
            Save::Settings(_) => 0,
            Save::Keymaps(_) => 1,
            Save::Curves(_) => 2,
            Save::Favourites(_) => 3,
            Save::Resume(_) => 4,
            Save::Brightness(_) => 5,
            Save::WindowRules(_) => 6,
            Save::Dock(_) => 7,
            Save::Autostart(_) => 8,
            Save::TwelveHour(_) => 9,
            Save::FirstStartDone => 10,
            Save::Calibrations(_) => 11,
            Save::Controllers(_) => 12,
            Save::Lights(_) => 13,
        };
        let mut sent = [false; 14];
        for e in &fx {
            if let Effect::Save(save) = e
                && let Some(slot) = sent.get_mut(kind(save))
            {
                *slot = true;
            }
        }
        assert_eq!(sent, [true; 14], "{fx:?}");
    }

    /// Before the library is read its favourites would be none: a store restarted then saves none of
    /// them, so that favourites.json isn't emptied. Once it is read, they are saved again.
    #[test]
    fn a_restarted_store_saves_the_favourites_only_once_the_library_is_read() {
        let mut s = started(Init { library: None, ..init() });
        let favourites = |fx: &[Effect]| fx.iter().any(|e| matches!(e, Effect::Save(Save::Favourites(_))));
        let fx = s.applied(Event::Restarted(Thread::Store));
        assert!(!favourites(&fx), "{fx:?}");
        assert!(fx.iter().any(|e| matches!(e, Effect::Save(Save::Resume(_)))), "the rest is saved: {fx:?}");
        s.applied(Event::Library(Box::new(clamshell_library::demo::library())));
        let fx = s.applied(Event::Restarted(Thread::Store));
        assert!(favourites(&fx), "{fx:?}");
    }

    #[test]
    fn a_restarted_brightness_thread_is_sent_the_level_clamshell_set() {
        let mut s = started(init());
        s.applied(Event::Reading(crate::Reading::Status(crate::status::Status { brightness: Some(40), ..Default::default() })));
        assert!(s.applied(Event::Restarted(Thread::Brightness)).is_empty(), "a level only read isn't set");
        s.applied(crate::LevelEvent::Set(crate::Level::Brightness, 70).into());
        let fx = s.applied(Event::Restarted(Thread::Brightness));
        assert!(fx.iter().any(|e| matches!(e, Effect::Brightness { level: 70, .. })), "{fx:?}");
    }

    #[test]
    fn a_restarted_touchpad_thread_is_sent_the_second_screens_layout() {
        use crate::presentation::{Panel, Screens};
        let mut s = started(init());
        let bottom = Panel { pixels: (1240, 1080), millimetres: Some((75, 65)), ..Panel::default() };
        s.applied(crate::Reading::Screens(Box::new(Screens { top: Panel::default(), bottom })).into());
        let fx = s.applied(Event::Restarted(Thread::Touchpad));
        assert!(fx.iter().any(|e| matches!(e, Effect::SizeTouchpad(Some(_)))), "{fx:?}");
    }

    #[test]
    fn a_restarted_notifications_thread_is_sent_nothing_and_they_stay() {
        use crate::notifications::{Notification, NotificationEvent, NotificationId, Urgency};
        let mut s = started(init());
        let n = Notification {
            id: NotificationId::Bus(3),
            app: "mail".into(),
            summary: "new".into(),
            body: String::new(),
            urgency: Urgency::Normal,
            action: None,
            timeout_ms: 0,
        };
        s.applied(NotificationEvent::Notified(Box::new(n)).into());
        assert_eq!(s.applied(Event::Restarted(Thread::Notifications)), []);
        assert!(s.notifications().get(NotificationId::Bus(3)).is_some());
    }

    #[test]
    fn a_restarted_icons_thread_is_asked_again() {
        let mut s = started(crate::Init { device_session: true, ..init() });
        s.observed(vec![crate::session::windows::WindowFacts { pids: vec![500], unit: Some("app-thing.scope".into()), ..win(4, "org.x.Thing") }]);
        let fx = s.applied(Event::Restarted(Thread::Icons));
        assert!(fx.iter().any(|e| matches!(e, Effect::FindIcon { app_id, .. } if app_id == "org.x.Thing")), "{fx:?}");
    }
}
