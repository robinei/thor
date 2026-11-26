//! What is shown where, front first: the cursor, the software surfaces (the UI's overlays and screens,
//! see `software`), each at its place with the part of it shown, then the windows, each with its
//! geometry. A screen shows a window and its dialogs (`Session::stack`): the topmost takes the input, with
//! a black layer behind it darkening the rest. The overview shows each of its windows' stacks in a cell,
//! placed as on the screen and brought into the cell. A window's popups and subsurfaces are its own,
//! placed and scaled with it. One
//! function places everything ([`Server::place`]); drawing makes its elements from the list, and input,
//! frame pacing and popups read the windows' places from it, so that a window is touched where it is
//! drawn. The list is kept and refilled: placing allocates nothing once it has held the most there have
//! been.
//!
//! It is placed on demand: each reader asks for it ([`Server::place`]), and it is placed again only if
//! what it is placed from changed since (the state, a window's commit or one added or gone, the screens'
//! areas, the overlays'); otherwise asking costs a comparison and the cursor's place. In debug builds each
//! read of a window's place through [`Server::shown`] is checked against a fresh placement, so that a
//! missed one fails the tests rather than leaving a window drawn where it isn't touched.

use clamshell_ui::{Bounds, Layer, Screen};
use smithay::input::pointer::CursorImageStatus;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle};

use crate::geometry::Geometry;
use crate::server::Server;
use crate::windows::ClientWindow;

/// What surfaces committed since the hosts last looked (see `drawing_demand`): the parts of the scene they
/// are drawn on (the top screen's, the second's), and whether the cursor's did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Committed {
    pub parts: [bool; 2],
    pub cursor: bool,
}

/// Where a surface is drawn (see [`Server::surface_committed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrawnOn {
    /// On a part of the scene: the top screen's (0), the second's (1).
    Part(usize),
    /// Nowhere: its window isn't shown.
    Nowhere,
    Cursor,
}

/// The surface at the root of `surface`'s tree of subsurfaces.
fn root_of(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = smithay::wayland::compositor::get_parent(&root) {
        root = parent;
    }
    root
}

/// One thing shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Shown {
    /// The cursor, its hotspot `at` the pointer (see `cursor`).
    Cursor {
        at: Point<f64, Logical>,
    },
    /// The software surface of the UI's `layer`, at `x` in the scene: the whole of it, or only `part`.
    Software {
        layer: Layer,
        x: i32,
        part: Option<Bounds>,
    },
    /// A black layer over `area`, darkening what is under it: the windows under their topmost dialog.
    Dim {
        area: Rectangle<i32, Logical>,
    },
    Window(Placed),
}

impl Shown {
    /// The part of the scene it is on (the top screen's, 0, or the second's, 1), with the second screen's
    /// left edge at `split`; None for the cursor, which is told apart (see `drawing_demand`).
    pub fn part(&self, split: i32) -> Option<usize> {
        match self {
            Shown::Cursor { .. } => None,
            Shown::Software { layer, .. } => Some(crate::render::part(*layer)),
            Shown::Dim { area } => Some(usize::from(area.loc.x >= split)),
            Shown::Window(placed) => Some(usize::from(placed.below)),
        }
    }
}

/// A window shown: on the second screen or the top one, where and how it is drawn, and whether input
/// reaches it (not the overview's windows on the top screen, which are shown to be chosen).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placed {
    pub id: i64,
    pub below: bool,
    pub geometry: Geometry,
    pub input: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Scene {
    shown: Vec<Shown>,
    /// The element ids of the dim layers, the `n`th for the `n`th in the list, kept so that each keeps
    /// its damage from frame to frame.
    dims: Vec<smithay::backend::renderer::element::Id>,
    /// What it was last placed from (see [`Server::place`]).
    placed_from: Option<PlacedFrom>,
    /// How many times it was placed, for the tests to count.
    #[cfg(test)]
    pub placements: usize,
}

/// What the scene is placed from, apart from the cursor: the state, the windows as their clients left
/// them, the screens' areas for windows and the overlays' areas. While these are the same, so is the
/// scene.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PlacedFrom {
    revision: u64,
    windows: u64,
    areas: [Rectangle<i32, Logical>; 2],
    overlays: [Option<Bounds>; 2],
}

impl Scene {
    /// What is shown, front first.
    pub fn shown(&self) -> &[Shown] {
        &self.shown
    }

    /// The windows shown, front first.
    pub fn windows(&self) -> impl Iterator<Item = &Placed> {
        self.shown.iter().filter_map(|shown| match shown {
            Shown::Window(placed) => Some(placed),
            Shown::Software { .. } | Shown::Cursor { .. } | Shown::Dim { .. } => None,
        })
    }

    pub fn window(&self, id: i64) -> Option<&Placed> {
        self.windows().find(|placed| placed.id == id)
    }

    /// The element id of the `n`th dim layer (see [`Scene::dims`]), asked for in order from the first.
    pub fn dim_id(&mut self, n: usize) -> smithay::backend::renderer::element::Id {
        if let Some(id) = self.dims.get(n) {
            return id.clone();
        }
        let id = smithay::backend::renderer::element::Id::new();
        self.dims.push(id.clone());
        id
    }

