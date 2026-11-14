//! ClamShell's compositor on the machine's own screens: a seat from libseat, the GPU through DRM and GBM,
//! input from libinput. The device profile names the connector of each screen and how its panel is
//! mounted. Each screen is composed on its own (the colour pipeline, a scene each), turned as its panel
//! is; its page flips pace its frames and the composing of commits to it, independently of the other
//! screen's, and their times are the presentation feedback clients get. An external display connected
//! mirrors the top screen and paces it instead (see `external`).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::EventSender;
use crate::plane_layers::{PlaneLayers, Planed};
use crate::presenter::Presenter;
use crate::ui_scanout::UiScanout;
use crate::window_scanout::{Candidate, Shape, WindowScanout};
use clamshell_device::{DeviceProfile, Rotation, ScreenRole, TouchSelector, Touchscreen};
use clamshell_state::colour::ColourDescription;
use clamshell_state::{Effect, State};
use clamshell_ui::{Config, Error};
use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{DrmDevice, DrmDeviceFd, DrmEvent, DrmEventMetadata, DrmEventTime},
        egl::{EGLContext, EGLDisplay},
        input::{DeviceCapability, InputEvent},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{Bind, ImportDma, element::RenderElementStates, gles::GlesRenderer},
        session::{Event as SessionEvent, Session, libseat::LibSeatSession},
    },
    reexports::{
        drm::control::{Device as ControlDevice, ModeTypeFlags, connector, crtc},
        input::{Device as InputDevice, Libinput},
        rustix::fs::OFlags,
    },
    utils::{Buffer, DeviceFd, Logical, Monotonic, Physical, Rectangle, Size, Time, Transform},
};

mod commit;
mod external;
mod input_areas;
mod shows;
mod turn;
#[cfg(test)]
mod turns_tests;
use commit::*;
use external::*;
use input_areas::*;
use shows::*;
use turn::*;

use crate::{
    base::Base,
    clients::Process,
    colour::render::Pipeline,
    render::{self, UiFrame},
    server::Server,
};

/// A screen: one of the two panels, or an external display (see `external`); its connector's CRTC, its
/// swapchain, and where it is in the scene.
struct Screen {
    /// The panel's role, or for an external display the panel whose picture it shows (the top's).
    role: ScreenRole,
    connector: connector::Handle,
    crtc: crtc::Handle,
    /// An external display's facts; None for a panel.
    external: Option<External>,
    /// Whether its flips pace the windows of its part of the scene (see [`pacer`]), and, for a panel,
    /// whether an external display mirrors it, which paces it instead.
    paces: bool,
    mirrored: bool,
    /// Its light drawn at a fraction of its panel's (the headroom mode, see [`headroom`]): composed, its
    /// overlay and cursor composed too, as neither its own buffers' CRTC colour nor a plane's LUT is scaled
    /// with it.
    scaled: bool,
    /// The parts of the scene whose windows it paces, while it does, as the server's pacing takes them: its
    /// own (`Some(down)`), or both (None) while no screen shows the other part (see [`paced`]).
    paced: Option<bool>,
    surface: Presenter,
    /// The elements' states in the frame queued, for its flip; refilled in place for each frame, so that
    /// queueing one allocates nothing.
    queued: RenderElementStates,
    /// The presentation feedback of the frame queued, for its flip.
    feedback: crate::pacing::Feedback,
    /// The screen's part of the scene, and its mode's size before its panel's turn.
    part: Rectangle<i32, Buffer>,
    size: Size<i32, Physical>,
    transform: Transform,
    /// How long a frame is shown.
    interval: Duration,
    /// The scene changed in the screen's part since its last frame.
    dirty: bool,
    /// The commits its last frame callbacks answered, and when an idle screen may send the next ones.
    answered: u64,
    /// The commit counter captured with a drawing, before its fence or KMS submission completes.
    drawn_commits: u64,
    next_callbacks: Option<Instant>,
    /// When a capped window's frame callback held back is due.
    held: Option<Instant>,
    /// Whether it is on, as the state last asked.
    on: bool,
    /// The connector's modes of the screen's size, the one it started with, and the refresh last set (0:
    /// the starting one).
    modes: Vec<smithay::reexports::drm::control::Mode>,
    start_mode: smithay::reexports::drm::control::Mode,
    refresh: u32,
    /// When its last frame was shown, by the flip's time.
    flipped: Option<Time<Monotonic>>,
    /// What it shows (see [`shows()`]).
    shows: Shows,
    /// Its own buffers, with CLAMSHELL_SCANOUT=1, for while it shows nothing but ClamShell (see
    /// `ui_scanout`).
    ui: Option<UiScanout>,
    /// With CLAMSHELL_SCANOUT=1, its means to show a window from the window's own buffer (see
    /// `window_scanout`), the window's buffer it shows so, the window told the plane's formats, the shape
    /// the display engine last took, and why a window alone on it is composed, as last logged.
    window: Option<WindowScanout>,
    candidate: Option<Candidate>,
    fed: Option<i64>,
    tested: Option<Shape>,
    composed_why: Option<&'static str>,
    /// With CLAMSHELL_SCANOUT=1, its overlay layer and cursor on planes of their own (see `plane_layers`),
    /// and whether what they show changed since its last commit.
    layers: Option<PlaneLayers>,
    layers_dirty: bool,
    /// Whether its commits fail for a while now (busy, or failing otherwise), logged at the first.
    failing: bool,
    /// Whether turning it off fails, tried again each turn: logged at the first.
    off_failing: bool,
    /// Whether composing it fails, every turn: logged at the first.
    compose_failing: bool,
    timing: crate::frame_timing::Monitor,
    schedule: crate::frame_schedule::Schedule,
    needs_compose: bool,
    /// What was on its planes when it last composed, which the composition left out.
    composed_planed: Planed,
    hw_clock: bool,
}

impl Screen {
    /// A screen showing `part` of the scene in `mode` on `crtc`, turned by `transform`, on and to be drawn
    /// whole; with none of the means to show anything but frames composed (see `run`).
    #[allow(clippy::too_many_arguments)]
    fn new(
        role: ScreenRole,
        connector: connector::Handle,
        crtc: crtc::Handle,
        surface: Presenter,
        mode: smithay::reexports::drm::control::Mode,
        modes: Vec<smithay::reexports::drm::control::Mode>,
        part: Rectangle<i32, Buffer>,
        transform: Transform,
        external: Option<External>,
    ) -> Screen {
        let (w, h) = mode.size();
        Screen {
            role,
            connector,
            crtc,
            paces: external.is_none(),
            mirrored: false,
            scaled: false,
            paced: Some(role == ScreenRole::Bottom),
            external,
            surface,
            part,
            size: Size::from((i32::from(w), i32::from(h))),
            transform,
            interval: period(&mode),
            dirty: true,
            answered: 0,
            drawn_commits: 0,
            next_callbacks: None,
            held: None,
            on: true,
            modes,
            start_mode: mode,
            refresh: 0,
            flipped: None,
            queued: RenderElementStates::default(),
            feedback: Default::default(),
            shows: Shows::Composed,
            ui: None,
            window: None,
            candidate: None,
            fed: None,
            tested: None,
            composed_why: None,
            layers: None,
            layers_dirty: false,
            failing: false,
            off_failing: false,
            compose_failing: false,
            timing: Default::default(),
            schedule: Default::default(),
            needs_compose: true,
            composed_planed: Planed::default(),
            hw_clock: false,
        }
    }

    /// Whether it shows the second screen's part of the scene.
    fn down(&self) -> bool {
        self.role == ScreenRole::Bottom
    }

    /// Its scene's index: the top screen's 0, the second's 1.
    fn scene(&self) -> usize {
        usize::from(self.down())
    }

    /// Its name in the log: "Top", "Bottom" or "external".
    fn name(&self) -> &'static str {
        match (&self.external, self.role) {
            (Some(_), _) => "external",
            (None, ScreenRole::Top) => "Top",
            (None, ScreenRole::Bottom) => "Bottom",
        }
    }

    /// Drops what its buffers hold, as after it was off or away, or a flip was lost: the next frame is
    /// drawn whole, composed or its own.
    fn reset_buffers(&mut self) {
        self.timing.cancel();
        self.schedule.reset();
        self.needs_compose = true;
        self.hw_clock = false;
        self.flipped = None;
        self.surface.reset_buffers();
        // A frame in flight is taken as never shown.
        self.feedback.discard();
        if let Some(ui) = &mut self.ui {
            ui.reset();
        }
        if let Some(layers) = &mut self.layers {
            layers.reset();
            self.layers_dirty = true;
        }
    }

    /// Which of its layers are on their planes this turn.
    fn planed(&self) -> Planed {
        self.layers.as_ref().map(|layers| layers.planed).unwrap_or_default()
    }

    /// Delay only GPU composition; scanout, first frames, and screenshots keep their existing path.
    fn composition_due(&mut self, clock: Time<Monotonic>, now: Instant, capture: bool) -> Option<Instant> {
        if capture || !self.hw_clock {
            self.schedule.cancel();
            return None;
        }
        let target = now + Duration::from(self.next_shown(clock)).saturating_sub(Duration::from(clock));
        if let Some(wake) = self.schedule.deadline(now, target, self.interval) {
            return Some(wake);
        }
        if let Some(target) = self.schedule.started(now) {
            log::debug!(
                "drm schedule: screen={} interval_us={} budget_us={} lead_us={}",
                self.name(),
                self.interval.as_micros(),
                self.schedule.budget(self.interval).as_micros(),
                target.saturating_duration_since(now).as_micros()
            );
        }
        None
    }

    /// When a frame composed at `now` would be shown (see [`next_shown`]).
    fn next_shown(&self, now: Time<Monotonic>) -> Time<Monotonic> {
        Time::from(next_shown(self.flipped.map(Duration::from), self.interval, self.surface.in_flight(), Duration::from(now)))
    }
}

