//! Clients' windows: their facts told to the state, and how the state places them told back to them.

use clamshell_state::{State, WindowEvent, session::windows::WindowFacts};
use smithay::{
    desktop::Window as SurfaceWindow,
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::SERIAL_COUNTER,
    wayland::{
        compositor::with_states,
        shell::xdg::{SurfaceCachedState, ToplevelSurface, XdgToplevelSurfaceData},
    },
};

use crate::server::Server;

pub(crate) struct ClientWindow {
    pub id: i64,
    pub window: crate::surface::Surface,
    pub opened: bool,
    pub mapped: bool,
    /// Whether its facts may have changed since the last frame (see [`Server::flush_facts`]).
    pub facts_dirty: bool,
    /// What the state says of how it is shown, read once per state revision (see [`Shown`]).
    pub shown: Shown,
    pub frames: crate::frames::Frames,
    /// Whether its client asked for it to be fullscreen (`set_fullscreen`; an X11 window's wish is the
    /// window manager's, see `x11::wm`).
    pub fullscreen: bool,
}

/// How the state says a window is shown: its presentation and its entry's settings for the picture.
/// Each is a search of the library for the window's entry, so they are read once per state revision
/// ([`Server::refresh_shown`], as the scene is placed), not on every frame and commit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shown {
    pub presentation: Option<clamshell_state::presentation::WindowPresentation>,
    pub clarity: clamshell_state::presentation::Clarity,
    pub curve: Option<clamshell_state::curve::Curve>,
    pub hdr_peak: u16,
    pub fps_cap: Option<u16>,
    /// The scale its surfaces are told and its size is configured by (`State::window_ui_scale`).
    pub ui_scale: f64,
}

impl Default for Shown {
    fn default() -> Shown {
        Shown { presentation: None, clarity: Default::default(), curve: None, hdr_peak: 0, fps_cap: None, ui_scale: 1.0 }
    }
}

impl Shown {
    pub fn of(state: &State, id: i64) -> Shown {
        Shown {
            presentation: state.window_presentation(id),
            clarity: state.window_clarity(id),
            curve: state.window_curve(id),
            hdr_peak: state.window_hdr_peak(id),
            fps_cap: state.window_fps_cap(id),
            ui_scale: state.window_ui_scale(id),
        }
    }
}

/// What the windows were configured from (see `Server::configure_windows`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ConfiguredFrom {
    revision: u64,
    windows: u64,
    areas: [smithay::utils::Rectangle<i32, smithay::utils::Logical>; 2],
}

impl Server {
    pub fn surface_id(&self, surface: &WlSurface) -> Option<i64> {
        self.windows.iter().find(|w| w.window.root().as_ref() == Some(surface)).map(|w| w.id)
    }

    pub fn add_toplevel(&mut self, surface: ToplevelSurface) {
        if self.surface_id(surface.wl_surface()).is_some() {
            self.reject_client(surface.wl_surface(), "wl_surface already has a toplevel");
            return;
        }
        let Some(next) = self.next_id.checked_add(1) else {
            log::error!("compositor: window ids exhausted");
            surface.send_close();
            return;
        };
        self.windows.push(ClientWindow {
            id: self.next_id,
            window: crate::surface::Surface::Wayland(SurfaceWindow::new_wayland_window(surface)),
            opened: false,
            mapped: false,
            facts_dirty: false,
            shown: Shown::of(self.core.state(), self.next_id),
            frames: Default::default(),
            fullscreen: false,
        });
        self.next_id = next;
        self.windows_changed();
    }

    pub fn facts(&self, surface: &ToplevelSurface, id: i64) -> WindowFacts {
        let (app_id, title, parent, dialog) = with_states(surface.wl_surface(), |states| {
            states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .and_then(|data| data.lock().ok())
                .map(|data| {
                    let dialog = data.dialog_hint != smithay::wayland::shell::xdg::dialog::ToplevelDialogHint::Unknown;
                    (data.app_id.clone().unwrap_or_default(), data.title.clone().unwrap_or_default(), data.parent.clone(), dialog)
                })
                .unwrap_or_default()
        });
        // Its client's, identified before it was admitted; the state keeps what it opened with.
        let process = surface.wl_surface().client().and_then(|c| c.get_data::<crate::clients::ClientState>()?.process.clone()).unwrap_or_default();
        let limits = Self::size_limits(surface);
        WindowFacts {
            id,
            app_id,
            title,
            colour: self.windows.iter().find(|w| w.id == id).and_then(|client| self.window_colour(&client.window)),
            parent: parent.and_then(|p| self.surface_id(&p)),
            unit: process.unit,
            pids: process.pids,
            game: process.game,
            limits,
            role: if dialog { clamshell_state::presentation::WindowRole::Dialog } else { clamshell_state::presentation::WindowRole::Normal },
            ..WindowFacts::default()
        }
    }

