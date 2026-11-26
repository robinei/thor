//! Where a window is shown and how: its viewport on its screen, its origin and scale by its presentation
//! (native, fitted, integer, stretched; for a game, its picture brought to the screen), and the size it is
//! configured to. Drawing and input use the same [`Geometry`], so a touch lands where the picture is drawn,
//! and the black around a window is no window's.
//!
//! A window at a UI scale (`State::window_ui_scale`) is configured in its own, logical, size: its area
//! divided by the scale. At its own size it is shown at the scale, so its surfaces' coordinates, which
//! input is given in, are logical, and a client that drew its buffer for the scale has its pixels shown
//! one to one.

use clamshell_state::presentation::{WindowLayout, WindowPresentation, WindowScale};
use clamshell_state::session::windows::WindowFacts;
use smithay::utils::{Logical, Point, Rectangle, Scale, Size};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Geometry {
    pub viewport: Rectangle<i32, Logical>,
    pub native: Rectangle<i32, Logical>,
    pub origin: Point<f64, Logical>,
    /// The same on both axes, but for a picture whose shape isn't its window's (see [`Geometry::new`]).
    pub scale: Scale<f64>,
}

/// How a game's picture is shown (see [`Geometry::new`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Picture {
    /// The size of its buffer, the part shown (see `Surface::picture`).
    pub size: Option<Size<i32, Logical>>,
    /// Where it is shown in its window, in the window's surface's coordinates: all of it, or for Wine's at a
    /// mode of another shape, part, between Wine's own bars.
    pub place: Option<Rectangle<i32, Logical>>,
}

impl Geometry {
    /// The window of `native` geometry in `viewport`, as `policy` says. For a window scaled to the screen,
    /// it is its `picture`'s place that is brought to it (the window around it, Wine's bars, follows): a
    /// buffer whose shape is more than 2 % off its place's (a mode a viewport stretches over the screen) is
    /// fitted in its own shape, between bars; at Integer the picture is shown at the largest whole multiple
    /// of its buffer that fits (fitted as usual if even once doesn't); at Stretch it fills the viewport. At
    /// its own size (Native) it is shown at the UI scale `ui`, fitted down if larger.
    pub fn new(viewport: Rectangle<i32, Logical>, native: Rectangle<i32, Logical>, policy: WindowPresentation, picture: Picture, ui: f64) -> Option<Self> {
        if native.size.w <= 0 || native.size.h <= 0 {
            return None;
        }
        // Only a window scaled to the screen: a video player's viewport may stretch on purpose (anamorphic
        // video).
        let scaled = policy.layout == WindowLayout::Fullscreen && policy.scale != WindowScale::Native;
        let buffer = picture.size.filter(|b| b.w > 0 && b.h > 0 && scaled);
        let frame = picture.place.filter(|p| p.size.w > 0 && p.size.h > 0 && buffer.is_some()).unwrap_or(native);
        let ratio = |s: Size<i32, Logical>| s.w as f64 / s.h as f64;
        let shape = buffer.filter(|b| (ratio(*b) / ratio(frame.size) - 1.0).abs() > 0.02).unwrap_or(frame.size);
        let whole = buffer.filter(|_| policy.scale == WindowScale::Integer).and_then(|b| {
            let times = (viewport.size.w / b.w).min(viewport.size.h / b.h);
            (times >= 1).then(|| Size::<i32, Logical>::from((b.w * times, b.h * times)))
        });
        let shown = match whole {
            Some(s) => (s.w as f64, s.h as f64),
            None if policy.scale == WindowScale::Stretch => (viewport.size.w as f64, viewport.size.h as f64),
            None => {
                let fit = (viewport.size.w as f64 / shape.w as f64).min(viewport.size.h as f64 / shape.h as f64);
                let fit = if policy.scale == WindowScale::Native { fit.min(ui) } else { fit };
                (shape.w as f64 * fit, shape.h as f64 * fit)
            }
        };
        let scale = Scale::from((shown.0 / frame.size.w as f64, shown.1 / frame.size.h as f64));
        // The picture's corner on a whole pixel, so that a picture shown at a whole multiple keeps its pixels'
        // edges: the window's too, and the picture's offset in it rounded as it is drawn.
        let x = viewport.loc.x as f64 + ((viewport.size.w as f64 - shown.0) / 2.0).floor() - (frame.loc.x as f64 * scale.x).round();
        let y = viewport.loc.y as f64 + ((viewport.size.h as f64 - shown.1) / 2.0).floor() - (frame.loc.y as f64 * scale.y).round();
        Some(Self { viewport, native, origin: (x, y).into(), scale })
    }