/// When a frame composed at `now` is shown on a screen showing one every `interval`, last at `flipped`:
/// the next refresh after `now`, whole refreshes on from the last flip, and a refresh later if a frame is
/// `pending` already.
fn next_shown(flipped: Option<Duration>, interval: Duration, pending: bool, now: Duration) -> Duration {
    let interval = interval.max(Duration::from_micros(1));
    let next = match flipped {
        Some(flipped) if flipped <= now => {
            let whole = u32::try_from(now.saturating_sub(flipped).as_nanos() / interval.as_nanos()).unwrap_or(u32::MAX);
            flipped + interval.saturating_mul(whole.saturating_add(1))
        }
        _ => now + interval,
    };
    if pending { next + interval } else { next }
}

/// A mode's timing, from which its refresh is worked out.
#[derive(Debug, Clone, Copy)]
struct ModeTiming {
    /// The pixel clock, in kHz.
    clock: u32,
    /// Pixels a line and lines a frame, blanking included.
    htotal: u16,
    vtotal: u16,
    interlaced: bool,
    doublescan: bool,
    /// Times each line is scanned (0 or 1: once).
    vscan: u16,
}

impl ModeTiming {
    fn of(mode: &smithay::reexports::drm::control::Mode) -> ModeTiming {
        use smithay::reexports::drm::control::ModeFlags;
        ModeTiming {
            clock: mode.clock(),
            htotal: mode.hsync().2,
            vtotal: mode.vsync().2,
            interlaced: mode.flags().contains(ModeFlags::INTERLACE),
            doublescan: mode.flags().contains(ModeFlags::DBLSCAN),
            vscan: mode.vscan(),
        }
    }

    /// Its frame's length in nanoseconds and its pixel clock in Hz, as the kernel works out the refresh
    /// (`drm_mode_vrefresh`); None for a mode without a clock or a size.
    fn ratio(self) -> Option<(u64, u64)> {
        let mut pixels = u64::from(self.htotal) * u64::from(self.vtotal);
        if self.doublescan {
            pixels *= 2;
        }
        if self.vscan > 1 {
            pixels *= u64::from(self.vscan);
        }
        let hz = u64::from(self.clock) * 1000 * if self.interlaced { 2 } else { 1 };
        (pixels > 0 && hz > 0).then_some((pixels, hz))
    }

    /// How long its frame is shown, to the nanosecond: the kernel's whole hertz (`vrefresh`) would take
    /// 59.94 Hz as 60, a millisecond a second off.
    fn period(self) -> Option<Duration> {
        let (pixels, hz) = self.ratio()?;
        Some(Duration::from_nanos(u64::try_from(u128::from(pixels) * 1_000_000_000 / u128::from(hz)).unwrap_or(u64::MAX)))
    }

    /// Its refresh in mHz, rounded.
    fn millihertz(self) -> Option<i32> {
        let (pixels, hz) = self.ratio()?;
        i32::try_from((u128::from(hz) * 1000 + u128::from(pixels) / 2) / u128::from(pixels)).ok()
    }
}

/// How long a frame of `mode` is shown (see [`ModeTiming::period`]); from its whole hertz for a mode without
/// its timing, which no screen should have.
fn period(mode: &smithay::reexports::drm::control::Mode) -> Duration {
    ModeTiming::of(mode).period().unwrap_or_else(|| {
        log::warn!("drm: a mode without its timing ({mode:?}): its refresh taken as {} Hz", mode.vrefresh());
        Duration::from_micros(1_000_000 / u64::from(mode.vrefresh().max(1)))
    })
}

/// `mode`'s refresh in mHz, as clients are told it (see [`ModeTiming::millihertz`]); from its whole hertz
/// for a mode without its timing.
fn millihertz(mode: &smithay::reexports::drm::control::Mode) -> i32 {
    ModeTiming::of(mode).millihertz().unwrap_or_else(|| i32::try_from(mode.vrefresh()).unwrap_or(60).saturating_mul(1000))
}

