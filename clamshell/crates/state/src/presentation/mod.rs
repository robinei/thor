//! Presentation policy is shared by client types. Geometry and buffer transforms belong to the host.

pub mod modes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct WindowLimits {
    pub min: (u32, u32),
    pub max: (u32, u32),
}
impl WindowLimits {
    pub fn fixed_size(self) -> Option<(u32, u32)> {
        (self.min.0 > 0 && self.min.1 > 0 && self.min == self.max).then_some(self.min)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum WindowRole {
    #[default]
    Normal,
    Dialog,
    Splash,
    Utility,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WindowLayout {
    Fullscreen,
    Centred,
}
/// How a window's picture is brought to the screen (see [`crate::settings::Size`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WindowScale {
    /// Fitted, in the picture's shape.
    Fit,
    /// The largest whole multiple of the picture that fits, nearest-neighbour.
    Integer,
    /// Filling the screen, its shape aside.
    Stretch,
    /// At its own size, fitted down if larger.
    Native,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WindowPresentation {
    pub layout: WindowLayout,
    pub scale: WindowScale,
}

/// The screens as the compositor has them (see [`crate::Reading::Screens`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Screens {
    pub top: Panel,
    pub bottom: Panel,
}

/// One screen as the compositor has it, turned as it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Panel {
    /// Its colour as clients are told it: what a curve is shown within.
    pub colour: crate::colour::ColourDescription,
    /// Its size in pixels. A game's resolution is a fraction of the top screen's; the second screen's is
    /// the virtual touchpad's.
    pub pixels: (u32, u32),
    /// Its size in millimetres, from its connector or else the device profile, if either says.
    pub millimetres: Option<(u32, u32)>,
}

impl Panel {
    /// Its pixels per millimetre. Pixels are taken as square, and the density is the longer side's, whose
    /// whole millimetres are the smaller share of it.
    pub fn pixels_per_mm(&self) -> Option<f32> {
        let (mm_w, mm_h) = self.millimetres?;
        let (pixels, mm) = if mm_w >= mm_h { (self.pixels.0, mm_w) } else { (self.pixels.1, mm_h) };
        (pixels > 0 && mm > 0).then(|| pixels as f32 / mm as f32)
    }
}

/// What the compositor said that windows are presented on: the screens, the top screen's refresh rates,
/// Xwayland's modes, and the last histogram it measured.
#[derive(Debug, Default)]
pub struct Presentation {
    /// The screens, as the compositor last said (see [`crate::Reading::Screens`]).
    screens: Screens,
    /// The top screen's refresh rates (see [`crate::Reading::DisplayModes`]).
    display_modes: modes::DisplayModes,
    /// The last histogram the compositor measured (see [`crate::Reading::Histogram`]).
    histogram: Option<crate::colour::Histogram>,
    /// The sizes of Xwayland's modes (see [`crate::Reading::XwaylandModes`]).
    xwayland_modes: Vec<(u32, u32)>,
}

impl Presentation {
    pub(crate) fn read_screens(&mut self, screens: Screens) {
        self.screens = screens;
    }

    pub(crate) fn read_display_modes(&mut self, modes: modes::DisplayModes) {
        self.display_modes = modes;
    }

    pub(crate) fn read_histogram(&mut self, histogram: crate::colour::Histogram) {
        self.histogram = Some(histogram);
    }

    pub(crate) fn read_xwayland_modes(&mut self, modes: Vec<(u32, u32)>) {
        self.xwayland_modes = modes;
    }

    /// Screen `down`'s colour (the second's, or the top's), as the compositor describes it.
    pub(crate) fn screen_colour(&self, down: bool) -> crate::colour::ColourDescription {
        if down { self.screens.bottom.colour } else { self.screens.top.colour }
    }

    /// The top screen's size, once the compositor has said.
    pub fn top_size(&self) -> Option<(u32, u32)> {
        Some(self.screens.top.pixels).filter(|(w, h)| *w > 0 && *h > 0)
    }

    pub fn display_modes(&self) -> &modes::DisplayModes {
        &self.display_modes
    }

    /// The second screen, as the virtual touchpad has it, once the compositor has said its size in pixels
    /// and in millimetres.
    pub(crate) fn touchpad(&self) -> Option<crate::bottom::touch::TouchLayout> {
        let bottom = self.screens.bottom;
        let resolution = bottom.pixels_per_mm()?.round().max(1.0) as u32;
        (bottom.pixels.0 > 0 && bottom.pixels.1 > 0).then_some(crate::bottom::touch::TouchLayout { pixels: bottom.pixels, resolution })
    }