    pub fn surface_coords(&self, position: Point<f64, Logical>) -> Point<f64, Logical> {
        ((position.x - self.origin.x) / self.scale.x, (position.y - self.origin.y) / self.scale.y).into()
    }

    /// The same, with `from`, a screen's area, brought into `to` in its own shape: scaled to fit and
    /// centred, as the overview shows a screen in a cell.
    pub fn mapped(&self, from: Rectangle<i32, Logical>, to: Rectangle<i32, Logical>) -> Self {
        let k = (to.size.w as f64 / from.size.w.max(1) as f64).min(to.size.h as f64 / from.size.h.max(1) as f64);
        let x = to.loc.x as f64 + (to.size.w as f64 - from.size.w as f64 * k) / 2.0;
        let y = to.loc.y as f64 + (to.size.h as f64 - from.size.h as f64 * k) / 2.0;
        let point = |p: Point<f64, Logical>| Point::<f64, Logical>::from((x + (p.x - from.loc.x as f64) * k, y + (p.y - from.loc.y as f64) * k));
        let corner = point(self.viewport.loc.to_f64());
        let size = (self.viewport.size.w as f64 * k, self.viewport.size.h as f64 * k);
        let viewport = Rectangle::new(corner.to_i32_round(), (size.0.round() as i32, size.1.round() as i32).into());
        Self { viewport, native: self.native, origin: point(self.origin), scale: Scale::from((self.scale.x * k, self.scale.y * k)) }
    }

    /// Whether a surface of `size` with a buffer of `buffer` pixels has them shown one to one, to within the
    /// rounding to whole pixels drawing does: at its own size, or drawn for the scale it is shown at (a
    /// window at a UI scale: at 1.75 a window 1097 wide has a buffer 1920 wide, shown 1919.75 wide).
    pub fn one_to_one(&self, buffer: Size<i32, Logical>, size: Size<i32, Logical>) -> bool {
        let near = |b: i32, s: i32, scale: f64| (f64::from(b) - f64::from(s) * scale).abs() < 0.5;
        near(buffer.w, size.w, self.scale.x) && near(buffer.h, size.h, self.scale.y)
    }
}

/// An area of `area` as a window at UI scale `ui` takes it, in its own coordinates: divided by the scale,
/// rounded down, so that the window at the scale fits.
pub(crate) fn logical(area: Size<i32, Logical>, ui: f64) -> Size<i32, Logical> {
    let ui = if ui > 0.0 { ui } else { 1.0 };
    ((f64::from(area.w) / ui).floor() as i32, (f64::from(area.h) / ui).floor() as i32).into()
}

/// How a window is configured: its size (`None`: the client chooses, within its bounds), where it is
/// placed in its area (only X11 has a place: an xdg toplevel is centred as it is drawn, see [`Geometry::new`]),
/// and the state it is told it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Configure {
    pub size: Option<Size<i32, Logical>>,
    pub offset: Point<i32, Logical>,
    pub told: Told,
}

/// The state a window is told it is in. A window that fills the screen is told it is maximized, so that
/// an app keeps its own bars (a browser's tabs), unless it asked to be fullscreen (a game, a video player,
/// a browser's F11); a centred one is told neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Told {
    Centred,
    Maximized,
    Fullscreen,
}