    /// Whether a window covers the top screen, whose view is then neither shown nor drawn.
    pub fn covers_top(&self) -> bool {
        self.windows().any(|placed| !placed.below)
    }
}

impl Server {
    /// Places what is shown (see the module's doc): the windows, each screen's stack as the session says
    /// (`Session::stack`, or the overview's cells), then in front of them the UI: the second screen's view (only above its windows' area
    /// while it shows them), the top screen's while no window covers it, and the overlays where they draw;
    /// and in front of all the cursor, while it shows.
    pub(crate) fn place(&mut self) {
        // Order: the windows are placed by their presentations, which must be the state's as it is now.
        self.refresh_shown();
        let from = PlacedFrom {
            revision: self.core.state_revision(),
            windows: self.windows_epoch,
            areas: [self.area(false), self.area(true)],
            overlays: [self.core.overlay_area(Screen::Top), self.core.overlay_area(Screen::Bottom)],
        };
        if self.scene.placed_from != Some(from) {
            self.place_all();
            self.scene.placed_from = Some(from);
        }
        self.place_cursor();
    }

    /// Places all but the cursor (see [`Server::place`]).
    fn place_all(&mut self) {
        #[cfg(test)]
        {
            self.scene.placements += 1;
        }
        let mut shown = std::mem::take(&mut self.scene.shown);
        shown.clear();
        self.place_windows(&mut shown);
        let covered = shown.iter().any(|s| matches!(s, Shown::Window(placed) if !placed.below));
        if !covered {
            shown.insert(0, Shown::Software { layer: Layer::Screen(Screen::Top), x: 0, part: None });
        }
        let state = self.core.state();
        let above_windows = state.bottom().shows_windows(state.session()).then(|| Bounds::new(0, 0, i32::MAX, self.area(true).loc.y.max(1)));
        shown.insert(0, Shown::Software { layer: Layer::Screen(Screen::Bottom), x: self.screens.top_width, part: above_windows });
        for (screen, x) in [(Screen::Top, 0), (Screen::Bottom, self.screens.top_width)] {
            if let Some(area) = self.core.overlay_area(screen) {
                shown.insert(0, Shown::Software { layer: Layer::Overlay(screen), x, part: Some(area) });
            }
        }
        self.scene.shown = shown;
    }

    /// The cursor in front of all, while it shows: placed on every call, since its showing goes by time and
    /// what it shows is the client's under it, once the windows are placed.
    fn place_cursor(&mut self) {
        let cursor = (self.cursor_shown(std::time::Instant::now()) && self.effective_cursor() != CursorImageStatus::Hidden)
            .then_some(Shown::Cursor { at: self.pointer.location });
        let shown = &mut self.scene.shown;
        match (shown.first_mut(), cursor) {
            (Some(first @ Shown::Cursor { .. }), Some(cursor)) => *first = cursor,
            (Some(Shown::Cursor { .. }), None) => {
                shown.remove(0);
            }
            (_, Some(cursor)) => shown.insert(0, cursor),
            (_, None) => {}
        }
    }

    /// The windows changed as their clients or the window manager left them (one added or gone, a surface
    /// gone): the scene is placed again when next asked for, and both its parts are drawn again.
    pub(crate) fn windows_changed(&mut self) {
        self.windows_epoch = self.windows_epoch.wrapping_add(1);
        self.committed.parts = [true; 2];
    }

    /// `surface` committed: the scene is placed again when next asked for, as the commit may change a
    /// window's size, picture or mapping; and the part of it the surface is drawn on is drawn again: its
    /// window's, none for a window not placed (which a change of placement would show), the cursor's; both
    /// for a surface of none of these (a drag's icon).
    pub(crate) fn surface_committed(&mut self, surface: &WlSurface) {
        self.windows_epoch = self.windows_epoch.wrapping_add(1);
        match self.drawn_on(surface) {
            Some(DrawnOn::Part(part)) => {
                if let Some(part) = self.committed.parts.get_mut(part) {
                    *part = true;
                }
            }
            Some(DrawnOn::Nowhere) => {}
            Some(DrawnOn::Cursor) => self.committed.cursor = true,
            None => self.committed.parts = [true; 2],
        }
    }

    /// Where `surface` is drawn (see [`Server::surface_committed`]): as part of a window (its own surfaces and
    /// subsurfaces, its popups, an X11 window's popups) on that window's part of the scene, or nowhere; or as
    /// the cursor. None for any other surface. By the scene as last placed: a commit that moves its window
    /// changes the scene, which is compared too (see `drawing_demand`).
    fn drawn_on(&self, surface: &WlSurface) -> Option<DrawnOn> {
        let root = root_of(surface);
        if let CursorImageStatus::Surface(cursor) = &self.pointer.cursor
            && root_of(cursor) == root
        {
            return Some(DrawnOn::Cursor);
        }
        let window = self.window_of(surface)?;
        Some(self.scene.window(window.id).map_or(DrawnOn::Nowhere, |placed| DrawnOn::Part(usize::from(placed.below))))
    }