    pub fn histogram(&self) -> Option<crate::colour::Histogram> {
        self.histogram
    }

    pub(crate) fn xwayland_modes(&self) -> &[(u32, u32)] {
        &self.xwayland_modes
    }
}

/// How a window's picture is shown: its clarity settings (see [`crate::State::window_clarity`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Clarity {
    pub resolution: crate::settings::Resolution,
    pub scaling: crate::settings::Scaling,
    /// Whether the picture is shown at a whole multiple, nearest-neighbour ([`WindowScale::Integer`]), so
    /// that [`Clarity::scaling`] does nothing.
    pub integer: bool,
    pub anti_aliasing: crate::settings::AntiAliasing,
    /// The sharpening's strength in percent, 0 for none.
    pub sharpen: u16,
}

impl crate::session::windows::WindowFacts {
    /// How the window is shown at `size` (see [`crate::settings::Size`]): dialogs, popups and windows of a
    /// fixed size centred at their own size, other windows filling the screen, a game's scaled to it.
    /// `screen` is the sizes its screen may tell it it has (what each resolution gives it, and an X11
    /// window Xwayland's modes): a window fixed at one of them fills the screen too, as a game Wine shows
    /// as a window of the screen's mode. A size other than Default shows a main window (not a dialog or
    /// popup) filling the screen as it says, whatever its own size.
    pub fn presentation(&self, game: bool, screen: &[(u32, u32)], size: crate::settings::Size) -> WindowPresentation {
        use crate::settings::Size;
        let main = self.parent.is_none() && self.role == WindowRole::Normal;
        let scale = match size {
            Size::Fit => WindowScale::Fit,
            Size::Integer => WindowScale::Integer,
            Size::Stretch => WindowScale::Stretch,
            Size::Default => {
                let fixed = self.limits.fixed_size().is_some_and(|size| !screen.contains(&size));
                let centred = !main || fixed;
                return WindowPresentation {
                    layout: if centred { WindowLayout::Centred } else { WindowLayout::Fullscreen },
                    scale: if game && !centred { WindowScale::Fit } else { WindowScale::Native },
                };
            }
        };
        match main {
            true => WindowPresentation { layout: WindowLayout::Fullscreen, scale },
            false => WindowPresentation { layout: WindowLayout::Centred, scale: WindowScale::Native },
        }
    }
}

impl crate::State {
    pub fn window_presentation(&self, id: i64) -> Option<WindowPresentation> {
        let window = self.session().window(id)?;
        // The entry it started with, as the settings below, rather than searching the library.
        let game = self.session().running_of(window).and_then(|r| r.entry.as_deref()).is_some_and(crate::Entry::is_game);
        // What the top screen may tell its windows: a game is told its resolution when it starts, which may
        // have changed since, and an X11 game the modes Xwayland offers, one of which it may switch to. The
        // second's size isn't known here, and games are shown on the top one. Only whether the window's
        // fixed size is one of these matters, so that is all that is passed on.
        let offers = |size: (u32, u32)| {
            use crate::settings::{Choice, Resolution, Setting};
            let below = self.session().below(id);
            let told = self
                .presentation()
                .top_size()
                .filter(|_| !below)
                .is_some_and(|top| Setting::Resolution.choices().iter().any(|value| Resolution::of(*value).size_on(top) == size));
            told || (window.x11 && !below && self.presentation().xwayland_modes().contains(&size))
        };
        let offered = window.limits.fixed_size().filter(|size| offers(*size));
        let size = self.session().running_of(window).map_or_else(Default::default, |r| self.settings_of(&r.id).choice());
        Some(window.presentation(game, offered.as_slice(), size))
    }

    /// The tone curve for window `id`'s content: the curve chosen for the program running it, in its
    /// settings in force (see [`crate::settings::Setting::Curve`]). None for Default colours, for a curve
    /// that is gone, and for a window no launch runs.
    pub fn window_curve(&self, id: i64) -> Option<crate::curve::Curve> {
        let window = self.session().window(id)?;
        let running = self.session().running_of(window)?;
        let chosen = self.settings_of(&running.id).get(crate::settings::Setting::Curve);
        self.curving().in_force(chosen).copied()
    }