/// The configure of a window of `facts` shown as `shown` says in `area`, whose own size is `own`, the same
/// for X11 and Wayland, in the window's own coordinates (the area divided by its UI scale, see
/// [`logical`]): a fixed size as it is, a filling window the size it fills (the area, or the resolution
/// its game is set to, which [`Geometry`] scales up to the area), and any other its own size within the
/// area. `emulated` is the mode Xwayland emulates for an X11 game that switched to one: a
/// filling window is configured to it, and Xwayland scales it to the screen. `asked` is whether the
/// client asked to be fullscreen: a filling window is told fullscreen if so, else maximized. `None` while
/// the state has no presentation for it.
pub(crate) fn configure(
    facts: &WindowFacts,
    shown: &crate::windows::Shown,
    area: Rectangle<i32, Logical>,
    own: Option<Size<i32, Logical>>,
    emulated: Option<(u32, u32)>,
    asked: bool,
) -> Option<Configure> {
    let policy = shown.presentation?;
    let area = Rectangle::new(area.loc, logical(area.size, shown.ui_scale));
    let fills = policy.layout == WindowLayout::Fullscreen;
    let size = if let Some((w, h)) = facts.limits.fixed_size() {
        Some((i32::try_from(w).unwrap_or(i32::MAX), i32::try_from(h).unwrap_or(i32::MAX)).into())
    } else if fills {
        Some(fill_size(shown.clarity, area.size))
    } else {
        own.filter(|own| own.w > 0 && own.h > 0).map(|own| (own.w.min(area.size.w), own.h.min(area.size.h)).into())
    };
    let size = match emulated {
        Some((w, h)) if fills => Some((i32::try_from(w).unwrap_or(i32::MAX), i32::try_from(h).unwrap_or(i32::MAX)).into()),
        _ => size,
    };
    let offset = if fills {
        (0, 0).into()
    } else {
        let size = size.unwrap_or_default();
        ((area.size.w - size.w).max(0) / 2, (area.size.h - size.h).max(0) / 2).into()
    };
    let told = match (fills, asked) {
        (false, _) => Told::Centred,
        (true, false) => Told::Maximized,
        (true, true) => Told::Fullscreen,
    };
    Some(Configure { size, offset, told })
}