    fn size_limits(surface: &ToplevelSurface) -> clamshell_state::presentation::WindowLimits {
        with_states(surface.wl_surface(), |states| {
            let mut cached = states.cached_state.get::<SurfaceCachedState>();
            let current = cached.current();
            clamshell_state::presentation::WindowLimits {
                min: (current.min_size.w.max(0) as u32, current.min_size.h.max(0) as u32),
                max: (current.max_size.w.max(0) as u32, current.max_size.h.max(0) as u32),
            }
        })
    }

    /// A window's colour, as the state has it: the description of the surface holding its picture (see
    /// `Surface::picture`: Wine declares a game's on the subsurface it draws in), else its toplevel's.
    pub(crate) fn window_colour(&self, window: &crate::surface::Surface) -> Option<std::sync::Arc<clamshell_state::colour::ColourDescription>> {
        use smithay::backend::renderer::element::Id;
        let picture = window.picture_surface().map(|surface| Id::from_wayland_resource(&surface));
        let root = window.root().map(|surface| Id::from_wayland_resource(&surface));
        picture.and_then(|id| self.colour.surfaces.get(&id)).or_else(|| root.and_then(|id| self.colour.surfaces.get(&id))).cloned()
    }

    pub fn open_on_commit(&mut self, surface: &WlSurface) {
        let Some(index) = self.windows.iter().position(|w| w.window.root().as_ref() == Some(surface)) else { return };
        let Some(client) = self.windows.get(index) else { return };
        let Some(toplevel) = client.window.toplevel().cloned() else { return };
        let id = client.id;
        if !client.opened {
            let facts = self.facts(&toplevel, id);
            let colour = facts.colour.as_ref().map_or("unspecified".to_string(), |c| format!("{:?} {:?}", c.primaries, c.transfer));
            let (app_id, title) = (facts.app_id.clone(), facts.title.clone());
            self.core.handle(WindowEvent::Opened(facts).into());
            let focused = self.core.state().session().top_window().is_some_and(|w| w.id == id);
            log::info!("compositor: window {id} opens: {app_id:?} {title:?}, focused {focused}, colour {colour}");
            if let Some(client) = self.windows.get_mut(index) {
                client.opened = true;
            }
        } else {
            // What a commit may change, compared without building the facts.
            let limits = Self::size_limits(&toplevel);
            let colour = self.windows.get(index).and_then(|client| self.window_colour(&client.window));
            let changed = self.core.state().session().window(id).is_some_and(|old| old.limits != limits || old.colour != colour);
            if changed && let Some(client) = self.windows.get_mut(index) {
                client.facts_dirty = true;
            }
        }
    }

    /// Sends each window that opened its first configure, as the state placed it (see [`Server::frame`]).
    pub(crate) fn configure_opened(&mut self) {
        for client in self.windows.iter().filter(|client| client.opened) {
            if let Some(toplevel) = client.window.toplevel()
                && !toplevel.is_initial_configure_sent()
            {
                toplevel.send_configure();
            }
        }
    }

    /// Reads again what the state says of how each window is shown, if the state changed since.
    pub(crate) fn refresh_shown(&mut self) {
        let revision = self.core.state_revision();
        if self.presentation_revision != Some(revision) {
            for client in &mut self.windows {
                client.shown = Shown::of(self.core.state(), client.id);
            }
            self.presentation_revision = Some(revision);
        }
    }

    pub fn sync_windows(&mut self) {
        self.place();
        self.sync_x11_popups();
        self.validate_capture();
        self.cancel_hidden_touches();
        self.configure_windows();
        let focus = self.core.state().session().keyboard_focus();
        let surface = focus.and_then(|id| self.windows.iter().find(|w| w.id == id && w.mapped)).and_then(|w| w.window.root());
        let surface = self.menu_focus(surface);
        if let Some(keyboard) = self.seat.get_keyboard()
            && keyboard.current_focus() != surface
        {
            self.core.handle(clamshell_state::Event::TextInput(false));
            if surface.is_none() {
                self.protocols.activation.retain_tokens(|_, _| false);
                smithay::wayland::selection::data_device::set_data_device_focus(&self.dh, &self.seat, None);
                smithay::wayland::selection::primary_selection::set_primary_focus(&self.dh, &self.seat, None);
            }
            keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
        }
    }