/// What drawing needs, shared by the loop's sources.
struct Drawing {
    handle: crate::frame_timing::LoopAccess,
    visuals: crate::drawing_demand::Visuals,
    /// The GPU's display device and its buffers' allocator, which an external display's screen is made
    /// with when it is connected; and the panels' connectors by name, which are no external display.
    drm: DrmDevice,
    gbm: GbmDevice<DrmDeviceFd>,
    panels: [&'static str; 2],
    /// The panels' colour, the top's then the second's, from the device profile.
    colours: [ColourDescription; 2],
    renderer: GlesRenderer,
    pipeline: Pipeline,
    screens: Vec<Screen>,
    /// The top screen's UI, the second's, and their overlays.
    frames: [UiFrame; 4],
    cursor: crate::cursor::Cursor,
    elements: Vec<render::Element>,
    /// Each scene's elements as last composed: the top screen's, the second's.
    states: [RenderElementStates; 2],
    /// Whether the seat is another session's (another VT shown): nothing is drawn or committed meanwhile.
    away: bool,
    /// Whether a connector is being probed for an external display, off this thread, which answers on
    /// `probes`; whether the connectors changed meanwhile; and the connectors whose display couldn't be
    /// shown, left until they are unplugged (see `external`).
    probing: bool,
    look_again: bool,
    probes: smithay::reexports::calloop::channel::Sender<Probed>,
    failed: Vec<connector::Handle>,
}

/// A connector chosen for a screen: its handle, mode, the modes it has of that size, its CRTC, and its
/// panel's size in millimetres, if it says.
struct Chosen {
    connector: connector::Handle,
    mode: smithay::reexports::drm::control::Mode,
    modes: Vec<smithay::reexports::drm::control::Mode>,
    crtc: crtc::Handle,
    millimetres: Option<(u32, u32)>,
}

/// Runs the compositor on the machine's screens until ClamShell quits. With `scanout` (CLAMSHELL_SCANOUT=1),
/// direct scanout is tried (see `crate::scanout`).
#[allow(clippy::too_many_arguments)]
pub fn run(
    state: State,
    mut config: Config,
    cursors: crate::CursorImages,
    start: impl FnOnce(EventSender, crate::Displays),
    on_effect: impl FnMut(&Effect) + 'static,
    identify: impl Fn(u32) -> Process + Send + Sync + 'static,
    on_capture: impl FnMut(Result<clamshell_state::ScreenshotPixels, String>) + 'static,
    quit: crate::QuitSignals,
    scanout: bool,
) -> Result<(), Error> {
    let profile = *state.profile();
    let (mut session, notifier) = LibSeatSession::new().map_err(|e| format!("drm: no seat: {e}"))?;
    let seat = session.seat();
    let gpu = smithay::backend::udev::primary_gpu(&seat)?
        .or_else(|| smithay::backend::udev::all_gpus(&seat).inspect_err(|e| log::warn!("drm: listing the seat's GPUs: {e}")).ok()?.into_iter().next())
        .ok_or("drm: no GPU on the seat")?;
    log::info!("drm: {} on seat {seat}", gpu.display());
    let fd = session.open(&gpu, OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK).map_err(|e| format!("drm: {}: {e}", gpu.display()))?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    // The connectors are left as they are, so each screen can keep the mode the kernel already set.
    if scanout {
        crate::plane_layers::ask_for_cursor_planes(&fd);
    }
    let (mut drm, drm_notifier) = DrmDevice::new(fd.clone(), false).map_err(|e| format!("drm: {e}"))?;
    let sync_fd = fd.clone();
    let gbm = GbmDevice::new(fd).map_err(|e| format!("drm: gbm: {e}"))?;
    let mut renderer = gles(gbm.clone())?;

    let top = choose(&drm, &profile, ScreenRole::Top, None)?;
    // Without the second screen (a broken panel, an output missing), ClamShell runs on the top screen: the
    // second is laid out as usual, but shown nowhere.
    let logical = |chosen: &Chosen, role: ScreenRole| {
        let (w, h) = chosen.mode.size();
        let turned = transform(profile.screen(role).rotation).transform_size(Size::<i32, Physical>::from((i32::from(w), i32::from(h))));
        Size::<i32, Logical>::from((turned.w, turned.h))
    };
    let top_size = logical(&top, ScreenRole::Top);
    // (The screens are laid out side by side at one height, see `crate::screens`: a second screen of
    // another height is left out the same way.)
    let bottom =
        choose(&drm, &profile, ScreenRole::Bottom, Some(top.crtc)).inspect_err(|e| log::error!("{e}: running on the top screen alone")).ok().filter(|bottom| {
            let height = logical(bottom, ScreenRole::Bottom).h;
            if height != top_size.h {
                log::error!(
                    "drm: the second screen is {height} high, the top {}: screens of different heights aren't laid out; running on the top screen alone",
                    top_size.h
                );
            }
            height == top_size.h
        });
    if scanout {
        let mut crtcs = vec![("the top screen", top.crtc)];
        crtcs.extend(bottom.as_ref().map(|b| ("the second screen", b.crtc)));
        crate::scanout::report(&drm, &crtcs);
    }
    let bottom_size = bottom.as_ref().map_or(top_size, |b| logical(b, ScreenRole::Bottom));
    config.top_size = (top_size.w as u32, top_size.h as u32);
    config.bottom_size = (bottom_size.w as u32, bottom_size.h as u32);

    let mut base = Base::new(state, config, true, identify, on_effect, quit)?;
    let server = &mut base.server;
    let bottom_millimetres = bottom.as_ref().and_then(|b| b.millimetres);
    server.screens.millimetres =
        [crate::screens::shown_millimetres(top.millimetres, &profile.top), crate::screens::shown_millimetres(bottom_millimetres, &profile.bottom)];
    log::info!("drm: the screens' millimetres {:?} (connector {:?}, {:?})", server.screens.millimetres, top.millimetres, bottom_millimetres);
    // No host window takes the focus away: pointer capture is always possible.
    server.pointer.host_focused = true;
    server.screens.refresh = millihertz(&top.mode);
    server.screens.bottom_refresh = bottom.as_ref().map(|b| millihertz(&b.mode));
    server.resize(server.screens.size);
    server.advertise_dmabuf(&renderer);
    // Explicit sync, where the GPU can wait on a timeline point by an eventfd; without it, clients' buffers
    // are waited on by their implicit fences (see `CompositorHandler::new_surface`).
    if smithay::wayland::drm_syncobj::supports_syncobj_eventfd(&sync_fd) {
        server.protocols.syncobj = Some(smithay::wayland::drm_syncobj::DrmSyncobjState::new::<Server>(&server.dh, sync_fd));
        log::info!("drm: explicit sync offered");
    } else {
        log::info!("drm: no syncobj eventfd on {}: no explicit sync, buffers' implicit fences only", gpu.display());
    }
    let mut pipeline = Pipeline::new(&mut renderer, server)?;
    crate::colour::protocol::install(&server.dh);
    // Each screen encoded for its panel, and described to clients as it, from the device profile.
    let panels = [ColourDescription::from(profile.top.colour), ColourDescription::from(profile.bottom.colour)];
    pipeline.set_outputs(&mut renderer, panels)?;
    server.describe_screens(panels);
    log::info!("drm: panels' colour: top {:?}, second {:?}", panels[0], panels[1]);

    let mut screens = Vec::new();
    let shown = [Some((ScreenRole::Top, &top, 0)), bottom.as_ref().map(|b| (ScreenRole::Bottom, b, top_size.w))];
    for (role, chosen, x) in shown.into_iter().flatten() {
        let surface = presenter(&mut drm, &gbm, &renderer, chosen.crtc, chosen.mode, chosen.connector).map_err(|e| format!("drm: {role:?} screen: {e}"))?;
        log::info!("drm: {role:?} screen on {} at {:?}, {}", profile.screen(role).connector, chosen.mode.size(), surface.format());
        let width = if role == ScreenRole::Top { top_size.w } else { bottom_size.w };
        let part = Rectangle::new((x, 0).into(), (width, server.screens.size.1).into());
        let transform = transform(profile.screen(role).rotation);
        screens.push(Screen::new(role, chosen.connector, chosen.crtc, surface, chosen.mode, chosen.modes.clone(), part, transform, None));
    }
    // With CLAMSHELL_SCANOUT=1, each screen's own buffers, a window's and the planes.
    if scanout {
        scanout_ways(&mut screens, server, &drm, &gbm, &renderer, &profile, panels);
    }

    // The top screen's rates, for the refresh setting.
    let mut rates = clamshell_state::presentation::modes::DisplayModes::default();
    for mode in &top.modes {
        rates.add(i32::try_from(mode.vrefresh()).unwrap_or(0).saturating_mul(1000));
    }
    rates.set_start(i32::try_from(top.mode.vrefresh()).unwrap_or(0).saturating_mul(1000));
    server.core.handle(clamshell_state::Reading::DisplayModes(rates).into());

    let (probes, probed_connectors) = smithay::reexports::calloop::channel::channel();
    let drawing = Rc::new(RefCell::new(Drawing {
        handle: crate::frame_timing::LoopAccess::new(base.event_loop.handle()),
        visuals: Default::default(),
        drm,
        gbm,
        panels: [profile.top.connector, profile.bottom.connector],
        colours: panels,
        renderer,
        pipeline,
        screens,
        frames: std::array::from_fn(|_| UiFrame::new()),
        cursor: crate::cursor::Cursor::new(cursors),
        elements: Vec::new(),
        states: [RenderElementStates::default(), RenderElementStates::default()],
        away: false,
        probing: false,
        look_again: false,
        probes,
        failed: Vec::new(),
    }));
    let on_capture = Rc::new(RefCell::new(on_capture));
    let handle = base.event_loop.handle();
    watch_connectors(&handle, &drawing, probed_connectors, &seat, &mut base.server)?;
    watch_flips(&handle, &drawing, &on_capture, drm_notifier)?;
    let libinput = watch_input(&handle, &session, &seat, Areas { profile, top: top_size, bottom: bottom_size })?;
    watch_seat(&handle, &drawing, &on_capture, notifier, libinput)?;
    base.run(start, move |server, now| step(&mut drawing.borrow_mut(), server, &mut *on_capture.borrow_mut(), now))
}

/// Connectors plugged and unplugged: an external display (see `external`), connected already or later,
/// probed off this thread, answering through `probed_connectors`.
fn watch_connectors(
    handle: &smithay::reexports::calloop::LoopHandle<'static, Server>,
    drawing: &Rc<RefCell<Drawing>>,
    probed_connectors: smithay::reexports::calloop::channel::Channel<Probed>,
    seat: &str,
    server: &mut Server,
) -> Result<(), Error> {
    let answers = drawing.clone();
    handle
        .insert_source(probed_connectors, move |event, _, server| {
            if let smithay::reexports::calloop::channel::Event::Msg(answer) = event {
                probed(&mut answers.borrow_mut(), server, answer);
            }
        })
        .map_err(|e| e.error)?;
    connectors_changed(&mut drawing.borrow_mut(), server);
    match smithay::backend::udev::UdevBackend::new(seat) {
        Ok(udev) => {
            let plugs = drawing.clone();
            handle
                .insert_source(udev, move |event, _, server| {
                    if let smithay::backend::udev::UdevEvent::Changed { .. } = event {
                        connectors_changed(&mut plugs.borrow_mut(), server);
                    }
                })
                .map_err(|e| e.error)?;
        }
        Err(error) => log::warn!("drm: no udev monitor ({error}): an external display is seen only at start and when the seat is back"),
    }
    Ok(())
}

/// Page flips: the frame shown, its time to the clients, and the next frame.
fn watch_flips<C: FnMut(Result<clamshell_state::ScreenshotPixels, String>) + 'static>(
    handle: &smithay::reexports::calloop::LoopHandle<'static, Server>,
    drawing: &Rc<RefCell<Drawing>>,
    on_capture: &Rc<RefCell<C>>,
    drm_notifier: smithay::backend::drm::DrmDeviceNotifier,
) -> Result<(), Error> {
    let flips = drawing.clone();
    let capture = on_capture.clone();
    handle
        .insert_source(drm_notifier, move |event, metadata, server| match event {
            DrmEvent::VBlank(crtc) => {
                let drawing = &mut *flips.borrow_mut();
                let Some(index) = drawing.screens.iter().position(|s| s.crtc == crtc) else {
                    return;
                };
                flipped(drawing, server, index, metadata.as_ref());
                step(drawing, server, &mut *capture.borrow_mut(), Instant::now());
            }
            DrmEvent::Error(error) => log::warn!("drm: {error}"),
        })
        .map_err(|e| e.error)?;
    Ok(())
}

/// Input through libinput on `seat`, each absolute device placed on its screen by `areas`; Ctrl+Alt+Fn
/// switches the VT. Returns libinput, which the seat suspends and resumes.
fn watch_input(
    handle: &smithay::reexports::calloop::LoopHandle<'static, Server>,
    session: &LibSeatSession,
    seat: &str,
    areas: Areas,
) -> Result<Libinput, Error> {
    let mut libinput = Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput.udev_assign_seat(seat).map_err(|()| format!("drm: libinput on seat {seat}"))?;
    let vt = session.clone();
    handle
        .insert_source(LibinputInputBackend::new(libinput.clone()), move |event, _, server| {
            if let InputEvent::DeviceAdded { device } = &event {
                log::info!("drm: input {} ({}) on the {:?} screen", device.name(), identifier(device), areas.role(device));
                if identifier(device) == TOUCHPAD {
                    tap(&mut device.clone());
                }
            }
            server.input(event, crate::input::Host { absolute_cursor: false, touch_frames: true, desktop_keys: false, scroll_direction: true }, |device| {
                areas.of(device)
            });
            if let Some(n) = server.vt_switch.take()
                && let Err(error) = vt.clone().change_vt(n)
            {
                log::warn!("drm: switching to VT {n}: {error}");
            }
        })
        .map_err(|e| e.error)?;
    Ok(libinput)
}

/// The seat: paused when another VT is shown, resumed when this one is back.
fn watch_seat<C: FnMut(Result<clamshell_state::ScreenshotPixels, String>) + 'static>(
    handle: &smithay::reexports::calloop::LoopHandle<'static, Server>,
    drawing: &Rc<RefCell<Drawing>>,
    on_capture: &Rc<RefCell<C>>,
    notifier: smithay::backend::session::libseat::LibSeatSessionNotifier,
    mut libinput: Libinput,
) -> Result<(), Error> {
    let resumed = drawing.clone();
    let paused = drawing.clone();
    let capture = on_capture.clone();
    handle
        .insert_source(notifier, move |event, _, server| match event {
            SessionEvent::PauseSession => {
                log::info!("drm: seat paused");
                libinput.suspend();
                let drawing = &mut *paused.borrow_mut();
                drawing.drm.pause();
                drawing.away = true;
            }
            SessionEvent::ActivateSession => {
                log::info!("drm: seat resumed");
                if let Err(()) = libinput.resume() {
                    log::warn!("drm: libinput did not resume");
                }
                // Every screen off and its state forgotten, as the console left them: one that is on is set
                // up whole by its next commit, one that is off stays so.
                let drawing = &mut *resumed.borrow_mut();
                if let Err(error) = drawing.drm.activate(true) {
                    log::warn!("drm: {error}");
                }
                drawing.away = false;
                for screen in &mut drawing.screens {
                    screen.reset_buffers();
                    if !screen.on {
                        screen.surface.off();
                        if let Some(layers) = &mut screen.layers {
                            layers.screen_off();
                        }
                    }
                }
                drawing.pipeline.redraw_all();
                // A display may have been plugged or unplugged meanwhile.
                connectors_changed(drawing, server);
                step(drawing, server, &mut *capture.borrow_mut(), Instant::now());
            }
        })
        .map_err(|e| e.error)?;
    Ok(())
}