/// What a filling window fills in an area of `area`: the area, or the resolution its game is set to (a
/// fraction of it, `docs/picture.md`), which the window is then scaled up from.
fn fill_size(clarity: clamshell_state::presentation::Clarity, area: Size<i32, Logical>) -> Size<i32, Logical> {
    let (w, h) = clarity.resolution.size_on((area.w.max(0) as u32, area.h.max(0) as u32));
    (w as i32, h as i32).into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::windows::Shown;
    use clamshell_state::{
        presentation::{Clarity, WindowLimits},
        settings::{Resolution, Size},
    };
    #[test]
    fn fitting_preserves_aspect_and_uses_the_same_inverse_for_input() {
        let viewport = Rectangle::from_size((960, 540).into());
        let native = Rectangle::new((10, 20).into(), (640, 480).into());
        let geometry = Geometry::new(viewport, native, WindowFacts::default().presentation(true, &[], Size::Default), Picture::default(), 1.0).unwrap();
        assert_eq!(geometry.scale, Scale::from(1.125));
        let screen = geometry.origin + Point::from((330.0 * geometry.scale.x, 260.0 * geometry.scale.y));
        assert_eq!(geometry.surface_coords(screen), (330.0, 260.0).into());
        assert!(!geometry.native.to_f64().contains(geometry.surface_coords((0.0, 270.0).into())));
    }
    #[test]
    fn native_size_is_sharp_and_oversized_fixed_windows_scale_down() {
        let policy = WindowFacts { parent: Some(1), ..WindowFacts::default() }.presentation(false, &[], Size::Default);
        let geometry =
            Geometry::new(Rectangle::from_size((960, 540).into()), Rectangle::from_size((400, 300).into()), policy, Picture::default(), 1.0).unwrap();
        assert_eq!(geometry.scale, Scale::from(1.0));
        assert_eq!(geometry.origin, (280.0, 120.0).into());
        let small =
            Geometry::new(Rectangle::new((960, 40).into(), (620, 500).into()), Rectangle::from_size((1240, 1000).into()), policy, Picture::default(), 1.0)
                .unwrap();
        assert_eq!(small.scale, Scale::from(0.5));
        assert_eq!(small.surface_coords((1270.0, 290.0).into()), (620.0, 500.0).into());
    }

    /// How the state shows a window of `facts`, at `resolution` if a game.
    fn shown(facts: &WindowFacts, game: bool, resolution: Resolution) -> Shown {
        let clarity = Clarity { resolution, ..Clarity::default() };
        Shown { presentation: Some(facts.presentation(game, &[], Size::Default)), clarity, ..Shown::default() }
    }

    #[test]
    fn a_fixed_window_is_configured_to_its_size_centred_however_large() {
        let fixed = WindowFacts { limits: WindowLimits { min: (1240, 1000), max: (1240, 1000) }, ..WindowFacts::default() };
        let area = Rectangle::from_size((620, 500).into());
        let configured = configure(&fixed, &shown(&fixed, false, Resolution::Native), area, None, None, false).unwrap();
        assert_eq!(configured, Configure { size: Some((1240, 1000).into()), offset: (0, 0).into(), told: Told::Centred });
        let small = WindowFacts { limits: WindowLimits { min: (320, 240), max: (320, 240) }, ..WindowFacts::default() };
        let configured = configure_of(&small, area, Some((100, 100).into()));
        assert_eq!((configured.size, configured.offset), (Some((320, 240).into()), (150, 130).into()), "centred, its own size aside");
    }

    #[test]
    fn a_filling_window_is_told_maximized_unless_it_asked_for_fullscreen() {
        let app = WindowFacts::default();
        let area = Rectangle::from_size((960, 540).into());
        let maximized = configure(&app, &shown(&app, false, Resolution::Native), area, None, None, false).unwrap();
        assert_eq!(maximized, Configure { size: Some((960, 540).into()), offset: (0, 0).into(), told: Told::Maximized });
        let fullscreen = configure(&app, &shown(&app, false, Resolution::Native), area, None, None, true).unwrap();
        assert_eq!(fullscreen, Configure { told: Told::Fullscreen, ..maximized }, "the same size and place");
    }

    /// The configure of a window of `facts` in `area`, of its own size `own`, as a non-game's.
    fn configure_of(facts: &WindowFacts, area: Rectangle<i32, Logical>, own: Option<smithay::utils::Size<i32, Logical>>) -> Configure {
        configure(facts, &shown(facts, false, Resolution::Native), area, own, None, false).unwrap()
    }

    #[test]
    fn a_centred_window_keeps_its_own_size_within_the_area_and_an_unknown_one_is_the_clients() {
        let dialog = WindowFacts { parent: Some(1), ..WindowFacts::default() };
        let area = Rectangle::new((960, 40).into(), (620, 500).into());
        let configured = configure_of(&dialog, area, Some((400, 300).into()));
        assert_eq!(configured, Configure { size: Some((400, 300).into()), offset: (110, 100).into(), told: Told::Centred });
        assert_eq!(configure_of(&dialog, area, Some((1000, 300).into())).size, Some((620, 300).into()), "clamped to the area");
        for unknown in [None, Some((0, 300).into())] {
            let configured = configure_of(&dialog, area, unknown);
            assert_eq!((configured.size, configured.offset), (None, (310, 250).into()), "the client chooses");
        }
        assert_eq!(configure(&dialog, &Shown::default(), area, None, None, false), None, "no presentation yet");
    }

    #[test]
    fn an_emulated_mode_is_configured_only_when_fullscreen() {
        let game = WindowFacts::default();
        let area = Rectangle::from_size((1920, 1080).into());
        let full = configure(&game, &shown(&game, true, Resolution::Native), area, Some((800, 600).into()), Some((640, 480)), true).unwrap();
        assert_eq!(full, Configure { size: Some((640, 480).into()), offset: (0, 0).into(), told: Told::Fullscreen });
        let dialog = WindowFacts { parent: Some(1), ..WindowFacts::default() };
        let centred = configure(&dialog, &shown(&dialog, true, Resolution::Native), area, Some((800, 600).into()), Some((640, 480)), true).unwrap();
        assert_eq!(centred.told, Told::Centred, "a centred window asking for fullscreen isn't told it is");
        assert_eq!(centred.size, Some((800, 600).into()));
    }

    #[test]
    fn a_fullscreen_game_at_a_lower_resolution_is_configured_to_it_and_scaled_up() {
        let game = WindowFacts::default();
        let shown = shown(&game, true, Resolution::TwoThirds);
        let area = Rectangle::from_size((1920, 1080).into());
        let configured = configure(&game, &shown, area, Some((400, 300).into()), None, false).unwrap();
        assert_eq!(configured, Configure { size: Some((1280, 720).into()), offset: (0, 0).into(), told: Told::Maximized });
        let size = configured.size.unwrap();
        let geometry = Geometry::new(area, Rectangle::from_size(size), shown.presentation.unwrap(), Picture::default(), 1.0).unwrap();
        assert_eq!((geometry.scale, geometry.origin), (Scale::from(1.5), (0.0, 0.0).into()), "filling the screen");
    }

    /// How the state shows an app's window at UI scale `ui`.
    fn at_scale(facts: &WindowFacts, ui: f64) -> Shown {
        Shown { presentation: Some(facts.presentation(false, &[], Size::Default)), ui_scale: ui, ..Shown::default() }
    }

    #[test]
    fn a_window_at_a_ui_scale_is_configured_to_its_area_over_the_scale_and_shown_at_it() {
        let app = WindowFacts::default();
        let thor = Rectangle::from_size((1920, 1080).into());
        let shown = at_scale(&app, 1.5);
        let configured = configure(&app, &shown, thor, None, None, false).unwrap();
        assert_eq!(configured, Configure { size: Some((1280, 720).into()), offset: (0, 0).into(), told: Told::Maximized });
        // Drawn for the scale: a 1920x1080 buffer in its 1280x720 surface, shown filling the screen.
        let drawn = Picture { size: Some((1920, 1080).into()), place: Some(Rectangle::from_size((1280, 720).into())) };
        let g = Geometry::new(thor, Rectangle::from_size((1280, 720).into()), shown.presentation.unwrap(), drawn, 1.5).unwrap();
        assert_eq!((g.scale, g.origin), (Scale::from(1.5), (0.0, 0.0).into()));
        assert!(g.one_to_one((1920, 1080).into(), (1280, 720).into()), "its pixels one to one");
        assert_eq!(g.surface_coords((960.0, 540.0).into()), (640.0, 360.0).into(), "input in its own coordinates");
        // Drawn at 1, by a client without fractional scaling: the same place, scaled up.
        let plain = Picture { size: Some((1280, 720).into()), place: Some(Rectangle::from_size((1280, 720).into())) };
        let g = Geometry::new(thor, Rectangle::from_size((1280, 720).into()), shown.presentation.unwrap(), plain, 1.5).unwrap();
        assert_eq!(g.scale, Scale::from(1.5));
        assert!(!g.one_to_one((1280, 720).into(), (1280, 720).into()));
    }

    #[test]
    fn at_a_scale_that_doesnt_divide_the_screen_a_buffer_drawn_for_it_is_shown_one_to_one() {
        // 1920 / 1.75 is 1097.14: the window is 1097x617 and shown 1919.75x1079.75 from the corner; its
        // buffer, rounded to 1920x1080, is drawn to whole pixels, one to one.
        let app = WindowFacts::default();
        let thor = Rectangle::from_size((1920, 1080).into());
        let configured = configure(&app, &at_scale(&app, 1.75), thor, None, None, false).unwrap();
        assert_eq!(configured.size, Some((1097, 617).into()));
        let policy = app.presentation(false, &[], Size::Default);
        let window = Rectangle::from_size((1097, 617).into());
        let g = Geometry::new(thor, window, policy, Picture::default(), 1.75).unwrap();
        assert_eq!((g.scale, g.origin), (Scale::from(1.75), (0.0, 0.0).into()));
        assert!(g.one_to_one((1920, 1080).into(), (1097, 617).into()));
        assert!(!g.one_to_one((1097, 617).into(), (1097, 617).into()), "drawn at 1 and scaled up");
        // The second screen's area, as a window there takes it.
        assert_eq!(logical((1240, 1080).into(), 1.75), (708, 617).into());
        assert_eq!(logical((1240, 1080).into(), 1.0), (1240, 1080).into());
    }

    #[test]
    fn a_dialog_at_a_ui_scale_is_centred_at_it_and_one_too_large_fitted_down() {
        let dialog = WindowFacts { parent: Some(1), ..WindowFacts::default() };
        let thor = Rectangle::from_size((1920, 1080).into());
        let policy = dialog.presentation(false, &[], Size::Default);
        let g = Geometry::new(thor, Rectangle::from_size((400, 300).into()), policy, Picture::default(), 1.5).unwrap();
        assert_eq!((g.scale, g.origin), (Scale::from(1.5), (660.0, 315.0).into()));
        assert_eq!(g.surface_coords((660.0 + 300.0, 315.0 + 225.0).into()), (200.0, 150.0).into());
        // Its own size clamped to the area over the scale, as it is configured.
        let configured = configure(&dialog, &at_scale(&dialog, 1.5), thor, Some((1600, 900).into()), None, false).unwrap();
        assert_eq!(configured.size, Some((1280, 720).into()));
        // A fixed size larger than the screen at the scale: fitted down, as at 1.
        let fixed = Rectangle::from_size((1600, 900).into());
        assert_eq!(Geometry::new(thor, fixed, policy, Picture::default(), 1.5).unwrap().scale, Scale::from(1.2));
    }

    #[test]
    fn a_screen_is_brought_into_a_cell_in_its_own_shape() {
        // A 400x300 dialog centred on a 1920x1080 screen, shown in a 480x480 cell at (100, 50): the screen
        // is scaled by a quarter and centred in the cell, 135 high.
        let screen = Rectangle::from_size((1920, 1080).into());
        let policy = WindowFacts { parent: Some(1), ..WindowFacts::default() }.presentation(true, &[], Size::Default);
        let dialog = Geometry::new(screen, Rectangle::from_size((400, 300).into()), policy, Picture::default(), 1.0).unwrap();
        assert_eq!(dialog.origin, (760.0, 390.0).into());
        let cell = Rectangle::new((100, 50).into(), (480, 480).into());
        let shown = dialog.mapped(screen, cell);
        assert_eq!(shown.scale, Scale::from(0.25));
        assert_eq!(shown.origin, (100.0 + 760.0 / 4.0, 50.0 + (480.0 - 270.0) / 2.0 + 390.0 / 4.0).into());
        assert_eq!(shown.viewport, Rectangle::new((100, 155).into(), (480, 270).into()), "the screen's place in the cell");
    }

    #[test]
    fn a_mode_stretched_over_the_screen_keeps_its_shape() {
        // Xwayland shows a 640x480 mode as a window of the screen's size; it is fitted as 4:3, centred.
        let policy = WindowFacts::default().presentation(true, &[], Size::Default);
        let screen = Rectangle::from_size((960, 540).into());
        let stretched = Picture { size: Some((640, 480).into()), place: None };
        let geometry = Geometry::new(screen, screen, policy, stretched, 1.0).unwrap();
        assert_eq!(geometry.scale, Scale::from((0.75, 1.0)));
        assert_eq!(geometry.origin, (120.0, 0.0).into());
        assert_eq!(geometry.surface_coords((480.0, 270.0).into()), (480.0, 270.0).into(), "the middle is the middle");
        assert_eq!(geometry.surface_coords((120.0, 0.0).into()), (0.0, 0.0).into(), "the picture's corner");
        let dialog = WindowFacts { parent: Some(1), ..WindowFacts::default() }.presentation(true, &[], Size::Default);
        assert_eq!(Geometry::new(screen, screen, dialog, stretched, 1.0).unwrap().scale, Scale::from(1.0), "only fullscreen");
        let app = WindowFacts::default().presentation(false, &[], Size::Default);
        assert_eq!(Geometry::new(screen, screen, app, stretched, 1.0).unwrap().scale, Scale::from(1.0), "only a game's");
    }

    #[test]
    fn integer_scaling_shows_the_largest_whole_multiple_of_the_picture() {
        let game = WindowFacts::default().presentation(true, &[], Size::Integer);
        let thor = Rectangle::from_size((1920, 1080).into());
        let whole = |size: (i32, i32)| Picture { size: Some(size.into()), place: None };
        // A 640x480 mode stretched over the screen: twice, 1280x960, centred.
        let g = Geometry::new(thor, thor, game, whole((640, 480)), 1.0).unwrap();
        assert_eq!((g.scale, g.origin), (Scale::from((1280.0 / 1920.0, 960.0 / 1080.0)), (320.0, 60.0).into()));
        // Wine's: a 600x336 picture in a 1200x675 window, on a 1200x675 screen: twice, 1200x672.
        let nested = Rectangle::from_size((1200, 675).into());
        let g = Geometry::new(nested, nested, game, whole((600, 336)), 1.0).unwrap();
        assert_eq!(g.scale, Scale::from((1.0, 672.0 / 675.0)));
        assert_eq!(g.origin, (0.0, 1.0).into(), "whole pixels: the 3 rows left over, 1 above and 2 below");
        // A third of the Thor's screen: exactly three times.
        let window = Rectangle::from_size((640, 360).into());
        assert_eq!(Geometry::new(thor, window, game, whole((640, 360)), 1.0).unwrap().scale, Scale::from(3.0));
        // Larger than the screen: fitted as usual.
        assert_eq!(Geometry::new(thor, thor, game, whole((2560, 1440)), 1.0).unwrap().scale, Scale::from(1.0));
        assert_eq!(Geometry::new(thor, Rectangle::from_size((2560, 1440).into()), game, whole((2560, 1440)), 1.0).unwrap().scale, Scale::from(0.75));
    }

    #[test]
    fn a_picture_in_part_of_its_window_is_what_is_fitted() {
        // Wine's 640x480 mode: shown at 720x540 between its own bars in a 960x540 window.
        let game = WindowFacts::default().presentation(true, &[], Size::Default);
        let screen = Rectangle::from_size((960, 540).into());
        let wine = Picture { size: Some((640, 480).into()), place: Some(Rectangle::new((120, 0).into(), (720, 540).into())) };
        let g = Geometry::new(screen, screen, game, wine, 1.0).unwrap();
        assert_eq!((g.scale, g.origin), (Scale::from(1.0), (0.0, 0.0).into()), "already fitted: as it is");
        // Integer: once, 640x480, centred; the window around it follows.
        let integer = WindowFacts::default().presentation(true, &[], Size::Integer);
        let g = Geometry::new(screen, screen, integer, wine, 1.0).unwrap();
        assert_eq!(g.scale, Scale::from((640.0 / 720.0, 480.0 / 540.0)));
        let corner = g.origin + Point::from(((120.0 * g.scale.x).round(), 0.0));
        assert_eq!(corner, (160.0, 30.0).into(), "the picture's corner, as drawn");
        // On a larger screen, the picture fills its height.
        let thor = Rectangle::from_size((1920, 1080).into());
        let g = Geometry::new(thor, screen, game, wine, 1.0).unwrap();
        assert_eq!((g.scale, g.surface_coords((240.0, 0.0).into())), (Scale::from(2.0), (120.0, 0.0).into()));
        // Stretch: the picture fills the screen, its shape aside.
        let stretch = WindowFacts::default().presentation(true, &[], Size::Stretch);
        let g = Geometry::new(screen, screen, stretch, wine, 1.0).unwrap();
        assert_eq!(g.scale, Scale::from((960.0 / 720.0, 1.0)));
        assert_eq!(g.origin + Point::from(((120.0 * g.scale.x).round(), 0.0)), (0.0, 0.0).into(), "the picture's corner, as drawn");
    }
}
