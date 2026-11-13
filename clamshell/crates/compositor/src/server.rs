//! The server: what it holds, and its turn after each dispatch, which carries out the compositor's own
//! effects. The windows are in `windows`, the screens in `screens`, frame pacing in `pacing`, the clients
//! in `clients`, the protocols' states in `protocols`, input in `input` and the modules it leads to (the
//! pointer in `pointer`), and the X11 bridge in `x11`.

use std::time::Instant;

use clamshell_state::{Compositor, Effect, State};
use clamshell_ui::{Config, Core, Error};
use smithay::{
    desktop::PopupManager,
    input::Seat,
    reexports::wayland_server::{DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    wayland::{input_method::InputMethodSeat, output::OutputManagerState, text_input::TextInputSeat},
};

use crate::clients::Process;
use crate::windows::ClientWindow;

/// The compositor: the UI's core it hosts, the clients' windows and the protocols' states, the screens,
/// input, and what a host reads after each turn.
pub(crate) struct Server {
    /// The UI and the state it owns.
    pub core: Core,
    /// The screens' colour and the colour protocols' objects.
    pub colour: crate::colour::State,
    pub dh: DisplayHandle,
    /// The event loop's handle, for a commit's buffer to wake it when ready (see `CompositorHandler::new_surface`).
    pub loop_handle: Option<smithay::reexports::calloop::LoopHandle<'static, Server>>,
    /// Smithay's states of the protocols served.
    pub protocols: crate::protocols::Protocols,
    /// The clock presentation feedback and commit timing are told in.
    pub clock: smithay::utils::Clock<smithay::utils::Monotonic>,
    /// Clients' dmabufs to import with the renderer before the next drawing (see `dmabuf`).
    pub pending_imports: Vec<(smithay::backend::allocator::dmabuf::Dmabuf, smithay::wayland::dmabuf::ImportNotifier)>,
    /// The one seat, with a keyboard, a pointer and touch.
    pub seat: Seat<Self>,
    pub popups: PopupManager,
    /// The xdg menu open, with its grab (see `popup`).
    pub menu: Option<crate::popup::Menu>,
    /// The clients' windows, in stacking order, the frontmost last.
    pub windows: Vec<ClientWindow>,
    /// What is shown where (see `scene`).
    pub scene: crate::scene::Scene,
    pub screens: crate::screens::Screens,
    pub pointer: crate::pointer::Pointer,
    pub touch: crate::touch::Touches,
    /// Whether the desktop's Home key (F12, on a desktop host) is down.
    pub keyboard_home: bool,
    /// A VT asked for with Ctrl+Alt+F1..F12, for the host whose seat can switch.
    pub vt_switch: Option<i32>,
    /// The source the on-screen keyboard's keys are sent from, apart from a host's keyboard.
    pub keyboard_source: smithay::input::keyboard::KeyboardSource,
    /// The on-screen keyboard's keys held down (see `keyboard`).
    pub held_keys: [Option<crate::keyboard::HeldKey>; clamshell_state::bottom::keyboard::TYPED],
    pub pacing: crate::pacing::Pacing,
    /// Whether the event loop ends: the state quit, or a failure left no way on.
    pub exit: bool,
    /// Whether the state asked for a screenshot, which the host takes with its next drawing.
    pub screenshot_requested: bool,
    /// When the server began, the time frame callbacks and cursor animations count from.
    pub started: Instant,
    pub idle: crate::idle::Idle,
    /// The state's revision the windows' `shown` was last worked out at (see [`Server::refresh_shown`]).
    pub presentation_revision: Option<u64>,
    /// The last window events, dumped by `Compositor::DumpWindowEvents` (see `trace`).
    pub trace: std::rc::Rc<std::cell::RefCell<crate::trace::Ring>>,
    /// The Wayland socket's name (WAYLAND_DISPLAY).
    pub socket: String,
    /// Where the effects that aren't the compositor's own go.
    on_effect: Box<dyn FnMut(&Effect)>,
    /// The clients' processes, identified off this thread (see `clients`).
    pub identities: crate::clients::Identities,
    /// Windows' facts as they changed since the last frame, X11's as the window manager read them,
    /// told to the state at the frame (see [`Server::flush_facts`]).
    pub changed_facts: Vec<clamshell_state::session::windows::WindowFacts>,
    /// Counts the changes to the windows as their clients and the window manager left them, which the
    /// scene is placed from (see [`Server::windows_changed`]).
    pub windows_epoch: u64,
    /// What surfaces committed since the hosts last looked (see [`Server::surface_committed`]).
    pub committed: crate::scene::Committed,
    /// What the windows were last configured from (see `Server::configure_windows`): the state's
    /// revision, the windows' epoch and the screens' areas for windows.
    pub configured_from: Option<crate::windows::ConfiguredFrom>,
    /// How many times the windows were configured, for the tests to count.
    #[cfg(test)]
    pub configures: usize,
    /// The id the next window gets, Wayland's and X11's alike.
    pub next_id: i64,
    pub x11: crate::x11::Bridge,
}

impl Server {
    pub fn new(
        state: State,
        config: Config,
        dh: DisplayHandle,
        relative_motion: bool,
        wake: impl Fn() + Send + Sync + 'static,
        identify: impl Fn(u32) -> Process + Send + Sync + 'static,
        on_effect: impl FnMut(&Effect) + 'static,
    ) -> Result<Self, Error> {
        let clock = smithay::utils::Clock::<smithay::utils::Monotonic>::new();
        let mut protocols = crate::protocols::Protocols::new(&dh, clock.id() as u32);
        let mut seat = protocols.seats.new_wl_seat(&dh, "clamshell");
        seat.add_keyboard(Default::default(), 200, 25)?;
        seat.add_pointer();
        seat.add_touch();
        seat.input_method();
        seat.text_input().set_compositor_input_method(true);
        let screens = crate::screens::Screens::new(&dh, &config);
        OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let trace = std::rc::Rc::new(std::cell::RefCell::new(crate::trace::Ring::new()));
        let observed = trace.clone();
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(wake);
        let identities = crate::clients::Identities::new(identify, wake.clone());
        let mut core = Core::new(state, config.views, move || wake())?;
        if let Some(clocks) = config.clock {
            core.read_clocks(clocks);
        }
        core.observe_events(move |event, state| observed.borrow_mut().record(event, state));
        let mut server = Self {
            clock,
            core,
            screens,
            colour: Default::default(),
            protocols,
            pending_imports: Vec::new(),
            seat,
            dh,
            loop_handle: None,
            popups: PopupManager::default(),
            menu: None,
            windows: Vec::new(),
            pointer: crate::pointer::Pointer::new(),
            pacing: Default::default(),
            keyboard_home: false,
            vt_switch: None,
            keyboard_source: smithay::input::keyboard::KeyboardSource::new_auxiliary(),
            held_keys: Default::default(),
            touch: crate::touch::Touches::new(),
            exit: false,
            screenshot_requested: false,
            started: Instant::now(),
            idle: crate::idle::Idle::new(),
            presentation_revision: None,
            scene: crate::scene::Scene::default(),
            trace,
            socket: String::new(),
            on_effect: Box::new(on_effect),
            identities,
            changed_facts: Vec::new(),
            windows_epoch: 0,
            committed: Default::default(),
            configured_from: None,
            #[cfg(test)]
            configures: 0,
            next_id: 1,
            x11: Default::default(),
        };
        if relative_motion {
            server.enable_relative_pointer();
        }
        server.resize(server.screens.size);
        Ok(server)
    }

    pub(crate) fn reject_client(&self, surface: &WlSurface, message: &str) {
        log::warn!("compositor: rejecting client surface {:?}: {message}", surface.id());
        let Some(client) = surface.client() else { return };
        let backend = self.dh.backend_handle();
        let mut display = None;
        // Posting the error also flushes it. Merely marking a client dead outside a
        // protocol dispatch can leave its socket waiting for another incoming request.
        if backend
            .with_all_objects_for(client.id(), |object| {
                if object.protocol_id() == 1 {
                    display = Some(object);
                }
            })
            .is_ok()
            && let Some(display) = display
        {
            let message = std::ffi::CString::new(message).unwrap_or_else(|_| c"client request rejected".to_owned());
            backend.post_error(display, 3, message); // wl_display.implementation
        }
    }

    /// A buffer of `surface` that couldn't be imported for drawing: `client's` when the buffer itself was
    /// bad (see [`crate::render::clients_fault`]). A Wayland client is disconnected for a bad buffer, as for
    /// any request it can't make. Otherwise the failure is ours (the GPU's memory, a context lost in a
    /// recovery), and the surface just isn't drawn this time and is tried again at the next drawing, logged
    /// as a warning once for the surface. Xwayland is never disconnected, since it carries every X11
    /// program.
    pub(crate) fn refuse_buffer(&self, surface: &WlSurface, message: &str, clients: bool) {
        let xwayland = surface.client().and_then(|c| c.get_data::<crate::clients::ClientState>().map(|s| s.xwayland)).unwrap_or(false);
        if clients && !xwayland {
            return self.reject_client(surface, message);
        }
        let first = smithay::wayland::compositor::with_states(surface, |states| states.data_map.insert_if_missing(|| BufferRefused));
        if first {
            log::warn!("compositor: a surface {:?} isn't drawn: {message}", surface.id());
        } else {
            log::debug!("compositor: a surface {:?} isn't drawn: {message}", surface.id());
        }
    }

    /// The frame's work: the windows' facts changed by the dispatch's requests told to the state, once,
    /// then the turn, then the first configure of each window that opened.
    pub fn frame(&mut self) {
        self.flush_facts();
        self.turn();
        // Order: a window's first configure waits for the facts of the requests that came with its initial
        // commit (SDL sets the title after it), which a rule may match to send the window down, so that it
        // is the window's only configure for its placement. A second one sent before the client acked the
        // first can be acked out of order: SDL acks a configure after a newer one when it waits on the
        // compositor while handling it (dethrace's map window, which a rule sends down).
        self.configure_opened();
    }

    pub fn turn(&mut self) {
        self.take_identified();
        // A destructor event must follow the dispatch that installs the new object's data.
        // Sending it from get_information itself removes the object before wayland-backend installs it.
        for information in self.colour.information.drain(..) {
            information.done();
        }
        self.expire_activation_tokens(Instant::now());
        self.update_idle(Instant::now());
        self.report_frames(Instant::now());
        self.report_screens();
        self.release_keys(Instant::now());
        self.core.run(Instant::now());
        while let Some(effect) = self.core.next_effect() {
            let Effect::Compositor(own) = effect else {
                (self.on_effect)(&effect);
                continue;
            };
            match own {
                Compositor::DumpWindowEvents(path) => crate::trace::save(self.trace.borrow().snapshot(self.core.state()), path),
                Compositor::Screenshot => self.screenshot_requested = true,
                Compositor::Quit => self.exit = true,
                Compositor::Close(ids) => {
                    self.x11.close.extend(ids.iter().copied().filter(|id| {
                        self.core.state().session().window(*id).is_some()
                            && self.windows.iter().all(|window| window.id != *id || window.window.toplevel().is_none())
                    }));
                    for client in self.windows.iter().filter(|w| ids.contains(&w.id)) {
                        if let Some(surface) = client.window.toplevel() {
                            surface.send_close();
                        }
                    }
                }
                // The second screen is on only while the screens are.
                Compositor::Outputs { top, bottom } => {
                    let [was_on, _] = self.screens.on;
                    if top && !was_on {
                        self.pacing.frames_kept_until = Some(Instant::now() + crate::frames::SPAN);
                    }
                    self.screens.on = [top, top && bottom];
                }
                Compositor::Refresh(hz) => self.screens.refresh_wanted = hz,
                Compositor::Scrolling(scrolling) => self.pointer.scrolling = scrolling,
                Compositor::Key(stroke) => self.stroke(&stroke, Instant::now()),
                Compositor::KeyUp(key) => self.key_up(key, Instant::now()),
            }
        }
        self.sync_windows();
        self.popups.cleanup();
    }

    /// Gives the state the histogram the colour pipeline measured (see [`crate::colour::histogram`]).
    pub(crate) fn report_histogram(&mut self, histogram: clamshell_state::colour::Histogram) {
        self.core.handle(clamshell_state::Event::Reading(clamshell_state::Reading::Histogram(Box::new(histogram))));
    }
}

/// Marks a surface whose buffer couldn't be drawn, so that it is warned of once (see
/// [`Server::refuse_buffer`]).
struct BufferRefused;