/// With direct scanout on (CLAMSHELL_SCANOUT=1), each screen's ways of showing without composing: its own
/// buffers, for while it shows only ClamShell; a window from the window's buffer, with the feedback a window
/// alone on it gets; and its overlay and cursor planes, each plane for one screen only.
fn scanout_ways(
    screens: &mut [Screen],
    server: &Server,
    drm: &DrmDevice,
    gbm: &GbmDevice<DrmDeviceFd>,
    renderer: &GlesRenderer,
    profile: &DeviceProfile,
    panels: [ColourDescription; 2],
) {
    let renderer_formats = renderer.dmabuf_formats();
    for (screen, panel) in screens.iter_mut().zip(panels) {
        let layer = ui_screen(screen.role);
        let ((w, h), scale) = server.core.size(layer);
        // Turned as the composed frame turns it: a quarter clockwise in Smithay's projection for
        // `Transform::_90`, a screen pixel (x, y) landing in column h - 1 - y, row x.
        let quarter = profile.screen(screen.role).rotation == Rotation::Clockwise90;
        let mode = screen.surface.pending_mode().size();
        let formats = &screen.surface.surface().plane_info().formats;
        match UiScanout::new(drm.device_fd(), screen.crtc, mode, formats, (w * scale, h * scale), quarter, panel) {
            Ok(ui) => {
                log::info!("ui scanout: the {:?} screen can show ClamShell alone from its own buffers", screen.role);
                screen.ui = Some(ui);
            }
            Err(error) => log::warn!("ui scanout: the {:?} screen is composed: {error}", screen.role),
        }
    }
    // And each screen's means to show a window from its own buffer, with the feedback a window alone on
    // it gets: the plane's formats the renderer takes too (to compose them if refused), preferred.
    let main = crate::dmabuf::render_device(renderer);
    let node = smithay::backend::drm::DrmNode::from_file(drm.device_fd());
    for screen in screens.iter_mut() {
        let formats = screen.surface.surface().plane_info().formats.clone();
        let preferred: Vec<_> = formats.iter().copied().filter(|f| renderer_formats.contains(f)).collect();
        let feedback = match (main, &node) {
            (Some(main), Ok(node)) => smithay::wayland::dmabuf::DmabufFeedbackBuilder::new(main, renderer_formats.iter().copied())
                .add_preference_tranche(
                    node.dev_id(),
                    smithay::reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags::Scanout,
                    preferred,
                    4..=u32::MAX,
                )
                .build()
                .map_err(|e| e.to_string()),
            (None, _) => Err("no render device".into()),
            (_, Err(e)) => Err(format!("the display device: {e}")),
        };
        let feedback =
            feedback.inspect_err(|error| log::warn!("window scanout: the {:?} screen tells no window the plane's formats: {error}", screen.role)).ok();
        let plane = screen.surface.surface().plane();
        screen.window = Some(WindowScanout::new(drm.device_fd(), gbm, plane, formats, feedback));
    }
    // And each screen's overlay and cursor planes, each plane for one screen only.
    let mut taken = Vec::new();
    for screen in screens.iter_mut() {
        let ((w, h), scale) = server.core.size(ui_screen(screen.role));
        let quarter = profile.screen(screen.role).rotation == Rotation::Clockwise90;
        let role = format!("{:?}", screen.role);
        screen.layers = Some(PlaneLayers::new(drm, screen.crtc, (w * scale, h * scale), quarter, &mut taken, &role));
    }
}

/// The UI's screen for `role`.
fn ui_screen(role: ScreenRole) -> clamshell_ui::Screen {
    match role {
        ScreenRole::Top => clamshell_ui::Screen::Top,
        ScreenRole::Bottom => clamshell_ui::Screen::Bottom,
    }
}

/// Whether the screen, the bottom one if `down`, shows nothing but ClamShell's own view in the scene: no
/// window, overlay, dim layer or cursor on it (see `ui_scanout`).
fn ui_only(server: &Server, down: bool, planed: Planed) -> bool {
    use crate::scene::Shown;
    let on_it = |x: f64| server.screens.below(x) == down;
    let screen = if down { clamshell_ui::Screen::Bottom } else { clamshell_ui::Screen::Top };
    server.scene.shown().iter().all(|shown| match shown {
        Shown::Window(placed) => placed.below != down,
        Shown::Dim { area } => !on_it(f64::from(area.loc.x)),
        Shown::Cursor { at } => planed.cursor || !on_it(at.x),
        Shown::Software { layer, .. } => planed.overlay || *layer != clamshell_ui::Layer::Overlay(screen),
    })
}

/// A GLES renderer on the GPU's GBM device, its context at high priority: where the GPU preempts (the
/// Thor's Adreno, by its kernel's priority rings), ClamShell's frames go ahead of a game's work rather
/// than queueing behind it. Where the driver doesn't offer it, the context is an ordinary one; Smithay
/// logs the priority granted either way.
#[allow(unsafe_code)]
fn gles(gbm: GbmDevice<DrmDeviceFd>) -> Result<GlesRenderer, Error> {
    // SAFETY: EGL is given a GBM device that stays open as long as the display, which the context and
    // the renderer keep.
    let display = unsafe { EGLDisplay::new(gbm) }.map_err(|e| format!("drm: egl: {e}"))?;
    let context =
        EGLContext::new_with_priority(&display, smithay::backend::egl::context::ContextPriority::High).map_err(|e| format!("drm: egl context: {e}"))?;
    // SAFETY: the context was just made on this thread and only this renderer uses it.
    unsafe { GlesRenderer::new(context) }.map_err(|e| format!("drm: renderer: {e}").into())
}

/// A screen's surface on `crtc` showing `connector` in `mode`, and its buffers: ten bits a channel where
/// the screen takes them, for HDR later, else eight, in a format the renderer draws.
fn presenter(
    drm: &mut DrmDevice,
    gbm: &GbmDevice<DrmDeviceFd>,
    renderer: &GlesRenderer,
    crtc: crtc::Handle,
    mode: smithay::reexports::drm::control::Mode,
    connector: connector::Handle,
) -> Result<Presenter, Error> {
    let surface = drm.create_surface(crtc, mode, &[connector]).map_err(|e| e.to_string())?;
    // A screen turned on or off, or to another refresh, is a modeset, which on the panels' power sequences
    // takes tens to hundreds of ms: it doesn't wait for it, so neither do the other screens' frames and the
    // input. A commit made before it is done is busy and tried again.
    surface.set_nonblocking_modesets(true);
    let allocator = GbmAllocator::new(gbm.clone(), GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT);
    let formats: Vec<_> = renderer.dmabuf_formats().iter().copied().collect();
    Presenter::new(surface, allocator, &[Fourcc::Xrgb2101010, Fourcc::Xrgb8888], &formats)
}

/// The rotation that turns a panel mounted `rotation` the right way up.
fn transform(rotation: Rotation) -> Transform {
    match rotation {
        Rotation::Normal => Transform::Normal,
        Rotation::Clockwise90 => Transform::_90,
    }
}

/// The connector the profile names for `role`, its mode, and a CRTC it can use other than `taken`.
fn choose(drm: &DrmDevice, profile: &DeviceProfile, role: ScreenRole, taken: Option<crtc::Handle>) -> Result<Chosen, Error> {
    let name = profile.screen(role).connector;
    let resources = drm.resource_handles().map_err(|e| format!("drm: {e}"))?;
    let taken: &[crtc::Handle] = match &taken {
        Some(crtc) => std::slice::from_ref(crtc),
        None => &[],
    };
    for &handle in resources.connectors() {
        let Ok(info) = drm.get_connector(handle, false) else {
            continue;
        };
        if connector_name(&info) != name {
            continue;
        }
        if info.state() != connector::State::Connected {
            return Err(format!("drm: {name}, the {role:?} screen, is not connected").into());
        }
        // The mode the kernel set (its command line's video=, or the panel's own), else the preferred one.
        let current = current_crtc(drm, &info, name, taken)
            .and_then(|c| Some((c, drm.get_crtc(c).inspect_err(|error| log::warn!("drm: {name}: its CRTC: {error}")).ok()?.mode()?)));
        let same_size = |mode: smithay::reexports::drm::control::Mode| info.modes().iter().filter(|m| m.size() == mode.size()).copied().collect();
        let millimetres = info.size();
        if let Some((crtc, mode)) = current {
            return Ok(Chosen { connector: handle, mode, modes: same_size(mode), crtc, millimetres });
        }
        let mode = info
            .modes()
            .iter()
            .find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED))
            .or_else(|| info.modes().first())
            .copied()
            .ok_or_else(|| format!("drm: {name} has no modes"))?;
        let crtc = free_crtc(drm, &resources, &info, name, taken)?;
        return Ok(Chosen { connector: handle, mode, modes: same_size(mode), crtc, millimetres });
    }
    Err(format!("drm: no connector {name} for the {role:?} screen").into())
}

/// A connector's name, as the kernel and the device profile give it ("DSI-1", "DP-1").
fn connector_name(info: &connector::Info) -> String {
    format!("{}-{}", info.interface().as_str(), info.interface_id())
}

/// The CRTC connector `info` (named `name`) is on now, unless it is one of `taken`.
fn current_crtc(drm: &DrmDevice, info: &connector::Info, name: &str, taken: &[crtc::Handle]) -> Option<crtc::Handle> {
    info.current_encoder()
        .and_then(|e| drm.get_encoder(e).inspect_err(|error| log::warn!("drm: {name}: its encoder: {error}")).ok()?.crtc())
        .filter(|c| !taken.contains(c))
}

/// The first CRTC connector `info`'s encoders can use that isn't one of `taken`.
fn free_crtc(
    drm: &DrmDevice,
    resources: &smithay::reexports::drm::control::ResourceHandles,
    info: &connector::Info,
    name: &str,
    taken: &[crtc::Handle],
) -> Result<crtc::Handle, Error> {
    info.encoders()
        .iter()
        .filter_map(|&e| drm.get_encoder(e).inspect_err(|error| log::warn!("drm: {name}: an encoder: {error}")).ok())
        .flat_map(|e| resources.filter_crtcs(e.possible_crtcs()))
        .find(|c| !taken.contains(c))
        .ok_or_else(|| format!("drm: no CRTC for {name}").into())
}

