//! ClamShell's own screens: the main (top) screen and the second (bottom) screen, both drawn on the CPU
//! into pixmaps, which the compositor shows. After every event each screen is recorded and compared with
//! its last frame; only one that changed is drawn, only where it changed.
//!
//! The crate's layers:
//! - `gfx` draws geometry, the canvas, text, icons and images, and holds no state;
//! - `toolkit` is the immediate-mode kit the screens are drawn with;
//! - `render` draws one frame of the views, which are given to it ([`Views`]; ClamShell's are the
//!   clamshell-views crate);
//! - `input` turns presses and the pad into events (the pure parts);
//! - `core` is all of it, for the compositor to host: the state, the event queue, input by screen, timers
//!   as deadlines, and each screen drawn into a pixmap ([`Core`]).

mod core;
pub mod gfx;
pub mod input;
pub mod render;
pub mod screens;
pub mod toolkit;

pub use crate::core::Core;

/// How much a black layer hides what is under it where ClamShell dims something: the second screen while
/// it is dimmed, and the windows under a dialog (the compositor's). A third is left, as with the screens'
/// brightness when idle dims them.
pub const DIM: f32 = 2.0 / 3.0;
#[cfg(any(test, feature = "dev"))]
use gfx::canvas::DrawCache;
pub use gfx::record::Bounds;
pub use input::{End, Source};
pub use screens::{Layer, Screen};

#[cfg(any(test, feature = "dev"))]
use clamshell_state::{Event, State};

#[cfg(any(test, feature = "dev"))]
use gfx::images::Images;
#[cfg(any(test, feature = "dev"))]
use render::{Placement, Retained};

pub type Error = Box<dyn std::error::Error>;

pub struct Config {
    /// The screens' logical sizes.
    pub top_size: (u32, u32),
    pub bottom_size: (u32, u32),
    /// What is drawn on them.
    pub views: Views,
    /// Reads both clocks now, as a tick gives them (wall, monotonic, in seconds), so that each event is
    /// timed by the second it came in, also between the clock's ticks, which come seldom while the screens
    /// are off (see [`Core::read_clocks`]). None where the clock is the ticks' alone, as in tests.
    pub clock: Option<fn() -> (u64, u64)>,
}

/// The views the framework draws on each layer, given to it rather than known to it: the main screen's,
/// the second screen's and the overlays.
#[derive(Clone, Copy)]
pub struct Views {
    pub top: fn(&mut toolkit::Frame, gfx::Rect),
    pub bottom: fn(&mut toolkit::Frame, gfx::Rect),
    pub overlay: fn(&mut toolkit::Frame, gfx::Rect, Screen),
}

