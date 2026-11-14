//! What each screen shows, worked out from the areas' facts when asked. Everything that depends on what
//! is shown (the views, the pad, the rules) reads it here, so they can't disagree.

use std::sync::Arc;

use clamshell_library::BuiltinApp;

use crate::State;

/// What the main screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    /// A window in front: one of a running entry (`program`), or another.
    Window { program: bool },
    /// One of ClamShell's own apps, showing its view `view` (see
    /// [`crate::builtin_apps::BuiltinAppDefinition::view`]).
    App { app: BuiltinApp, view: u8 },
}

impl State {
    /// What the main screen shows.
    pub fn top(&self) -> Top {
        // An app needed now is in front, over anything (see `State::follow_needed`).
        if let Some(app) = crate::builtin_apps::needed(self) {
            return Top::App { app, view: (crate::builtin_apps::definition(app).view)(self) };
        }
        if let Some(w) = self.session.top_window() {
            return Top::Window { program: self.session.running_of(w).is_some() };
        }
        let app = self.session.shown_app().unwrap_or_else(crate::builtin_apps::home);
        Top::App { app, view: (crate::builtin_apps::definition(app).view)(self) }
    }

    /// Whether the top screen is wanted in the headroom mode (`docs/picture.md`, "The headroom mode"): a
    /// window is in front on it whose content has light above white (an HDR description, see
    /// [`crate::colour::ColourDescription::above_white`]), and the screens are on. The brightness thread
    /// decides whether the panel has the room (see [`crate::Reading::Headroom`]); the bottom screen never
    /// takes part.
    pub fn headroom_wanted(&self) -> bool {
        matches!(self.top(), Top::Window { .. })
            && self.idle.stage() < crate::idle::Stage::Off
            && self.session.top_window().and_then(|w| w.colour.as_deref()).is_some_and(|colour| colour.above_white())
    }

    /// The top screen's backlight as the brightness thread last reported it, for the compositor to draw the
    /// top screen's light to match (see [`crate::levels::Headroom`]).
    pub fn headroom(&self) -> Option<crate::levels::Headroom> {
        self.levels.headroom()
    }

