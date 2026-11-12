//! The device's hardware keys and what they do: volume and brightness up and down, mute, a screenshot,
//! and the Home combinations. Each one says what happened in a notice (see [`crate::bottom::notice`]).

use crate::bottom::notice::NoticeKind;
use crate::out::Out;
use crate::{Compositor, Control, Effect, Level, State};

/// A hardware key, or the same key requested through the control pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HardwareKey {
    VolumeUp,
    VolumeDown,
    Mute,
    BrightnessUp,
    BrightnessDown,
    /// Save both screens to a file. The pad's Home with RB, or a keyboard's Print.
    Screenshot,
    /// Switch the bottom screen between ClamShell's view and the windows moved there (Home + right stick press).
    BottomView,
    /// Home with B, released at once, closes the window in front.
    CloseWindow,
    /// Home with B, held, quits the program in front.
    Quit,
    /// Turn the bottom screen off, or on again (Home+Start).
    BottomPower,
    /// Move the window in front on the top screen to the bottom screen (Home + right stick down).
    WindowDown,
    /// Move the window the bottom screen shows back to the top screen (Home + right stick up).
    WindowUp,
    /// The previous top window of the program shown on top.
    WindowPrevious,
    /// The next top window of the program shown on top.
    WindowNext,
}

impl State {
    /// A hardware key. A level key steps the level and shows it, once it is known. The others take a
    /// screenshot or run their Home combination.
    pub(crate) fn on_hardware_key(&mut self, key: HardwareKey, out: &mut Out) {
        let (level, direction) = match key {
            HardwareKey::VolumeUp => (Level::Volume, 1),
            HardwareKey::VolumeDown => (Level::Volume, -1),
            HardwareKey::BrightnessUp => (Level::Brightness, 1),
            HardwareKey::BrightnessDown => (Level::Brightness, -1),
            // The level is shown only when the mute changed.
            HardwareKey::Mute => {
                if self.levels.toggle_mute(out) {
                    self.bottom.notice_mut().show(NoticeKind::Level(Control::Volume), self.clock.mono());
                }
                return;
            }
            HardwareKey::Screenshot => return out.effects.push(Effect::Compositor(Compositor::Screenshot)),
            HardwareKey::BottomView => return self.choose_tab(self.bottom.view_toggled()),
            HardwareKey::CloseWindow => return self.session.close_front_window(self.bottom.shows_windows(&self.session), out),
            HardwareKey::Quit => return self.session.quit_front(self.bottom.shows_windows(&self.session), out),
            HardwareKey::BottomPower => return self.bottom.toggle_power(self.power(), self.clock.mono()),
            HardwareKey::WindowDown => {
                if self.session.window_down(self.bottom.notice_mut(), self.clock.mono(), out) {
                    self.bottom.show_below();
                }
                return;
            }
            HardwareKey::WindowUp => return self.session.window_up(self.bottom.notice_mut(), self.clock.mono(), out),
            HardwareKey::WindowPrevious => return self.session.step_window(false),
            HardwareKey::WindowNext => return self.session.step_window(true),
        };
        let control = if level == Level::Volume { Control::Volume } else { Control::Brightness };
        let mut known = false;
        self.levels.change(self.clock.mono(), |l| known = l.step(level, direction, out));
        if known {
            self.bottom.notice_mut().show(NoticeKind::Level(control), self.clock.mono());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Compositor;
    use crate::bottom::notice::NoticeKind;
    use crate::levels::Sound;
    use crate::levels::slider::Control;
    use crate::status::Status;
    use crate::testkit::Applied;
    use crate::testkit::{sounds, state};
    use crate::{Effect, Event, Reading};

    #[test]
    fn keys_step_the_levels_and_show_them_for_a_moment() {
        let mut s = state();
        s.applied(Event::tick(100));
        s.applied(Reading::Status(Status { volume: Some(50), brightness: Some(40), ..Status::default() }).into());
        assert_eq!(sounds(&s.applied(Event::HardwareKey(HardwareKey::VolumeUp))), [Sound::Volume(55)]);
        assert_eq!(sounds(&s.applied(Event::HardwareKey(HardwareKey::VolumeDown))), [Sound::Volume(50)]);
        assert_eq!(s.bottom().notice().map(|n| &n.what), Some(&NoticeKind::Level(Control::Volume)));
        assert!(matches!(s.applied(Event::HardwareKey(HardwareKey::BrightnessDown)).as_slice(), [Effect::Brightness { level: 35, .. }]));
        assert_eq!(sounds(&s.applied(Event::HardwareKey(HardwareKey::Mute))), [Sound::Mute(true)]);
        s.applied(Event::tick(101));
        assert!(s.bottom().notice().is_some());
        s.applied(Event::tick(102));
        assert!(s.bottom().notice().is_none(), "gone after two seconds");
    }

    #[test]
    fn the_mute_key_shows_the_level_only_when_it_changes_something() {
        let mut s = state();
        s.applied(Event::tick(100));
        assert_eq!(s.applied(Event::HardwareKey(HardwareKey::VolumeUp)), vec![], "the volume unknown");
        assert!(s.bottom().notice().is_none(), "nor its key");
        assert_eq!(s.applied(Event::HardwareKey(HardwareKey::Mute)), vec![], "the volume unknown");
        assert!(s.bottom().notice().is_none());
        s.applied(Reading::Status(Status { volume: Some(50), ..Status::default() }).into());
        assert_eq!(sounds(&s.applied(Event::HardwareKey(HardwareKey::Mute))), [Sound::Mute(true)]);
        assert_eq!(s.bottom().notice().map(|n| &n.what), Some(&NoticeKind::Level(Control::Volume)));
    }

    #[test]
    fn a_screenshot_is_asked_for_and_its_result_shown() {
        let mut s = state();
        assert_eq!(s.applied(Event::HardwareKey(HardwareKey::Screenshot)), vec![Effect::Compositor(Compositor::Screenshot)]);
        s.applied(Event::Screenshot(Ok("/home/thor/Pictures/Screenshots/a.png".into())));
        assert!(matches!(s.bottom().notice().map(|n| &n.what), Some(NoticeKind::Screenshot(Ok(_)))));
    }
}