/// The frame queued on screen `index` is shown: its time is the presentation feedback, and the clients
/// shown there get their frame callbacks.
fn flipped(drawing: &mut Drawing, server: &mut Server, index: usize, metadata: Option<&DrmEventMetadata>) {
    let Some(screen) = drawing.screens.get_mut(index) else {
        return;
    };
    let submitted = screen.surface.flipped();
    if screen.surface.shows_composed() && screen.ui.as_ref().is_some_and(|ui| ui.refused) {
        log::info!("ui scanout: the {:?} screen's own buffers, refused, dropped", screen.role);
        screen.ui = None;
    }
    let (time, hw_clock): (Time<Monotonic>, bool) = match metadata.map(|m| m.time) {
        Some(DrmEventTime::Monotonic(at)) => (at.into(), true),
        _ => (server.clock.now(), false),
    };
    let down = screen.down();
    log::debug!(
        "drm flip timing: screen={} composed={} hardware={} monotonic_us={}",
        screen.name(),
        screen.surface.shows_composed(),
        hw_clock,
        Duration::from(time).as_micros()
    );
    screen.hw_clock = hw_clock;
    if hw_clock {
        let now = Instant::now();
        let age = Duration::from(server.clock.now()).saturating_sub(Duration::from(time));
        let actual = now.checked_sub(age).unwrap_or(now);
        if screen.schedule.presented(actual, screen.interval) {
            log::debug!("drm schedule: screen={} missed target; full-refresh budget restored", screen.name());
        }
    }
    screen.flipped = Some(time);
    if submitted {
        // (A screen that doesn't pace queued no elements' states nor feedback: see `present`.)
        server.frame_shown(&screen.queued, Some(down));
        server.present_flip(&mut screen.feedback, time, hw_clock, screen.interval, metadata.map_or(0, |m| u64::from(m.sequence)));
    }
    if screen.paces {
        screen.held = server.frame_callbacks(screen.paced, screen.interval, Instant::now());
    }
}

/// Composes each screen that is free and composed for (see [`composes`]) and shows it if it changed;
/// nothing changed means no frame. A screen waiting for its flip is composed at the flip, with whatever
/// came meanwhile, and the other screen doesn't wait for it. Clients that committed without a visible
/// change get their frame callbacks, at most once a refresh, so that an idle screen never spins. Returns
/// when those are next due.
fn step(
    drawing: &mut Drawing,
    server: &mut Server,
    on_capture: &mut impl FnMut(Result<clamshell_state::ScreenshotPixels, String>),
    now: Instant,
) -> Option<Instant> {
    if drawing.away {
        // The clients' work goes on, their frames held back; the screens wait for the seat (see the
        // session's events).
        server.frame();
        server.import_dmabufs(&mut drawing.renderer);
        if std::mem::take(&mut server.screenshot_requested) {
            on_capture(Err("the screens are another session's".into()));
        }
        return None;
    }
    for screen in &mut drawing.screens {
        if !screen.timing.available() {
            screen.schedule.reset();
        }
        if let Some(sample) = screen.timing.sample() {
            if screen.timing.available() {
                screen.schedule.observe(sample.ready);
            }
            log::debug!("drm frame timing: screen={} cpu_us={} ready_us={}", screen.name(), sample.cpu.as_micros(), sample.ready.as_micros());
        }
    }
    pacing_decide(drawing);
    outputs(drawing, server);
    // The commits of a screen's windows timed for no later than its next frame go ahead before it is
    // composed; the loop wakes a refresh of that screen before the next one held is due, to compose it in
    // time, or, within a refresh of it already, at the next refresh, when the frame shown then is composed
    // (not at once again). Each screen by its own refresh, which the two needn't share.
    let clock = server.clock.now();
    let mut timed = None;
    for screen in drawing.screens.iter().filter(|screen| screen.paces) {
        let next = screen.next_shown(clock);
        let held = server.release_timed_commits(next, screen.paced);
        timed = earlier(timed, held.map(|at| timed_wake(now, Duration::from(clock), Duration::from(next), Duration::from(at), screen.interval)));
    }
    // The frame's own work (the X11 windows' changes to the state) and the buffers' imports, which their
    // clients wait for, every turn.
    server.frame();
    server.sync_pointer_capture(|_| Ok::<(), std::convert::Infallible>(()));
    server.import_dmabufs(&mut drawing.renderer);
    // What goes on the screens' overlay and cursor planes, which the scene then leaves out (see
    // `plane_layers`). A screen showing only ClamShell shows its own buffers, and isn't composed for (see
    // `ui_scanout`); one showing one window alone may show the window's (see `window_scanout`), or draw it
    // straight onto itself.
    record_overlays(server);
    let before = server.core.state_revision();
    let ui_changed = render::record_ui(server);
    let reported = before != server.core.state_revision();
    headroom(drawing, server);
    layers_decide(drawing, server);
    shows_decide(drawing, server);
    // Each screen composes for what changed on its part of the scene: the cursor's changes not while the
    // cursor is on a plane of its own, and whatever goes on or off its planes since it last composed.
    let changes = drawing.visuals.observe(server);
    for screen in &mut drawing.screens {
        let part = screen.scene();
        let planed = screen.planed();
        let changed = |parts: [bool; 2]| parts.get(part).copied().unwrap_or(true);
        // (Its overlay's changes not while the overlay is on a plane of its own.)
        let ui = render::LAYERS
            .into_iter()
            .zip(ui_changed)
            .any(|(layer, changed)| changed && render::part(layer) == part && !(planed.overlay && matches!(layer, clamshell_ui::Layer::Overlay(_))));
        if changed(changes.parts) || ui || (changed(changes.cursor) && !planed.cursor) || planed != screen.composed_planed {
            screen.needs_compose = true;
        }
    }
    // Each screen composes on its own: when it is free (not waiting for a flip, which composes it with
    // what came meanwhile), unless it shows its own buffers or a window's; for a screenshot, all of them.
    let capture = std::mem::take(&mut server.screenshot_requested);
    let mut draw_due = None;
    for index in 0..drawing.screens.len() {
        // A failure is warned of at the first, and while it goes on, at debug: it would be every turn.
        match compose(drawing, server, index, capture) {
            Ok(wake) => {
                draw_due = earlier(draw_due, wake);
                if let Some(screen) = drawing.screens.get_mut(index) {
                    screen.compose_failing = false;
                }
            }
            Err(error) => match drawing.screens.get_mut(index) {
                Some(screen) if !screen.compose_failing => {
                    screen.compose_failing = true;
                    log::warn!("drm: drawing: {error}");
                }
                _ => log::debug!("drm: drawing: {error}"),
            },
        }
    }
    if let Some(histogram) = drawing.pipeline.take_histogram(&mut drawing.renderer, server) {
        server.report_histogram(histogram);
    }
    // A screenshot is drawn now and read once the GPU is done, at a later turn: reading it at once would
    // wait for the GPU here.
    if capture && let Err(error) = drawing.pipeline.capture(&mut drawing.renderer, server.screens.size) {
        on_capture(Err(error));
    }
    if let Some(captured) = drawing.pipeline.captured(&mut drawing.renderer, false) {
        on_capture(captured);
    }
    let composed = server.pacing.commits;
    // Buffers not used for a while are dropped (see `crate::hold`), and the loop wakes when the next would be.
    let mut trims = crate::hold::Trims::default();
    drawing.pipeline.trim(now, &mut trims);
    for frame in &mut drawing.frames {
        frame.trim(now, &mut trims);
    }
    for screen in &mut drawing.screens {
        screen.surface.trim(now, &mut trims);
        if let Some(layers) = &mut screen.layers {
            layers.trim(now, &mut trims);
        }
    }
    let mut due: Option<Instant> = earlier(earlier(earlier(timed, draw_due), trims.finish()), drawing.pipeline.capture_due(now));
    // (The histogram's next sample, and its readback, while a curve's edit screen plots it: the picture
    // may not change meanwhile.)
    due = earlier(due, drawing.pipeline.histogram_due(server, now));
    for screen in &mut drawing.screens {
        if screen.surface.flip_due().is_some_and(|lost| now >= lost) {
            log::warn!("drm: {} screen: no flip {} ms after its frame: drawn again", screen.name(), crate::presenter::FLIP_LOST.as_millis());
            screen.reset_buffers();
            screen.dirty = true;
        }
        due = earlier(due, screen.surface.flip_due());
    }
    for index in 0..drawing.screens.len() {
        let Some(screen) = drawing.screens.get_mut(index) else {
            continue;
        };
        // A frame waits for its flip: a move of the cursor alone goes at once.
        if screen.surface.in_flight()
            && screen.layers_dirty
            && let Some(layers) = &mut screen.layers
            && layers.move_now(screen.surface.surface())
        {
            screen.layers_dirty = false;
        }
        let turn = screen_turn(Timing::of(screen, server.pacing.commits), now);
        if turn.send_held {
            screen.held = server.frame_callbacks(screen.paced, screen.interval, now);
            due = earlier(due, screen.held);
        }
        due = earlier(due, turn.wake);
        // A commit that failed wakes the loop for the next try (see `failed`).
        match turn.does {
            Does::Frame => due = earlier(due, present(drawing, server, index)),
            Does::Own => due = earlier(due, present_ui(screen, server, &mut drawing.pipeline, &drawing.cursor)),
            Does::Window => due = earlier(due, present_window(screen, server, &mut drawing.pipeline, &drawing.cursor)),
            // Only the overlay or the cursor changed: the frame shown, committed again with them.
            Does::Layers => due = earlier(due, present_layers(screen, server, &mut drawing.pipeline, &drawing.cursor)),
            Does::Answer => {
                screen.answered = server.pacing.commits;
                screen.next_callbacks = Some(now + screen.interval);
                screen.held = server.frame_callbacks(screen.paced, screen.interval, now);
                // A callback held back here is due later too (a FIFO client's empty commit, under a cap).
                due = earlier(due, screen.held);
            }
            Does::Nothing => {}
        }
    }
    drawing.pipeline.let_go();
    after_compose(earlier(due, reported.then_some(now)), composed, server.pacing.commits, now)
}