    /// The entry the settings panel edits: the program's whose window is in front, or what the app in front
    /// says (see [`crate::builtin_apps::BuiltinAppDefinition::subject`]).
    pub(crate) fn subject(&self) -> Option<Arc<str>> {
        match self.top() {
            Top::Window { program: true } => self.session.top_window().and_then(|w| self.session.owner_of(w)).or_else(|| self.session.program().cloned()),
            Top::App { app, .. } => (crate::builtin_apps::definition(app).subject)(self),
            Top::Window { program: false } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::colour::{ColourDescription, ColourPrimaries, TransferFunction};
    use crate::testkit::*;
    use crate::*;

    fn pq() -> Option<Arc<ColourDescription>> {
        Some(Arc::new(ColourDescription { primaries: ColourPrimaries::Bt2020, transfer: TransferFunction::Pq, luminance: None, target: None }))
    }

    /// The headroom mode each brightness command asks for, in order.
    fn headroom(fx: &[Effect]) -> Vec<bool> {
        fx.iter().filter_map(|e| if let Effect::Brightness { headroom, .. } = e { Some(*headroom) } else { None }).collect()
    }

    /// The headroom mode is asked of the brightness thread, with the brightness, while a window whose
    /// content has light above white is in front on the top screen and the screens are on, and not asked
    /// again while that holds: an SDR window in front, a change of its colour to SDR, ClamShell's own app in
    /// front, the lid closed (the screens off) and the window closing each end it, and coming back each
    /// starts it again.
    #[test]
    fn the_headroom_mode_is_wanted_while_a_window_above_white_is_in_front_on_the_top_screen() {
        let mut s = started(Init { brightness: Brightness { level: Some(40), shares: Vec::new() }, ..init() });
        s.applied(Event::tick(1000));
        let one = launch_of("one");
        let hdr = WindowFacts { colour: pq(), ..win_of(7, "one", &one) };
        s.applied(WindowEvent::Opened(hdr.clone()).into());
        let fx = s.applied(WindowEvent::Activate(7).into());
        assert!(fx.contains(&Effect::Brightness { level: 40, bottom: 40, shares: Vec::new(), headroom: true }), "{fx:?}");
        assert!(s.headroom_wanted());
        assert_eq!(headroom(&s.applied(WindowEvent::Activate(7).into())), [] as [bool; 0], "the same: nothing again");
        // Its colour SDR, then HDR again.
        assert_eq!(headroom(&s.applied(WindowEvent::Changed(WindowFacts { colour: None, ..hdr.clone() }).into())), [false]);
        assert_eq!(headroom(&s.applied(WindowEvent::Changed(hdr.clone()).into())), [true]);
        // Another window in front, an SDR one.
        let mut fx = s.applied(WindowEvent::Opened(win_of(8, "one", &one)).into());
        fx.extend(s.applied(WindowEvent::Activate(8).into()));
        assert_eq!(s.session().top_window().map(|w| w.id), Some(8));
        assert_eq!(headroom(&fx), [false]);
        assert_eq!(headroom(&s.applied(WindowEvent::Activate(7).into())), [true]);
        // ClamShell's own app in front.
        launch_now(&mut s, "builtin:help");
        assert!(matches!(s.top(), Top::App { .. }), "{:?}", s.top());
        assert_eq!(headroom(&s.applied(Event::tick(1001))), [false]);
        tap(&mut s, Id::CloseHelp);
        assert_eq!(headroom(&s.applied(WindowEvent::Activate(7).into())), [true]);
        // The screens off with the lid closed, and on again.
        assert_eq!(headroom(&s.applied(Event::Idle(crate::idle::IdleEvent::Lid(true)))), [false]);
        assert_eq!(headroom(&s.applied(Event::Idle(crate::idle::IdleEvent::Lid(false)))), [true]);
        // Gone.
        s.applied(WindowEvent::Closed(8).into());
        assert_eq!(headroom(&s.applied(WindowEvent::Closed(7).into())), [false]);
    }

    /// The bottom screen never takes part: an HDR window there, with an SDR one on top, wants no headroom.
    #[test]
    fn an_hdr_window_on_the_bottom_screen_wants_no_headroom() {
        let mut s = started(Init { brightness: Brightness { level: Some(40), shares: Vec::new() }, ..init() });
        let one = launch_of("one");
        s.observed(vec![WindowFacts { colour: pq(), ..win_of(7, "one", &one) }, win_of(8, "one", &one)]);
        s.applied(WindowEvent::Activate(7).into());
        assert!(s.headroom_wanted());
        s.applied(Event::HardwareKey(HardwareKey::WindowDown));
        assert_eq!(s.session().bottom_window().map(|w| w.id), Some(7));
        assert_eq!(s.session().top_window().map(|w| w.id), Some(8));
        assert!(!s.headroom_wanted());
    }

    /// Before ClamShell has set the brightness, the headroom mode sets it at the level read, which the
    /// top's backlight is driven brighter than.
    #[test]
    fn the_headroom_mode_sets_the_brightness_read_when_none_was_set() {
        let mut s = state();
        s.applied(Reading::Status(crate::status::Status { brightness: Some(55), ..Default::default() }).into());
        assert_eq!(headroom(&s.applied(Event::tick(1000))), [] as [bool; 0], "nothing set before");
        let one = launch_of("one");
        s.applied(WindowEvent::Opened(WindowFacts { colour: pq(), ..win_of(7, "one", &one) }).into());
        let fx = s.applied(WindowEvent::Activate(7).into());
        assert!(fx.contains(&Effect::Brightness { level: 55, bottom: 55, shares: Vec::new(), headroom: true }), "{fx:?}");
    }

    /// The brightness thread's report of the top's backlight is kept for the compositor, which draws the
    /// top screen's light at `user / set` of the panel's.
    #[test]
    fn the_top_backlights_report_is_kept_for_the_compositor() {
        let mut s = state();
        assert_eq!(s.headroom(), None);
        let report = crate::levels::Headroom { user: 1024, set: 2048, available: 3072, room: 400 };
        s.applied(Reading::Headroom(report).into());
        assert_eq!(s.headroom(), Some(report));
        assert_eq!((report.scale(), report.available(), report.room()), (2.0, 3.0, 4.0));
    }
}