    /// The window `surface` is part of: its own surface or a subsurface, one of its xdg popups or their
    /// subsurfaces, or one of an X11 window's popups.
    pub(crate) fn window_of(&self, surface: &WlSurface) -> Option<&ClientWindow> {
        let root = root_of(surface);
        let root = match self.popups.find_popup(&root) {
            Some(popup) => root_of(&smithay::desktop::find_popup_root_surface(&popup).ok()?),
            None => root,
        };
        self.windows.iter().find(|w| w.window.root().as_ref() == Some(&root) || w.window.x11_popups().iter().any(|p| p.surface == root))
    }

    /// Places the windows shown, front first, into `shown`: the top screen's stack, or while the overview
    /// is open its windows' stacks in their cells (shown to be chosen, so input doesn't reach them), and the
    /// bottom screen's stack while it shows the windows.
    fn place_windows(&self, shown: &mut Vec<Shown>) {
        let state = self.core.state();
        let session = state.session();
        if session.overview().is_some() {
            for w in session.overview_windows() {
                self.place_stack(shown, w.id, false, self.overview_cell(w.id));
            }
        } else if let Some(top) = session.top_window() {
            self.place_stack(shown, top.id, false, None);
        }
        if state.bottom().shows_windows(session)
            && let Some(bottom) = session.bottom_window()
        {
            self.place_stack(shown, bottom.id, true, None);
        }
    }

    /// Places window `id`'s stack (see `Session::stack`) on the bottom screen if `below`, else the top,
    /// front first, at the end of `shown`: each window as on its screen, brought into `cell` if given; the
    /// topmost takes the input unless in a cell, with a black layer behind it if there are others.
    fn place_stack(&self, shown: &mut Vec<Shown>, id: i64, below: bool, cell: Option<Rectangle<i32, Logical>>) {
        let session = self.core.state().session();
        let area = self.area(below);
        let start = shown.len();
        for w in session.stack_of(id) {
            let Some(client) = self.windows.iter().find(|client| client.id == w.id) else { continue };
            let Some(geometry) = Self::geometry_in(client, area) else { continue };
            let geometry = cell.map_or(geometry, |cell| geometry.mapped(area, cell));
            shown.insert(start, Shown::Window(Placed { id: w.id, below, geometry, input: false }));
        }
        if let Some(Shown::Window(topmost)) = shown.get_mut(start) {
            topmost.input = cell.is_none();
        }
        if shown.len() > start + 1 {
            let full = Geometry { viewport: area, native: area, origin: area.loc.to_f64(), scale: (1.0, 1.0).into() };
            let area = cell.map_or(area, |cell| full.mapped(area, cell).viewport);
            shown.insert(start + 1, Shown::Dim { area });
        }
    }

    /// Where `client`'s window is shown in `area` by its presentation, once it has a buffer and a size. A
    /// window keeps the size it was configured to. One whose surface is gone (its client ended before the
    /// window was closed) isn't shown: what the surface held may outlast it for the rest of the turn.
    fn geometry_in(client: &ClientWindow, area: Rectangle<i32, Logical>) -> Option<Geometry> {
        if !client.mapped || client.window.root().is_some_and(|root| !root.is_alive()) {
            return None;
        }
        let (size, place) = client.window.picture().unzip();
        let picture = crate::geometry::Picture { size, place };
        Geometry::new(area, client.window.geometry(), client.shown.presentation?, picture, client.shown.ui_scale)
    }

    /// Where window `id` is shown, if it is (see [`Server::place_windows`]).
    pub(crate) fn shown(&self, id: i64) -> Option<&Placed> {
        let placed = self.scene.window(id);
        #[cfg(debug_assertions)]
        {
            let mut fresh = Vec::new();
            self.place_windows(&mut fresh);
            let fresh = fresh.iter().find_map(|shown| match shown {
                Shown::Window(placed) if placed.id == id => Some(*placed),
                _ => None,
            });
            debug_assert_eq!(placed.copied(), fresh, "the scene wasn't placed again after window {id} moved");
        }
        placed
    }

    /// Whether window `id` is shown.
    pub fn visible(&self, id: i64) -> bool {
        self.shown(id).is_some()
    }

    /// Where and how window `id` is drawn, if it is shown.
    pub fn geometry(&self, id: i64) -> Option<Geometry> {
        self.shown(id).map(|placed| placed.geometry)
    }

    /// Window `id`'s cell in the overview on the top screen, if it is one of the overview's.
    pub(crate) fn overview_cell(&self, id: i64) -> Option<Rectangle<i32, Logical>> {
        let session = self.core.state().session();
        let i = session.overview_windows().position(|w| w.id == id)?;
        let area = self.area(false);
        let (x, y, w, h) = clamshell_state::session::overview::cell(i, session.overview_windows().count(), (area.size.w as f32, area.size.h as f32));
        Some(Rectangle::new(
            (area.loc.x + x.round() as i32, area.loc.y + y.round() as i32).into(),
            ((w.round() as i32).max(1), (h.round() as i32).max(1)).into(),
        ))
    }
}