/// The top screen's colour in the headroom mode (`docs/picture.md`, "The headroom mode"), as the brightness
/// thread last reported its backlight (`State::headroom`): clients are told the most room the mode gives
/// ([`ColourDescription::with_headroom`] of its cap), and the screen is drawn at `user / set` of
/// its panel's light, with its curves and HDR surfaces within that, composed meanwhile (see
/// [`Screen::scaled`]). A change composes the screen whole.
fn headroom(drawing: &mut Drawing, server: &mut Server) {
    let [panel, second] = drawing.colours;
    let report = server.core.state().headroom();
    let scale = report.map_or(1.0, |report| report.scale());
    let (told, drawn) = headroom_colours(panel, report);
    server.colour.drawn_headroom = Some(drawn.headroom());
    server.describe_screens([told, second]);
    match drawing.pipeline.set_outputs(&mut drawing.renderer, [drawn, second]) {
        Ok(false) => {}
        Ok(true) => {
            for screen in drawing.screens.iter_mut().filter(|screen| !screen.down()) {
                screen.needs_compose = true;
            }
        }
        // (A new program only for a new kind of encoding, which this never is.)
        Err(error) => log::warn!("drm: the top screen's encoding at {scale:.2} of its panel's light: {error}"),
    }
    for screen in &mut drawing.screens {
        screen.scaled = !screen.down() && drawn != panel;
    }
}

/// The top panel's description told to clients and the one it is drawn with, from the brightness thread's
/// report (none: the panel's own): told with the most room the mode gives, whatever the brightness now (a
/// player reads it once, as it starts, and a brightness changed later would leave it tone-mapping to the
/// room there was), drawn at `user / set` of its light, an HDR surface compressed into the room there is.
fn headroom_colours(panel: ColourDescription, report: Option<clamshell_state::levels::Headroom>) -> (ColourDescription, ColourDescription) {
    let (scale, room) = report.map_or((1.0, 1.0), |report| (report.scale(), report.room()));
    let told = if room > 1.0 { panel.with_headroom(room) } else { panel };
    let drawn = if scale > 1.0 { panel.with_headroom(scale) } else { panel };
    (told, drawn)
}

/// Turns each screen off or on, as the state last asked of its panel, and the top panel to the refresh
/// (see [`panel_hz`]); and tells clients the refresh of the screen pacing the top screen's windows.
fn outputs(drawing: &mut Drawing, server: &mut Server) {
    let mirror_hz = drawing.screens.iter().find(|screen| screen.external.is_some() && !screen.down()).map(|screen| screen.surface.pending_mode().vrefresh());
    for screen in &mut drawing.screens {
        let wanted = server.screens.on.get(screen.scene()).copied().unwrap_or(true);
        if let Some(power) = switched(Power { on: screen.on, dirty: screen.dirty }, wanted) {
            if wanted {
                log::info!("drm: {} screen on", screen.name());
                Power { on: screen.on, dirty: screen.dirty } = power;
                // The next frame turns it back on.
                screen.reset_buffers();
            } else {
                // Off only once the screen is: a failure leaves it on, and it is tried again next turn
                // rather than left lit with nothing composed on it.
                match screen.surface.surface().clear() {
                    Ok(()) => {
                        log::info!("drm: {} screen off", screen.name());
                        Power { on: screen.on, dirty: screen.dirty } = power;
                        screen.off_failing = false;
                        screen.surface.off();
                        screen.feedback.discard();
                        if let Some(layers) = &mut screen.layers {
                            layers.screen_off();
                        }
                    }
                    Err(error) if !screen.off_failing => {
                        screen.off_failing = true;
                        log::warn!("drm: turning the {} screen off: {error}: trying again", screen.name());
                    }
                    Err(error) => log::debug!("drm: turning the {} screen off: {error}", screen.name()),
                }
            }
        }
        if screen.role != ScreenRole::Top || screen.external.is_some() {
            continue;
        }
        let hz = panel_hz(server.screens.refresh_wanted, mirror_hz, screen.modes.iter().map(|m| m.vrefresh()));
        if hz != screen.refresh {
            screen.refresh = hz;
            let mode = *mode_for(&screen.modes, &screen.start_mode, |m| m.vrefresh(), hz);
            if hz != 0 && mode.vrefresh() != hz {
                log::info!("drm: top screen: no mode at {hz} Hz, the nearest at {} Hz", mode.vrefresh());
            }
            if mode != screen.surface.pending_mode() {
                log::info!("drm: top screen at {} Hz", mode.vrefresh());
                let rendering = screen.surface.rendering();
                match screen.surface.use_mode(mode) {
                    Ok(()) => {
                        if rendering {
                            screen.feedback.discard();
                        }
                        screen.schedule.reset();
                        screen.timing.cancel();
                        screen.hw_clock = false;
                        screen.flipped = None;
                        screen.needs_compose = true;
                        screen.interval = period(&mode);
                        screen.dirty = true;
                    }
                    Err(error) => log::warn!("drm: top screen at {} Hz: {error}", mode.vrefresh()),
                }
            }
        }
    }
    tell_refresh(drawing, server);
}

/// Composes screen `index`'s part of the scene if the screen paces it and composes now (see
/// [`composes`]), or for a screenshot (`capture`), marking each screen showing it changed if its picture
/// did.
fn compose(drawing: &mut Drawing, server: &mut Server, index: usize, capture: bool) -> Result<Option<Instant>, Error> {
    let Drawing { renderer, pipeline, screens, frames, cursor, elements, states, .. } = drawing;
    let Some(screen) = screens.get_mut(index) else { return Ok(None) };
    let shows_own = matches!(screen.shows, Shows::Own | Shows::Window(_));
    // (A screen following another's pace shows the scene that one composes.)
    if !screen.paces || !composes(screen.on, screen.surface.in_flight() || screen.surface.rendering(), shows_own, capture) {
        if shows_own || !screen.on {
            screen.schedule.cancel();
        }
        return Ok(None);
    }
    if !capture && !screen.needs_compose {
        return Ok(None);
    }
    let started = Instant::now();
    if let Some(wake) = screen.composition_due(server.clock.now(), started, capture) {
        return Ok(Some(wake));
    }
    let down = screen.down();
    let skip = match screen.shows {
        Shows::Window(id) => Some(id),
        _ => None,
    };
    let straight = matches!(screen.shows, Shows::Straight(_));
    let Some(states) = states.get_mut(screen.scene()) else { return Ok(None) };
    screen.composed_planed = screen.planed();
    render::elements(server, frames, cursor, renderer, elements, down, skip, screen.planed())?;
    let changed = pipeline.compose(server, renderer, down, elements, states, straight)?;
    if !changed {
        screen.schedule.cancel();
    }
    for screen in screens.iter_mut().filter(|screen| screen.down() == down) {
        screen.needs_compose = false;
    }
    if changed {
        for screen in screens.iter_mut().filter(|screen| screen.down() == down) {
            screen.timing.begin(started);
            screen.dirty = true;
        }
    }
    Ok(None)
}

/// Whether a screen composes this turn: on, not waiting for a flip, and not showing its own buffers or a
/// window's; or for a screenshot, whatever it shows.
fn composes(on: bool, pending: bool, shows_own: bool, capture: bool) -> bool {
    capture || (on && !pending && !shows_own)
}

#[cfg(test)]
mod tests {
    /// A screen shows its own buffers while it can, else the window alone on it from the window's buffer
    /// while that can be (not for a screenshot, nor while off), else drawn straight, else composed.
    #[test]
    fn a_screen_shows_its_own_buffers_a_lone_windows_or_a_frame_composed() {
        use super::{Facts, Shows, shows};
        let none = Facts { on: true, own: false, lone: None, buffer: None, screenshot: false, mirroring: false, scaled: false };
        let lone = Facts { lone: Some(7), buffer: Some(Ok(())), ..none };
        assert_eq!(shows(none), Shows::Composed);
        assert_eq!(shows(Facts { own: true, ..none }), Shows::Own);
        assert_eq!(shows(Facts { own: true, screenshot: true, ..none }), Shows::Own, "a screenshot composes it anyway");
        assert_eq!(shows(lone), Shows::Window(7));
        assert_eq!(shows(Facts { buffer: Some(Err("refused")), ..lone }), Shows::Straight(7));
        assert_eq!(shows(Facts { buffer: None, ..lone }), Shows::Straight(7), "a screen without window scanout");
        assert_eq!(shows(Facts { on: false, ..lone }), Shows::Straight(7));
        assert_eq!(shows(Facts { screenshot: true, ..lone }), Shows::Composed, "the scene, for the screenshot");
    }

    /// While an external display mirrors the top screen, the panel's own buffers and a window's buffer are
    /// off: the scene is composed every frame, which the external display shows too; and off again after.
    #[test]
    fn a_mirrored_screen_and_its_mirror_compose_whatever_is_on_them() {
        use super::{Facts, Shows, shows};
        let none = Facts { on: true, own: false, lone: None, buffer: None, screenshot: false, mirroring: true, scaled: false };
        assert_eq!(shows(Facts { own: true, ..none }), Shows::Composed, "not its own buffers");
        assert_eq!(shows(Facts { lone: Some(7), buffer: Some(Ok(())), ..none }), Shows::Composed, "nor a window's, nor drawn straight");
        assert_eq!(shows(Facts { lone: Some(7), buffer: Some(Ok(())), mirroring: false, ..none }), Shows::Window(7), "unplugged: back");
        assert_eq!(shows(Facts { own: true, mirroring: false, ..none }), Shows::Own);
    }