    /// The HUD for window `id`: the one in the settings in force for the program running it. Off for a
    /// window no launch runs.
    pub fn window_hud(&self, id: i64) -> crate::settings::Hud {
        let Some(running) = self.session().window(id).and_then(|window| self.session().running_of(window)) else {
            return crate::settings::Hud::Off;
        };
        self.settings_of(&running.id).choice()
    }

    /// Whether the Resolution set for the program the settings panel edits waits for its next start: it runs,
    /// and was told another when it started.
    pub fn resolution_waits(&self) -> bool {
        let Some(program) = self.panel().editing().map(|p| p.id.clone()) else { return false };
        let set: crate::settings::Resolution = crate::settings::Choice::of(self.panel().tile_value(crate::settings::Setting::Resolution));
        self.session().running(&program).and_then(|r| r.told).is_some_and(|told| told != set)
    }

    /// The HDR content peak set for window `id`'s program, in the content's nits (see
    /// [`crate::settings::Setting::HdrPeak`]): 0 takes what it declares, as for a window no launch runs.
    pub fn window_hdr_peak(&self, id: i64) -> u16 {
        let running = self.session().window(id).and_then(|window| self.session().running_of(window));
        running.map_or(0, |running| self.settings_of(&running.id).get(crate::settings::Setting::HdrPeak))
    }

    /// How window `id`'s picture is shown (`docs/picture.md`): the clarity settings in force for the program
    /// running it; the defaults (native, bilinear, nothing more) for a window no launch runs.
    pub fn window_clarity(&self, id: i64) -> Clarity {
        use crate::settings::Setting;
        let Some(running) = self.session().window(id).and_then(|window| self.session().running_of(window)) else {
            return Clarity::default();
        };
        let v = self.settings_of(&running.id);
        let integer = self.window_presentation(id).is_some_and(|p| p.scale == WindowScale::Integer);
        Clarity { resolution: v.choice(), scaling: v.choice(), integer, anti_aliasing: v.choice(), sharpen: v.get(Setting::Sharpen) }
    }

    /// The UI scale window `id` is drawn at, as a factor (see [`crate::settings::UiScale`]): the one in the
    /// settings in force for the program running it, on the screen it is on; 1 for a game's window and an
    /// X11 one. A window no launch runs takes All's.
    pub fn window_ui_scale(&self, id: i64) -> f64 {
        let Some(window) = self.session().window(id) else { return 1.0 };
        if window.x11 {
            return 1.0;
        }
        let running = self.session().running_of(window);
        let game = running.and_then(|r| r.entry.as_deref()).is_some_and(crate::Entry::is_game);
        self.ui_scale(running.map(|r| &*r.id), game, self.session().below(id))
    }

    /// The UI scale of a client's process (see [`crate::State::process_game`]) before its windows are known, as
    /// [`crate::State::window_ui_scale`] gives it on the top screen: what its surfaces are told when they are
    /// made, until a window of theirs is placed.
    pub fn process_ui_scale(&self, unit: Option<&str>, game: Option<&str>) -> f64 {
        let id = self.session().entry_of_process(unit, game);
        let is_game = id.as_deref().and_then(|id| self.session().settings_entry(self.library_view().library(), id)).is_some_and(crate::Entry::is_game);
        self.ui_scale(id.as_deref(), is_game, false)
    }

    /// The UI scale of `entry`'s windows on the bottom screen if `below`, else the top: 1 for a game's,
    /// else its setting, whose Auto is the screen's (the device profile's). With no entry, All's.
    fn ui_scale(&self, entry: Option<&str>, game: bool, below: bool) -> f64 {
        use crate::settings::UiScale;
        if game {
            return 1.0;
        }
        let values = entry.map_or(self.prefs().settings().global, |id| self.settings_of(id));
        let screen = if below { self.profile().bottom.ui_scale } else { self.profile().top.ui_scale };
        f64::from(values.choice::<UiScale>().percent(screen).max(1)) / 100.0
    }

    /// Whether the UI scale does nothing for what the settings panel edits: a game, or the runner of the
    /// game the panel is about (see [`crate::State::window_ui_scale`]).
    pub fn ui_scale_inert(&self) -> bool {
        let panel = self.panel();
        let game = |id: &str| self.session().settings_entry(self.library_view().library(), id).is_some_and(crate::Entry::is_game);
        panel.editing().is_some() && panel.context().is_some_and(|c| game(&c.id))
    }