    /// Tells each window its configure (its size, bounds, maximized or fullscreen and activated states;
    /// Smithay sends nothing when they are unchanged) and the output it is on, when the state, the windows
    /// or the areas changed since it last did. A window enters its output once it is mapped, and leaves it
    /// when unmapped: mpv ignores an enter that comes before it chose an output of its own, which it does
    /// only before its first buffer, and then takes the refresh rate of the output it chose.
    fn configure_windows(&mut self) {
        let from = ConfiguredFrom { revision: self.core.state_revision(), windows: self.windows_epoch, areas: [self.area(false), self.area(true)] };
        if self.configured_from == Some(from) {
            return;
        }
        self.configured_from = Some(from);
        // Before the configures: a window is told its scale before the size that goes with it.
        self.prefer_scales();
        #[cfg(test)]
        {
            self.configures += 1;
        }
        let focus = self.core.state().session().keyboard_focus();
        for client in &self.windows {
            if let Some(root) = client.window.root() {
                let output = if self.core.state().session().below(client.id) { &self.screens.outputs[1] } else { &self.screens.outputs[0] };
                for candidate in &self.screens.outputs {
                    if client.mapped && candidate == output {
                        candidate.enter(&root);
                    } else {
                        candidate.leave(&root);
                    }
                }
            }
            let Some(window) = self.core.state().session().window(client.id) else { continue };
            if let Some(surface) = client.window.toplevel() {
                let area = self.area(self.core.state().session().below(client.id));
                // An xdg toplevel has no size of its own apart from what it was configured to, so a centred one
                // of no fixed size chooses its size within the bounds (one larger is scaled down). Its place
                // is the X11 side's alone: it is centred as it is drawn.
                let Some(configure) = crate::geometry::configure(window, &client.shown, area, None, None, client.fullscreen) else { continue };
                surface.with_pending_state(|pending| {
                    pending.size = configure.size;
                    pending.bounds = Some(crate::geometry::logical(area.size, client.shown.ui_scale));
                    use crate::geometry::Told;
                    use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State;
                    for (state, on) in [(State::Maximized, configure.told == Told::Maximized), (State::Fullscreen, configure.told == Told::Fullscreen)] {
                        if on {
                            pending.states.set(state);
                        } else {
                            pending.states.unset(state);
                        }
                    }
                    if focus == Some(client.id) {
                        pending.states.set(State::Activated);
                    } else {
                        pending.states.unset(State::Activated);
                    }
                });
                if surface.is_initial_configure_sent() {
                    surface.send_pending_configure();
                }
            }
        }
    }

    /// Queues a window's facts as they are now for the frame, replacing any queued for it.
    pub(crate) fn queue_facts(&mut self, facts: WindowFacts) {
        if let Some(queued) = self.changed_facts.iter_mut().find(|queued| queued.id == facts.id) {
            *queued = facts;
        } else {
            self.changed_facts.push(facts);
        }
    }

    /// Tells the state the windows' facts changed since the last frame: the Wayland windows' whose
    /// requests or commits may have changed them, built once here however many came, and the X11 windows'
    /// queued. Each is compared with the state's (see [`differ`]), with the colour of its surface, and sent
    /// as `Changed`, `Title`, or both in one batch, so that the UI never records half of the change.
    pub(crate) fn flush_facts(&mut self) {
        for index in 0..self.windows.len() {
            let Some(client) = self.windows.get_mut(index) else { continue };
            if !std::mem::take(&mut client.facts_dirty) {
                continue;
            }
            let id = client.id;
            if let Some(toplevel) = client.window.toplevel().cloned() {
                let facts = self.facts(&toplevel, id);
                self.queue_facts(facts);
            }
        }
        let mut queued = std::mem::take(&mut self.changed_facts);
        for mut facts in queued.drain(..) {
            facts.colour = self.windows.iter().find(|w| w.id == facts.id).and_then(|w| self.window_colour(&w.window));
            let Some(old) = self.core.state().session().window(facts.id) else { continue };
            let (changed, title_changed) = differ(old, &facts);
            if old.colour != facts.colour {
                // (Its luminances and target too: what an HDR window's light is decoded and compressed by.)
                let shown =
                    facts.colour.as_ref().map(|c| format!("{:?} {:?}, luminances {:?}, target {:?}", c.primaries, c.transfer, c.luminances(), c.target));
                log::info!("compositor: window {}'s colour is now {}", facts.id, shown.as_deref().unwrap_or("unspecified"));
            }
            let title = title_changed.then(|| WindowEvent::Title { window: facts.id, title: std::mem::take(&mut facts.title) });
            match (changed, title) {
                (true, Some(title)) => self.core.handle(clamshell_state::Event::WindowBatch(vec![WindowEvent::Changed(facts), title])),
                (true, None) => self.core.handle(WindowEvent::Changed(facts).into()),
                (false, Some(title)) => self.core.handle(title.into()),
                (false, None) => {}
            }
        }
        // (Kept, with what it holds, for the next frame's.)
        self.changed_facts = queued;
    }
}

/// What differs between the facts the state has of a window, `old`, and its facts as they are now, `new`:
/// whether any it takes from `Changed` (app id, parent, limits, role, colour; the process is the state's
/// own), and whether its title, which has an event of its own.
pub(crate) fn differ(old: &WindowFacts, new: &WindowFacts) -> (bool, bool) {
    let changed = old.app_id != new.app_id || old.parent != new.parent || old.limits != new.limits || old.role != new.role || old.colour != new.colour;
    (changed, old.title != new.title)
}