    /// While the top screen's light is scaled (the headroom mode), it is composed, a lone window drawn
    /// straight: neither its own buffers' CRTC colour nor a window's plane LUT is scaled with it. Back at
    /// its panel's light, both are back.
    #[test]
    fn a_screen_whose_light_is_scaled_composes() {
        use super::{Facts, Shows, shows};
        let none = Facts { on: true, own: false, lone: None, buffer: None, screenshot: false, mirroring: false, scaled: true };
        assert_eq!(shows(Facts { own: true, ..none }), Shows::Composed, "not its own buffers");
        assert_eq!(shows(Facts { lone: Some(7), buffer: Some(Ok(())), ..none }), Shows::Straight(7), "a window drawn straight, not scanned out");
        assert_eq!(shows(Facts { lone: Some(7), buffer: Some(Ok(())), scaled: false, ..none }), Shows::Window(7));
        assert_eq!(shows(Facts { own: true, scaled: false, ..none }), Shows::Own);
    }

    /// The top panel as told to clients and as drawn, from the brightness thread's report: told the most
    /// room the mode gives (white at 203 nits, the peak the cap times it) whatever the brightness and
    /// whether or not the mode is on, drawn at `user / set` of its light; with no report, or the mode off
    /// by its tuning, as the profile has it.
    #[test]
    fn the_top_panel_is_told_the_modes_room_and_drawn_at_its_scale() {
        use clamshell_state::levels::Headroom;
        let panel = ColourDescription::from(clamshell_device::DeviceProfile::thor().top.colour);
        assert_eq!(super::headroom_colours(panel, None), (panel, panel));
        let off = Headroom { user: 1024, set: 1024, available: 4096, room: 400 };
        let (told, drawn) = super::headroom_colours(panel, Some(off));
        assert_eq!((told.luminances().max, told.luminances().reference), (812, 203));
        assert_eq!(drawn, panel, "off: drawn as the panel");
        let ramping = Headroom { set: 2048, ..off };
        let (told, drawn) = super::headroom_colours(panel, Some(ramping));
        assert_eq!(told.luminances().max, 812, "told the mode's room throughout");
        assert_eq!((drawn.luminances().max, drawn.luminances().reference), (406, 203));
        assert_eq!(crate::colour::render::encode_uniform(drawn), [2.0, 255.0], "half the panel's light, dithered");
        let on = Headroom { set: 4096, ..off };
        assert_eq!(super::headroom_colours(panel, Some(on)).1.headroom(), 4.0);
        // At the top brightness the mode has no room now, but clients are still told its most: a player
        // started then tone-maps for the room a lower brightness gives later.
        let no_room = Headroom { user: 4096, set: 4096, available: 4096, room: 400 };
        let (told, drawn) = super::headroom_colours(panel, Some(no_room));
        assert_eq!((told.luminances().max, drawn), (812, panel));
        let tuned_off = Headroom { room: 100, ..no_room };
        assert_eq!(super::headroom_colours(panel, Some(tuned_off)), (panel, panel));
    }

    /// Leaving its own buffers clears their colour and composes; going to them commits them whole; leaving
    /// a window's buffer clears its colour and draws the scenes whole, which left the window out.
    #[test]
    fn a_change_of_what_a_screen_shows_takes_what_it_left_and_where_it_goes() {
        use super::{Change, Shows, change};
        assert_eq!(change(Shows::Own, Shows::Own), Change::default());
        assert_eq!(change(Shows::Composed, Shows::Own), Change { reset_own: true, ..Change::default() });
        assert_eq!(change(Shows::Own, Shows::Composed), Change { clear_own: true, dirty: true, ..Change::default() });
        assert_eq!(change(Shows::Own, Shows::Window(7)), Change { clear_own: true, dirty: true, ..Change::default() });
        assert_eq!(change(Shows::Window(7), Shows::Straight(7)), Change { clear_window: true, redraw: true, dirty: true, ..Change::default() });
        assert_eq!(change(Shows::Window(7), Shows::Own), Change { clear_window: true, redraw: true, dirty: true, reset_own: true, ..Change::default() });
        assert_eq!(change(Shows::Window(7), Shows::Window(8)), Change { dirty: true, ..Change::default() }, "another window's buffer");
        assert_eq!(change(Shows::Straight(7), Shows::Composed), Change::default(), "composing sees to that itself");
    }

    /// A failed commit's remedy: away waits, busy or failing tries again, a refusal with the planes showing
    /// turns them off, and one without them refuses what the primary plane showed if the screen can
    /// compose instead.
    #[test]
    fn a_failed_commit_is_remedied_by_what_failed_and_what_it_showed() {
        use super::{Remedy, remedy};
        use crate::presenter::CommitError::*;
        let refused = || Refused(String::new());
        assert_eq!(remedy(true, true, &Away), Remedy::Wait);
        assert_eq!(remedy(true, true, &Busy(String::new())), Remedy::Retry);
        assert_eq!(remedy(true, false, &Failed(String::new())), Remedy::Retry);
        assert_eq!(remedy(false, true, &refused()), Remedy::PlanesOff);
        assert_eq!(remedy(true, true, &refused()), Remedy::PlanesOff, "the planes first, being what is tried");
        assert_eq!(remedy(true, false, &refused()), Remedy::Refuse);
        assert_eq!(remedy(false, false, &refused()), Remedy::Retry, "composed, with nothing else to show");
    }

    /// A commit of the screen's own buffer or a window's can be refused, the screen composing instead; a
    /// frame composed, or the frame shown committed again, has nothing else to show.
    #[test]
    fn only_a_commit_of_a_buffer_not_composed_is_refusable() {
        use super::Commit;
        assert!(Commit::Own { drew: true }.refusable());
        assert!(Commit::Own { drew: false }.refusable());
        assert!(Commit::Window { id: 7 }.refusable());
        assert!(!Commit::Composed.refusable());
        assert!(!Commit::Again.refusable());
    }

    /// A commit of anything but the frame composed takes the flip a composition was planned for, whose
    /// plan is then made again (see `Schedule::superseded`): a cursor's move while a composition waits.
    #[test]
    fn a_commit_of_anything_but_the_composed_frame_supersedes_the_composition_planned() {
        use super::Commit;
        assert!(Commit::Again.supersedes_plan());
        assert!(Commit::Own { drew: false }.supersedes_plan());
        assert!(Commit::Window { id: 7 }.supersedes_plan());
        assert!(!Commit::Composed.supersedes_plan());
    }

    use super::{Does, Timing, Turn, screen_turn, timed_wake};
    use std::time::{Duration, Instant};

    #[test]
    fn the_mode_nearest_the_rate_asked_for() {
        let rates = [60, 90, 120];
        assert_eq!(super::nearest(&rates, |r| *r, 120), Some(&120));
        assert_eq!(super::nearest(&rates, |r| *r, 100), Some(&90), "the nearer");
        assert_eq!(super::nearest(&rates, |r| *r, 75), Some(&60), "as near as 90: the first");
        assert_eq!(super::nearest(&[] as &[u32], |r| *r, 60), None);
    }

    const IDLE: Timing = Timing {
        in_flight: false,
        rendering: false,
        composing: false,
        shows: super::Shows::Composed,
        dirty: false,
        layers_dirty: false,
        on: true,
        paces: true,
        held: None,
        answered: true,
        next_callbacks: None,
    };

    #[test]
    fn a_queued_frame_waits_for_its_flip_without_turning_the_loop() {
        let now = Instant::now();
        let held = Timing { in_flight: true, held: Some(now), dirty: true, answered: false, ..IDLE };
        assert_eq!(screen_turn(held, now), Turn::default(), "no callbacks, no frame, no wake: the flip sends them");
    }

    #[test]
    fn held_callbacks_go_once_due_and_wake_the_loop_until_then() {
        let now = Instant::now();
        let later = now + Duration::from_millis(5);
        assert_eq!(screen_turn(Timing { held: Some(now), ..IDLE }, now), Turn { send_held: true, ..Turn::default() });
        assert_eq!(screen_turn(Timing { held: Some(later), ..IDLE }, now), Turn { wake: Some(later), ..Turn::default() });
    }

    #[test]
    fn a_changed_screen_shows_a_frame_if_on_and_an_idle_one_answers_at_most_once_a_refresh() {
        let now = Instant::now();
        let next = now + Duration::from_millis(8);
        assert_eq!(screen_turn(Timing { dirty: true, answered: false, ..IDLE }, now), Turn { does: Does::Frame, ..Turn::default() });
        assert_eq!(
            screen_turn(Timing { dirty: true, on: false, answered: false, ..IDLE }, now),
            Turn { does: Does::Answer, ..Turn::default() },
            "off: answered"
        );
        assert_eq!(screen_turn(Timing { answered: false, next_callbacks: Some(next), ..IDLE }, now), Turn { wake: Some(next), ..Turn::default() });
        assert_eq!(screen_turn(Timing { answered: false, next_callbacks: Some(now), ..IDLE }, now), Turn { does: Does::Answer, ..Turn::default() });
        assert_eq!(screen_turn(IDLE, now), Turn::default(), "nothing to answer");
    }

    /// A panel following an external display's pace shows each frame composed once it is free, and never
    /// sends frame callbacks: the external display's flips do.
    #[test]
    fn a_screen_that_doesnt_pace_only_shows_frames() {
        let now = Instant::now();
        let follows = Timing { paces: false, held: Some(now), answered: false, next_callbacks: Some(now), ..IDLE };
        assert_eq!(screen_turn(follows, now), Turn::default(), "no callbacks, held or answered, and no wake");
        assert_eq!(screen_turn(Timing { dirty: true, ..follows }, now), Turn { does: Does::Frame, ..Turn::default() });
        assert_eq!(screen_turn(Timing { dirty: true, on: false, ..follows }, now), Turn::default(), "off: nothing");
        assert_eq!(screen_turn(Timing { dirty: true, in_flight: true, ..follows }, now), Turn::default(), "at its flip");
    }