/// Renders one screen without Wayland, at `size` logical pixels and integer `scale`, to a PNG file, with
/// its overlay over it as the compositor shows it. For checking layouts and for automated tests. Returns
/// the events a live frame would send the state, such as the Library's rows and the lists' rows.
#[cfg(any(test, feature = "dev"))]
pub fn snapshot(views: &Views, state: &State, screen: Screen, size: (u32, u32), scale: u32, path: &std::path::Path) -> Result<Vec<Event>, Error> {
    let at = Placement { size_px: (size.0 * scale, size.1 * scale), scale, drift: (0, 0) };
    let (mut fonts, mut images) = (DrawCache::load(), Images::synchronous());
    let mut pixmap = tiny_skia::Pixmap::new(at.size_px.0, at.size_px.1).ok_or("no pixmap")?;
    let rendered = render::render(&mut pixmap, &mut Retained::default(), at, screen.into(), state, &mut fonts, &mut images, views)?;
    let mut overlay = tiny_skia::Pixmap::new(at.size_px.0, at.size_px.1).ok_or("no pixmap")?;
    render::render(&mut overlay, &mut Retained::default(), at, Layer::Overlay(screen), state, &mut fonts, &mut images, views)?;
    pixmap.draw_pixmap(0, 0, overlay.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    pixmap.save_png(path)?;
    Ok(render::frame_events(state, &rendered))
}

/// Draws one screen frame after frame without Wayland, as a live view does: each frame is recorded and
/// compared with the last, and only what changed is played, into two buffers used in turn. Each buffer
/// is brought up to date with what changed since it was last drawn into. Tests use it to check that
/// this gives the pixels a whole frame does.
#[cfg(any(test, feature = "dev"))]
pub struct Frames {
    screen: Screen,
    at: Placement,
    frames: render::ScreenFrames,
    /// The buffers, each with the frame it holds (0 for none).
    buffers: [(tiny_skia::Pixmap, u64); 2],
    /// The buffer that holds the latest frame.
    latest: usize,
    fonts: DrawCache,
    images: Images,
    views: Views,
}

#[cfg(any(test, feature = "dev"))]
impl Frames {
    /// For `screen` at `size` pixels, drawn by `views`.
    pub fn new(views: Views, screen: Screen, size: (u32, u32)) -> Result<Frames, Error> {
        let buffer = || tiny_skia::Pixmap::new(size.0, size.1).map(|p| (p, 0)).ok_or("no pixmap");
        Ok(Frames {
            screen,
            at: Placement { size_px: size, scale: 1, drift: (0, 0) },
            frames: render::ScreenFrames::default(),
            buffers: [buffer()?, buffer()?],
            latest: 1,
            fonts: DrawCache::load(),
            images: Images::synchronous(),
            views,
        })
    }

    /// Draws `state` as the next frame. Returns the pixels shown, premultiplied RGBA, and the events a
    /// live frame would send the state.
    pub fn draw(&mut self, state: &State) -> (&[u8], Vec<Event>) {
        let out = self.frames.record(self.at, self.screen.into(), state, &mut self.fonts, &mut self.images, &self.views);
        if self.frames.damage().is_some() {
            let next = (self.latest + 1) % self.buffers.len();
            if let Some((pixmap, held)) = self.buffers.get_mut(next) {
                *held = self.frames.draw(pixmap, *held, &mut self.fonts, &self.images).0;
                self.latest = next;
            }
        }
        (self.buffers.get(self.latest).map_or(&[], |(p, _)| p.data()), render::frame_events(state, &out))
    }

    /// Draws `state` whole, each command cut only by the clip it was recorded in, not by its bounds, to
    /// check frames against: they match only if every command's bounds hold all it draws. Returns its
    /// pixels.
    pub fn whole(&mut self, state: &State) -> Result<&[u8], Error> {
        let (pixmap, _) = self.buffers.first_mut().ok_or("no buffer")?;
        let mut retained = Retained::default();
        render::record(&mut retained, self.at, self.screen.into(), state, &mut self.fonts, &mut self.images, &self.views);
        gfx::paint::play_unbounded(&mut *pixmap, &retained.next, &mut self.fonts, &self.images);
        Ok(pixmap.data())
    }
}

/// Records both screens without Wayland and answers what the pad does on them, by the same functions a
/// live view uses (`input::focus`). The snapshot test maps the pad's moves with it.
#[cfg(any(test, feature = "dev"))]
pub struct PadFrames {
    at: screens::Screens<Placement>,
    retained: screens::Screens<Retained>,
    fonts: DrawCache,
    images: Images,
    views: Views,
}

/// Both screens' targets as one frame of each placed them.
#[cfg(any(test, feature = "dev"))]
pub struct PadView {
    targets: screens::Screens<Vec<toolkit::Target>>,
    sizes: screens::Screens<(f32, f32)>,
    pads: screens::Screens<toolkit::PadOut>,
}

/// A direction the pad moves the focus in.
#[cfg(any(test, feature = "dev"))]
pub use input::nav::Dir;

/// A target drawn on a screen: its id and its rect (x, y, width, height) in the screen's pixels.
#[cfg(any(test, feature = "dev"))]
#[derive(Debug, Clone, PartialEq)]
pub struct PadTarget {
    pub screen: Screen,
    pub id: clamshell_state::Id,
    pub rect: [f32; 4],
}

#[cfg(any(test, feature = "dev"))]
impl PadTarget {
    fn of(screen: Screen, t: &toolkit::Target) -> PadTarget {
        PadTarget { screen, id: t.id.clone(), rect: [t.rect.x, t.rect.y, t.rect.w, t.rect.h] }
    }
}

#[cfg(any(test, feature = "dev"))]
impl PadFrames {
    /// For screens of `top` and `bottom` pixels, drawn by `views`.
    pub fn new(views: Views, top: (u32, u32), bottom: (u32, u32)) -> PadFrames {
        let at = |size_px| Placement { size_px, scale: 1, drift: (0, 0) };
        PadFrames {
            at: screens::Screens { top: at(top), bottom: at(bottom) },
            retained: screens::Screens::default(),
            fonts: DrawCache::load(),
            images: Images::synchronous(),
            views,
        }
    }

    /// Records both screens for `state`.
    pub fn record(&mut self, state: &State) -> PadView {
        let mut view = PadView { targets: screens::Screens::default(), sizes: screens::Screens::default(), pads: screens::Screens::default() };
        for screen in Screen::BOTH {
            let at = self.at[screen];
            view.pads[screen] = render::record(&mut self.retained[screen], at, screen.into(), state, &mut self.fonts, &mut self.images, &self.views).pad;
            view.targets[screen] = self.retained[screen].targets.clone();
            view.sizes[screen] = (at.size_px.0 as f32, at.size_px.1 as f32);
        }
        view
    }
}

#[cfg(any(test, feature = "dev"))]
impl input::focus::Drawn for PadView {
    fn targets(&self, screen: Screen) -> &[toolkit::Target] {
        &self.targets[screen]
    }

    fn size(&self, screen: Screen) -> (f32, f32) {
        self.sizes[screen]
    }

    fn pad(&self, screen: Screen) -> &toolkit::PadOut {
        &self.pads[screen]
    }
}

#[cfg(any(test, feature = "dev"))]
impl PadView {
    /// Every target drawn on `screen`, in the order drawn.
    pub fn drawn(&self, screen: Screen) -> Vec<PadTarget> {
        self.targets[screen].iter().map(|t| PadTarget::of(screen, t)).collect()
    }

    /// The targets the pad may move between in `state`.
    pub fn focusable(&self, state: &State) -> Vec<PadTarget> {
        input::focus::candidates(state, self).map(|(screen, t)| PadTarget::of(screen, t)).collect()
    }

    /// What moving the pad in `dir` does, with nothing remembered of where the focus was on each screen.
    pub fn navigate(&self, state: &State, dir: Dir) -> Vec<Event> {
        input::focus::navigate(state, self, &screens::Screens::default(), dir).collect()
    }

    /// Where the pad's focus is when it is next used: the focus if it is drawn where the pad may go,
    /// else where A brings it.
    pub fn start(&self, state: &State) -> Option<clamshell_state::Id> {
        match input::focus::press(state, self, &screens::Screens::default())? {
            input::focus::PadPress::Press(id, _) | input::focus::PadPress::Act(id) => Some(id),
            input::focus::PadPress::Focus(Event::Pointer(clamshell_state::PointerEvent::Focus(id))) => Some(id),
            input::focus::PadPress::Focus(_) => None,
        }
    }

    /// Whether the pad may go to both screens in `state`, rather than to the second screen alone.
    pub fn both_screens(state: &State) -> bool {
        state.pad().on_top()
    }

    /// What the pad's B does in `state`.
    pub fn back(&self, state: &State) -> Option<Event> {
        input::focus::back(state, self)
    }
}