    /// The game a client's process is (see [`crate::session::Session::running_of_process`]): its resolution,
    /// and whether it shows a window on the second screen (a dual-screen emulator, by its rule to move one
    /// down). None for a process of anything else.
    pub fn process_game(&self, unit: Option<&str>, game: Option<&str>) -> Option<(crate::settings::Resolution, bool)> {
        let id = self.session().entry_of_process(unit, game)?;
        let game = self.session().entry(self.library_view().library(), &id).is_some_and(crate::Entry::is_game);
        let dual = self.session().window_rules().list().iter().any(|rule| *rule.owner == *id);
        game.then(|| (self.settings_of(&id).choice(), dual))
    }

    /// The frame rate cap for window `id`: the one in the settings in force for the program running it.
    /// None for no cap, and for a window no launch runs.
    pub fn window_fps_cap(&self, id: i64) -> Option<u16> {
        let window = self.session().window(id)?;
        let running = self.session().running_of(window)?;
        Some(self.settings_of(&running.id).get(crate::settings::Setting::FpsCap)).filter(|cap| *cap > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panels_density_is_its_longer_sides_taking_pixels_as_square() {
        let panel = |pixels, millimetres| Panel { pixels, millimetres, ..Panel::default() };
        // 1240 by 1080 pixels on 75 by 65 mm: 16.53 by 16.62 per mm, the difference only the rounding of
        // whole millimetres.
        assert_eq!(panel((1240, 1080), Some((75, 65))).pixels_per_mm(), Some(1240.0 / 75.0));
        assert_eq!(panel((1080, 1240), Some((65, 75))).pixels_per_mm(), Some(1240.0 / 75.0), "turned, the same side");
        assert_eq!(panel((1240, 1080), None).pixels_per_mm(), None);
        assert_eq!(panel((0, 0), Some((75, 65))).pixels_per_mm(), None);
        assert_eq!(panel((1240, 1080), Some((0, 0))).pixels_per_mm(), None);
    }
    use crate::session::windows::WindowFacts;
    use crate::settings::Size;

    #[test]
    fn a_size_shows_main_windows_as_it_says_whatever_their_size_but_not_dialogs() {
        let launcher = WindowFacts { limits: WindowLimits { min: (500, 300), max: (500, 300) }, ..WindowFacts::default() };
        assert_eq!(launcher.presentation(true, &[], Size::Default).layout, WindowLayout::Centred, "by default, at its own size");
        for (size, scale) in [(Size::Fit, WindowScale::Fit), (Size::Integer, WindowScale::Integer), (Size::Stretch, WindowScale::Stretch)] {
            assert_eq!(launcher.presentation(true, &[], size), WindowPresentation { layout: WindowLayout::Fullscreen, scale });
            assert_eq!(launcher.presentation(false, &[], size).scale, scale, "any program's");
        }
        let dialog = WindowFacts { parent: Some(1), ..WindowFacts::default() };
        assert_eq!(dialog.presentation(true, &[], Size::Stretch), WindowPresentation { layout: WindowLayout::Centred, scale: WindowScale::Native });
    }

    #[test]
    fn a_windows_fps_cap_is_the_one_set_for_its_program() {
        use crate::testkit::*;
        use crate::{Id, SettingsId, Tab, settings::Setting};
        let mut s = state();
        launch(&mut s, "zelda-lttp");
        show_window(&mut s, "zelda-lttp", 7);
        assert_eq!(s.window_fps_cap(7), None, "no cap");
        tap(&mut s, Id::Tab(Tab::Settings));
        tap(&mut s, Id::Settings(SettingsId::Tile(Setting::FpsCap)));
        assert_eq!(s.window_fps_cap(7), Some(30));
        assert_eq!(s.window_fps_cap(99), None, "no such window");
    }
    /// A program's Wayland windows are drawn at its UI scale. Auto is the screen's own, from the device
    /// profile, so a window moved down takes the second screen's; a game's windows and X11 windows are at
    /// 1 whatever the setting says. A client's process is told its entry's scale on the top screen.
    #[test]
    fn a_windows_ui_scale_is_its_screens_unless_set_and_a_games_is_one() {
        use crate::settings::{Setting, Settings};
        use crate::testkit::*;
        let mut s = started(crate::Init { profile: crate::DeviceProfile::thor(), ..init() });
        let game = launch(&mut s, "zelda-lttp");
        show_window(&mut s, "zelda-lttp", 7);
        launch_now(&mut s, "desktop:foot");
        start(&mut s, "desktop:foot");
        let foot = s.session().units().iter().find(|u| u.key == clamshell_library::key_of("desktop:foot")).map(crate::LaunchUnit::service);
        // (Opened, not observed: the game's window stays.)
        s.applied(crate::WindowEvent::Opened(WindowFacts { unit: foot.clone(), ..win(8, "foot") }).into());
        s.applied(crate::WindowEvent::Activate(8).into());
        assert_eq!(s.session().windows().len(), 2);
        assert_eq!((s.window_ui_scale(7), s.window_ui_scale(8)), (1.0, 1.5), "a game's at 1, an app's at the top screen's");
        assert_eq!(s.process_ui_scale(foot.as_deref(), None), 1.5);
        assert_eq!(s.process_ui_scale(Some(&game.service()), None), 1.0);
        assert_eq!(s.process_ui_scale(None, None), 1.5, "no entry's: All's");
        s.applied(crate::Event::HardwareKey(crate::HardwareKey::WindowDown));
        assert!(s.session().below(8));
        assert_eq!(s.window_ui_scale(8), 1.75, "the second screen's");
        let set = |s: &mut crate::State, entry: Option<&str>, percent| {
            let entry: Option<std::sync::Arc<str>> = entry.map(Into::into);
            Settings::set(s.settings_mut(), entry.as_ref(), Setting::UiScale, Some(percent));
        };
        set(&mut s, Some("desktop:foot"), 125);
        set(&mut s, Some("zelda-lttp"), 200);
        assert_eq!((s.window_ui_scale(7), s.window_ui_scale(8)), (1.0, 1.25), "set: on either screen; a game's still at 1");
        assert_eq!(s.process_ui_scale(foot.as_deref(), None), 1.25);
        set(&mut s, None, 200);
        assert_eq!(s.window_ui_scale(8), 1.25, "its own over All's");
        s.applied(crate::WindowEvent::Opened(WindowFacts { x11: true, unit: foot, ..win(9, "xterm") }).into());
        assert_eq!(s.window_ui_scale(9), 1.0, "an X11 window's");
        assert_eq!(s.window_ui_scale(99), 1.0, "no such window");
    }

    /// The UI scale's tile steps through its scales and applies to the program's windows at once; for a
    /// game it does nothing.
    #[test]
    fn the_ui_scale_tile_applies_at_once_and_does_nothing_for_a_game() {
        use crate::settings::Setting;
        use crate::testkit::*;
        use crate::{Id, SettingsId, Tab};
        let mut s = started(crate::Init { profile: crate::DeviceProfile::thor(), ..init() });
        launch_now(&mut s, "desktop:foot");
        start(&mut s, "desktop:foot");
        show_window(&mut s, "desktop:foot", 8);
        tap(&mut s, Id::Tab(Tab::Settings));
        assert_eq!(s.panel().context().map(|c| &*c.id), Some("desktop:foot"));
        assert!(!s.ui_scale_inert());
        let mut seen = Vec::new();
        for _ in 0..6 {
            tap(&mut s, Id::Settings(SettingsId::Tile(Setting::UiScale)));
            seen.push((s.panel().tile_value(Setting::UiScale), s.window_ui_scale(8)));
        }
        assert_eq!(seen, [(100, 1.0), (125, 1.25), (150, 1.5), (175, 1.75), (200, 2.0), (0, 1.5)]);
        launch(&mut s, "zelda-lttp");
        show_window(&mut s, "zelda-lttp", 7);
        tap(&mut s, Id::Tab(Tab::Settings));
        assert_eq!(s.panel().context().map(|c| &*c.id), Some("zelda-lttp"));
        assert!(s.ui_scale_inert(), "a game's own level");
        tap(&mut s, Id::Settings(SettingsId::Tile(Setting::UiScale)));
        assert_eq!(s.window_ui_scale(7), 1.0);
        tap(&mut s, Id::Settings(SettingsId::Scope(crate::SettingsLevel::Global)));
        assert!(!s.ui_scale_inert(), "All's is the apps' too");
    }

    /// A game is told its resolution when it starts: a change waits for its next start, and the tile says
    /// so until the setting is back to what it was told, or the game starts again.
    #[test]
    fn a_resolution_change_waits_for_the_games_next_start() {
        use crate::testkit::*;
        use crate::{Id, SettingsId, Tab, settings::Resolution, settings::Setting};
        let mut s = state();
        let launch = launch(&mut s, "zelda-lttp");
        tap(&mut s, Id::Tab(Tab::Settings));
        let unit = Some(launch.service());
        s.applied(crate::Event::Reading(crate::Reading::Told { unit: unit.clone(), game: None, resolution: Resolution::Native }));
        assert!(!s.resolution_waits(), "as it was told");
        tap(&mut s, Id::Settings(SettingsId::Tile(Setting::Resolution)));
        assert!(s.resolution_waits(), "changed while it runs");
        // Started again with it: told the new one.
        let set: Resolution = crate::settings::Choice::of(s.panel().tile_value(Setting::Resolution));
        s.applied(crate::Event::Reading(crate::Reading::Told { unit, game: None, resolution: set }));
        assert!(!s.resolution_waits());
    }
    /// A launch's program can connect before systemd lists its unit, as a service's program starts with
    /// it: it is its game's already, and the resolution it was told is kept once it runs.
    #[test]
    fn a_game_connecting_before_its_unit_is_listed_is_its_entrys() {
        use crate::testkit::*;
        use crate::{Effect, settings::Resolution};
        let mut s = state();
        let mut fx = tap(&mut s, entry("zelda-lttp"));
        fx.extend(tap(&mut s, entry("zelda-lttp")));
        let unit = fx.iter().find_map(|e| if let Effect::Launch { unit, .. } = e { Some(unit.service()) } else { None });
        assert!(s.process_game(unit.as_deref(), None).is_some(), "a game, though its unit isn't listed yet");
        s.applied(crate::Event::Reading(crate::Reading::Told { unit, game: None, resolution: Resolution::Half }));
        start(&mut s, "zelda-lttp");
        assert_eq!(s.session().running_entries().iter().find(|r| &*r.id == "zelda-lttp").and_then(|r| r.told), Some(Resolution::Half));
    }
    #[test]
    fn dialogs_and_fixed_windows_are_centred_and_games_fit_ignored_sizes() {
        let mut window = WindowFacts::default();
        assert_eq!(window.presentation(false, &[], Size::Default), WindowPresentation { layout: WindowLayout::Fullscreen, scale: WindowScale::Native });
        assert_eq!(window.presentation(true, &[], Size::Default), WindowPresentation { layout: WindowLayout::Fullscreen, scale: WindowScale::Fit });
        window.parent = Some(7);
        assert_eq!(window.presentation(true, &[], Size::Default), WindowPresentation { layout: WindowLayout::Centred, scale: WindowScale::Native });
        window.parent = None;
        window.limits = WindowLimits { min: (640, 480), max: (640, 480) };
        assert_eq!(window.limits.fixed_size(), Some((640, 480)));
        assert_eq!(window.presentation(true, &[], Size::Default).layout, WindowLayout::Centred);
        window.limits.max = (0, 0);
        assert_eq!(window.limits.fixed_size(), None);
        assert_eq!(window.presentation(true, &[], Size::Default).layout, WindowLayout::Fullscreen);
        for role in [WindowRole::Dialog, WindowRole::Splash, WindowRole::Utility] {
            window.role = role;
            assert_eq!(window.presentation(false, &[], Size::Default).layout, WindowLayout::Centred);
        }
    }
    #[test]
    fn a_game_window_fixed_at_its_screens_mode_fills_the_screen() {
        // As Wine shows a game: a window fixed at the mode.
        let window = WindowFacts { limits: WindowLimits { min: (1200, 675), max: (1200, 675) }, ..WindowFacts::default() };
        let screen = [(1200, 675), (1000, 562)];
        assert_eq!(window.presentation(true, &screen, Size::Default), WindowPresentation { layout: WindowLayout::Fullscreen, scale: WindowScale::Fit });
        let lower = WindowFacts { limits: WindowLimits { min: (1000, 562), max: (1000, 562) }, ..WindowFacts::default() };
        assert_eq!(lower.presentation(true, &screen, Size::Default).scale, WindowScale::Fit, "at the game's resolution, scaled up");
        let small = WindowFacts { limits: WindowLimits { min: (800, 600), max: (800, 600) }, ..WindowFacts::default() };
        assert_eq!(small.presentation(true, &screen, Size::Default).layout, WindowLayout::Centred, "another fixed size stays centred");
    }
}