    /// What a screen commits: a frame drawing once the GPU is done with it, its own buffers whenever it is
    /// free, the window's buffer or a frame composed when its part changed, and a change of its planes
    /// alone whenever it is free, even while its composition waits for its deadline.
    #[test]
    fn a_screen_commits_what_it_shows_and_its_planes_whenever_free() {
        use super::Shows;
        let now = Instant::now();
        let changed = Timing { dirty: true, answered: false, ..IDLE };
        assert_eq!(screen_turn(Timing { rendering: true, ..IDLE }, now).does, Does::Frame, "the drawing, once the GPU is done");
        assert_eq!(screen_turn(Timing { shows: Shows::Own, ..IDLE }, now).does, Does::Own);
        assert_eq!(screen_turn(Timing { shows: Shows::Own, in_flight: true, ..IDLE }, now).does, Does::Nothing, "at its flip");
        assert_eq!(screen_turn(Timing { shows: Shows::Window(7), ..changed }, now).does, Does::Window);
        assert_eq!(screen_turn(Timing { shows: Shows::Straight(7), ..changed }, now).does, Does::Frame);
        let waiting = Timing { layers_dirty: true, composing: true, ..changed };
        assert_eq!(screen_turn(waiting, now).does, Does::Nothing, "the composition waiting for its deadline carries them");
        assert_eq!(screen_turn(Timing { layers_dirty: true, ..IDLE }, now).does, Does::Layers, "else at once");
        assert_eq!(screen_turn(Timing { in_flight: true, ..waiting }, now).does, Does::Nothing, "at its flip");
    }

    /// Held callbacks due later and commits answered later still: the loop wakes for the earlier.
    #[test]
    fn a_screen_wakes_the_loop_for_the_earlier_of_its_held_callbacks_and_its_next_answer() {
        let now = Instant::now();
        let (soon, later) = (now + Duration::from_millis(3), now + Duration::from_millis(8));
        let idle = Timing { answered: false, ..IDLE };
        assert_eq!(screen_turn(Timing { held: Some(soon), next_callbacks: Some(later), ..idle }, now), Turn { wake: Some(soon), ..Turn::default() });
        assert_eq!(screen_turn(Timing { held: Some(later), next_callbacks: Some(soon), ..idle }, now), Turn { wake: Some(soon), ..Turn::default() });
    }

    #[test]
    fn the_earlier_of_two_times_is_either_present() {
        let now = Instant::now();
        let later = now + Duration::from_millis(5);
        assert_eq!(super::earlier(Some(now), Some(later)), Some(now));
        assert_eq!(super::earlier(Some(later), Some(now)), Some(now));
        assert_eq!(super::earlier(None, Some(later)), Some(later));
        assert_eq!(super::earlier(Some(later), None), Some(later));
        assert_eq!(super::earlier(None, None), None);
    }

    #[test]
    fn a_timed_commit_wakes_the_loop_a_refresh_before_it_or_at_the_next_frame() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        // The clock at 100 ms, the next frame at 108, a refresh of 8 ms.
        assert_eq!(timed_wake(now, ms(100), ms(108), ms(130), ms(8)), now + ms(22), "a refresh before it");
        assert_eq!(timed_wake(now, ms(100), ms(108), ms(110), ms(8)), now + ms(2), "a refresh before it, soon");
        assert_eq!(timed_wake(now, ms(100), ms(108), ms(105), ms(8)), now + ms(8), "within a refresh of it: the next frame, not now");
    }

    #[test]
    fn a_device_is_named_by_its_ids_and_its_name_with_underscores() {
        use super::names_ids;
        assert!(names_ids("0:0:top_touchscreen", 0, 0, "top touchscreen"));
        assert!(names_ids("1575:3:QEMU_Virtio_Tablet", 1575, 3, "QEMU Virtio Tablet"));
        assert!(!names_ids("1575:3:QEMU_Virtio_Tablet", 1575, 4, "QEMU Virtio Tablet"), "another product");
        assert!(!names_ids("0:0:top_touchscreen", 0, 0, "top touchscreens"));
        assert!(!names_ids("0:0:top touchscreen", 0, 0, "top_touchscreen"), "an underscore in the name stays one");
        assert!(!names_ids("nonsense", 0, 0, ""));
    }

    use super::*;

    #[test]
    fn commits_let_through_after_composing_are_composed_at_once() {
        let now = Instant::now();
        let later = Some(now + Duration::from_millis(8));
        assert_eq!(after_compose(later, 5, 5, now), later, "none: as the screens say");
        assert_eq!(after_compose(None, 5, 5, now), None);
        assert_eq!(after_compose(later, 5, 6, now), Some(now), "one let through: now");
        assert_eq!(after_compose(None, 5, 6, now), Some(now));
    }

    #[test]
    fn a_screen_composes_when_free_and_composed_or_for_a_screenshot() {
        assert!(composes(true, false, false, false), "on and free");
        assert!(!composes(true, true, false, false), "a frame queued: at its flip");
        assert!(!composes(false, false, false, false), "off");
        assert!(!composes(true, false, true, false), "showing its own buffers or a window's");
        assert!(composes(true, true, true, true), "a screenshot: whatever it shows");
        assert!(composes(false, false, false, true));
    }

    #[test]
    fn a_screen_turned_on_is_drawn_whole() {
        let off = Power { on: false, dirty: false };
        assert_eq!(switched(off, true), Some(Power { on: true, dirty: true }), "on: drawn whole");
        let on = Power { on: true, dirty: true };
        assert_eq!(switched(on, false), Some(Power { on: false, dirty: true }));
        assert_eq!(switched(on, true), None, "unchanged");
        assert_eq!(switched(off, false), None);
    }

    #[test]
    fn the_mode_for_a_refresh_is_the_nearest_or_the_screens_own() {
        let (modes, start) = ([60, 90, 120], 120);
        assert_eq!(mode_for(&modes, &start, |r| *r, 0), &120, "0: the screen's own");
        assert_eq!(mode_for(&modes, &start, |r| *r, 60), &60);
        assert_eq!(mode_for(&modes, &start, |r| *r, 50), &60, "the nearest");
        assert_eq!(mode_for(&modes, &start, |r| *r, 100), &90);
        assert_eq!(mode_for(&[], &start, |r| *r, 60), &120, "none of its size: its own");
    }

    #[test]
    fn an_input_device_is_on_the_screen_the_profile_names_it_on() {
        let thor = DeviceProfile::thor().touchscreens;
        let named = |identifier: &'static str| move |n: &str| n == identifier;
        assert_eq!(screen_of(thor, true, named("0:0:top_touchscreen")), ScreenRole::Top);
        assert_eq!(screen_of(thor, true, named("0:0:bottom_touchscreen")), ScreenRole::Bottom);
        assert_eq!(screen_of(thor, true, named("1:2:a_stray_touchscreen")), ScreenRole::Top, "unnamed, no catch-all: the top screen");
        let catch_all = [Touchscreen { selector: TouchSelector::All, screen: ScreenRole::Bottom }];
        assert_eq!(screen_of(&catch_all, true, named("1:2:a_touchscreen")), ScreenRole::Bottom, "a touchscreen: the catch-all's");
        assert_eq!(screen_of(&catch_all, false, named("1:2:a_tablet")), ScreenRole::Top, "a tablet nobody named: the top screen");
        let both = [Touchscreen { selector: TouchSelector::Named("1:2:pen"), screen: ScreenRole::Top }, catch_all[0]];
        assert_eq!(screen_of(&both, true, named("1:2:pen")), ScreenRole::Top, "named before the catch-all");
        assert_eq!(screen_of(&[], true, named("0:0:x")), ScreenRole::Top);
    }

    #[test]
    fn the_bottom_screens_area_is_right_of_the_top_screens() {
        let (top, bottom) = (Size::from((1920, 1080)), Size::from((1240, 1080)));
        assert_eq!(area(ScreenRole::Top, top, bottom), Rectangle::from_size(Size::from((1920.0, 1080.0))));
        assert_eq!(area(ScreenRole::Bottom, top, bottom), Rectangle::new((1920.0, 0.0).into(), Size::from((1240.0, 1080.0))));
    }

    /// A mode's refresh to the nanosecond, from its clock and totals, not the kernel's whole hertz: CEA's
    /// 1080p at 59.94 Hz and at 60, interlaced, scanned twice.
    #[test]
    fn a_modes_period_and_refresh_come_from_its_clock_not_its_whole_hertz() {
        let p1080 = ModeTiming { clock: 148_352, htotal: 2200, vtotal: 1125, interlaced: false, doublescan: false, vscan: 0 };
        assert_eq!(p1080.period(), Some(Duration::from_nanos(16_683_293)), "59.94 Hz, not 16 667 us");
        assert_eq!(p1080.millihertz(), Some(59_940));
        let p60 = ModeTiming { clock: 148_500, ..p1080 };
        assert_eq!(p60.period(), Some(Duration::from_nanos(16_666_666)));
        assert_eq!(p60.millihertz(), Some(60_000));
        assert_eq!(ModeTiming { interlaced: true, ..p60 }.millihertz(), Some(120_000), "a field each half");
        assert_eq!(ModeTiming { doublescan: true, ..p60 }.millihertz(), Some(30_000));
        assert_eq!(ModeTiming { vscan: 2, ..p60 }.millihertz(), Some(30_000));
        assert_eq!(ModeTiming { vscan: 1, ..p60 }.millihertz(), Some(60_000), "once");
        assert_eq!(ModeTiming { clock: 0, ..p60 }.period(), None);
        assert_eq!(ModeTiming { vtotal: 0, ..p60 }.millihertz(), None);
    }

    #[test]
    fn a_frame_is_shown_at_the_next_refresh_after_the_last_flip() {
        let ms = Duration::from_millis;
        assert_eq!(next_shown(Some(ms(100)), ms(10), false, ms(123)), ms(130));
        assert_eq!(next_shown(Some(ms(100)), ms(10), false, ms(130)), ms(140), "at a refresh: the one after");
        assert_eq!(next_shown(Some(ms(100)), ms(10), true, ms(123)), ms(140), "a frame queued: a refresh later");
        assert_eq!(next_shown(None, ms(10), false, ms(123)), ms(133), "no flip yet: a refresh on");
        let us = Duration::from_micros;
        assert_eq!(next_shown(Some(ms(100)), Duration::ZERO, false, ms(123)), ms(123) + us(1), "no refresh known: taken as a microsecond");
    }
}
