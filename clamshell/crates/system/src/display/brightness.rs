//! The screens' brightness. Each backlight is set to the level times its share (the second screen's to its
//! own level, which differs while it is dimmed alone), from the profile's lowest visible raw value up to
//! its maximum, through logind, which
//! lets the session's user set it without root (sysfs is root's), or for a stand-in by writing its
//! files. It runs on a thread of its own, so a stuck PipeWire in the sound thread doesn't hold it up.
//! While a finger slides, only the latest level is set.
//!
//! The headroom mode (`docs/picture.md`, "The headroom mode"): while the state asks for it, the top
//! screen's backlight is driven above what the brightness sets, by up to [`Tuning::cap`] times, and the
//! compositor draws the top screen's light that much dimmer, so that white looks the same and HDR
//! highlights have room above it. The thread decides how far ([`available`]), goes there and back in steps
//! ([`ramp`]), and reports each step to the state (`Reading::Headroom`) before it writes it, the
//! compositor drawing the step's picture meanwhile ([`Tuning::lead`]).

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clamshell_device::DeviceProfile;
use clamshell_state::levels::{Headroom, Share};

use crate::Sink;
use crate::os::dbus::Kept;
use crate::os::sys;
use crate::os::worker::{self, Changed, Next, Quiet, Worker};

/// The backlights: the devices of a sysfs class directory. That is /sys/class/backlight, or another
/// directory laid out the same way for tests and for desktops without one. The profile says which one is
/// the second screen's and each one's lowest visible raw value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Backlights {
    dir: PathBuf,
    profile: DeviceProfile,
}

impl Backlights {
    pub(crate) fn new(dir: PathBuf, profile: DeviceProfile) -> Backlights {
        Backlights { dir, profile }
    }

    fn devices(&self) -> Vec<PathBuf> {
        sys::entries(&self.dir)
    }

    /// The backlights' names, in order.
    pub(crate) fn names(&self) -> Vec<String> {
        self.devices().iter().filter_map(|dir| Some(dir.file_name()?.to_str()?.to_owned())).collect()
    }

    /// The first backlight's brightness, 0-100, or `None` without a backlight.
    pub(crate) fn level(&self) -> Option<u8> {
        let dir = self.devices().into_iter().next()?;
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let max = sys::read::<u32>(dir.join("max_brightness"))?.max(1);
        let now = sys::read::<u32>(dir.join("brightness"))?;
        Some(level(now, self.profile.backlight_minimum(name), max))
    }
}

/// The exponent from a level to a backlight's light: a panel's light goes about with its raw value, and
/// the eye sees light about as its 1/2.2th power, so even steps of the level look even.
const GAMMA: f64 = 2.2;

/// A backlight's raw value as a level, 0-100: the inverse of [`raw`] with a share of 100.
fn level(now: u32, min: u32, max: u32) -> u8 {
    let min = min.min(max.saturating_sub(1));
    // (Level 0 is set as 1 where the lowest visible is 0: never off.)
    if now <= min.max(1) {
        return 0;
    }
    let span = f64::from(max - min);
    let light = f64::from(now.saturating_sub(min)) / span;
    (light.clamp(0.0, 1.0).powf(1.0 / GAMMA) * 100.0).round().clamp(0.0, 100.0) as u8
}

/// Sets each backlight to `level` times its share, the second screen's to `bottom` times its share, all
/// 0-100, the top screen's above it with `headroom`. Shares are by backlight name, and a backlight not
/// listed has a share of 100.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Command {
    pub(crate) level: u8,
    pub(crate) bottom: u8,
    pub(crate) shares: Vec<Share>,
    pub(crate) headroom: bool,
}

/// A level times a share, both 0-100, as a backlight's raw value, from `min`, the lowest raw value that
/// shows anything, at 0 to `max` at 100, along [`GAMMA`]. It is never 0, which turns some panels off.
fn raw(level: u8, share: u8, min: u32, max: u32) -> u32 {
    let share = f64::from(level.min(100)) / 100.0 * f64::from(share.min(100)) / 100.0;
    let min = min.min(max);
    ((f64::from(min) + f64::from(max - min) * share.powf(GAMMA)).round() as u32).clamp(min.max(1), max.max(1))
}

/// The least room above white the headroom mode is worth: below it the mode is skipped, the backlight
/// left at the brightness.
pub(crate) const LEAST_HEADROOM: f64 = 1.2;

/// The headroom mode's tuning, which ClamShell reads from its environment at start (`clamshell/src/config.rs`),
/// for trying it on the device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// The most the top's backlight is driven above the brightness (CLAMSHELL_HEADROOM_CAP). Below
    /// [`LEAST_HEADROOM`] the mode is off.
    pub cap: f64,
    /// How long going into the mode and out of it takes (CLAMSHELL_HEADROOM_RAMP_MS).
    pub ramp: Duration,
    /// The time between the ramp's steps (CLAMSHELL_HEADROOM_STEP_MS): about a refresh, so that each step
    /// has a frame of its own.
    pub step: Duration,
    /// How long after a step is reported its backlight value is written (CLAMSHELL_HEADROOM_LEAD_MS): the
    /// time the compositor takes to show the step's picture, which goes out on the next refresh, while
    /// logind's write takes about a millisecond. 0 writes at once: the backlight then leads the picture.
    pub lead: Duration,
}

impl Default for Tuning {
    fn default() -> Tuning {
        Tuning { cap: 4.0, ramp: Duration::from_millis(400), step: Duration::from_millis(16), lead: Duration::from_millis(8) }
    }
}

impl Tuning {
    /// The tuning from the environment's variables (`var` reads one), each that isn't set at its default;
    /// one that can't be read is logged and left at its default.
    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Tuning {
        let default = Tuning::default();
        let number = |name: &str, default: f64| match var(name) {
            None => default,
            Some(text) => match text.trim().parse::<f64>() {
                Ok(value) if value.is_finite() && value >= 0.0 => value,
                _ => {
                    log::warn!("{name}={text}: not a number of 0 or more, so {default}");
                    default
                }
            },
        };
        let millis = |name: &str, default: Duration| Duration::from_secs_f64(number(name, default.as_secs_f64() * 1000.0) / 1000.0);
        Tuning {
            cap: number("CLAMSHELL_HEADROOM_CAP", default.cap),
            ramp: millis("CLAMSHELL_HEADROOM_RAMP_MS", default.ramp),
            step: millis("CLAMSHELL_HEADROOM_STEP_MS", default.step),
            lead: millis("CLAMSHELL_HEADROOM_LEAD_MS", default.lead),
        }
    }

    /// How many steps the ramp takes: one a [`Tuning::step`], at least one.
    fn steps(&self) -> u32 {
        (self.ramp.as_secs_f64() / self.step.as_secs_f64().max(0.001)).round().clamp(1.0, 1000.0) as u32
    }
}

/// What the headroom mode would set the top's backlight to, its brightness being `user` of `max`: `user`
/// times the cap, at most `max`; `user` itself when that gives less than [`LEAST_HEADROOM`].
pub(crate) fn available(user: u32, max: u32, cap: f64) -> u32 {
    let user = user.max(1);
    let raised = (f64::from(user) * cap).round().min(f64::from(max)).max(f64::from(user)) as u32;
    if f64::from(raised) / f64::from(user) < LEAST_HEADROOM { user } else { raised }
}

/// Step `k` of `n` of a ramp of the top's backlight from `from` to `to`: even steps of its light's ratio
/// (the eye sees ratios), the last exactly `to`. The picture is drawn at `user / value` for each, so that
/// what is white stays at `user`'s light throughout.
pub(crate) fn ramp(from: u32, to: u32, k: u32, n: u32) -> u32 {
    if k >= n || from == 0 {
        return to;
    }
    let ratio = f64::from(to) / f64::from(from);
    (f64::from(from) * ratio.powf(f64::from(k) / f64::from(n))).round() as u32
}

/// A ramp under way: from and to, its step next, and when that is due.
#[derive(Debug, Clone, Copy)]
struct Ramp {
    from: u32,
    to: u32,
    next: u32,
    steps: u32,
    due: Instant,
}

/// The top screen's backlight in the headroom mode: the profile's, the mode as last asked and as it is
/// (on only with the room for it), what was last written, and the ramp under way.
struct Top {
    name: Option<&'static str>,
    wanted: bool,
    on: bool,
    /// The raw value last written (or read, before one was).
    set: Option<u32>,
    /// The brightness and the mode's value as of the last command, and the cap in hundredths (see
    /// [`Headroom::room`]).
    user: u32,
    available: u32,
    room: u16,
    ramp: Option<Ramp>,
    reported: Changed<Headroom>,
    /// The picture was last reported drawn at a fraction of the panel's light.
    scaled: bool,
    /// The mode was asked for with no backlight to drive, logged once.
    told_none: bool,
}

/// Starts the thread that sets the brightness. Only the latest of the waiting commands is carried out;
/// between a ramp's steps the thread waits for a command or the next step, and a command ends the ramp,
/// going on from where the backlight is.
pub(crate) fn spawn(backlights: Backlights, tuning: Tuning, sink: impl Sink) -> io::Result<Worker<Command>> {
    let system = backlights.dir == Path::new(SYSTEM);
    let name = backlights.profile.top.backlight;
    worker::Worker::spawn(clamshell_state::Thread::Brightness.name(), move |commands| {
        let mut setter = Setter::default();
        // Started again after a panic: where the backlight is is read afresh.
        let mut top = Top::new(name);
        loop {
            let wait = top.ramp.map(|ramp| ramp.due.saturating_duration_since(Instant::now()));
            match worker::next(commands, wait) {
                Next::Command(first) => {
                    if let Some(command) = worker::coalesce(first, commands, |_| ()).pop() {
                        backlights.set(&mut setter, &mut top, &command, tuning, system, &sink);
                    }
                }
                Next::Elapsed => backlights.step(&mut setter, &mut top, tuning, system, &sink),
                Next::Disconnected => return,
            }
        }
    })
}

impl Backlights {
    /// Sets each backlight as `command` says, through `setter`; the top's in the headroom mode, through
    /// `top`.
    fn set(&self, setter: &mut Setter, top: &mut Top, command: &Command, tuning: Tuning, system: bool, sink: &impl Sink) {
        let Command { level, bottom, shares, headroom } = command;
        let mut top_dir = None;
        for dir in self.devices() {
            let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let share = shares.iter().find(|s| s.backlight == name).map_or(100, |s| s.share);
            let level = if self.profile.bottom.backlight == Some(name) { *bottom } else { *level };
            let min = self.profile.backlight_minimum(name);
            if top.name == Some(name) {
                top_dir = Some((dir.clone(), level, share, min));
                continue;
            }
            setter.set(&dir, level, share, min, system);
        }
        let Some((dir, level, share, min)) = top_dir else {
            if *headroom && !top.told_none {
                log::info!("headroom: wanted, but the top screen has no backlight named in the profile and found: off");
                top.told_none = true;
            }
            return;
        };
        let Some(max) = sys::read::<u32>(dir.join("max_brightness")) else {
            log::warn!("headroom: the top backlight's max_brightness can't be read: its brightness not set");
            return;
        };
        let user = raw(level, share, min, max);
        let available = available(user, max, tuning.cap);
        // On while wanted and the brightness leaves room: a brightness lowered or raised during the mode
        // brings it in or out as wanting it does.
        let on = *headroom && available > user;
        let to = if on { available } else { user };
        let from = top.set.or_else(|| sys::read::<u32>(dir.join("brightness"))).unwrap_or(user);
        let changed = on != top.on;
        if on && changed {
            let h = f64::from(available) / f64::from(user);
            log::info!(
                "headroom: on, H {h:.2}, the top backlight from raw {from} to {available} of {max} (cap {}), in {} ms",
                tuning.cap,
                tuning.ramp.as_millis()
            );
        } else if changed {
            log::info!("headroom: off, the top backlight from raw {from} back to {user} of {max}");
        }
        if *headroom && !on && (changed || !top.wanted) {
            let room = f64::from(max) / f64::from(user.max(1));
            log::info!(
                "headroom: wanted, but the top's brightness (raw {user} of {max}) leaves {room:.2}, with the cap {}: under {LEAST_HEADROOM}, off",
                tuning.cap
            );
        }
        (top.wanted, top.on) = (*headroom, on);
        (top.user, top.available) = (user, available);
        top.room = if tuning.cap >= LEAST_HEADROOM { (tuning.cap * 100.0).round().min(f64::from(u16::MAX)) as u16 } else { 100 };
        // Into the mode and out of it in steps; a change within it (the brightness slid) at once.
        if (changed || top.ramp.is_some()) && from != to && tuning.steps() > 1 {
            top.ramp = Some(Ramp { from, to, next: 1, steps: tuning.steps(), due: Instant::now() });
            self.step(setter, top, tuning, system, sink);
        } else {
            top.ramp = None;
            self.top_to(setter, top, &dir, to, tuning, system, sink);
        }
    }

    /// The ramp's next step, if one is under way.
    fn step(&self, setter: &mut Setter, top: &mut Top, tuning: Tuning, system: bool, sink: &impl Sink) {
        let (Some(mut next), Some(name)) = (top.ramp, top.name) else { return };
        let value = ramp(next.from, next.to, next.next, next.steps);
        next.next += 1;
        next.due += tuning.step;
        top.ramp = (next.next <= next.steps).then_some(next);
        self.top_to(setter, top, &self.dir.join(name), value, tuning, system, sink);
    }

    /// The top's backlight to `value`: reported first, then, where the picture changes with it, written
    /// [`Tuning::lead`] later. Not set, it is read back and reported as it is, so that the picture
    /// matches it.
    #[allow(clippy::too_many_arguments)]
    fn top_to(&self, setter: &mut Setter, top: &mut Top, dir: &Path, value: u32, tuning: Tuning, system: bool, sink: &impl Sink) {
        let was_scaled = top.scaled;
        top.report(value, sink);
        if top.set == Some(value) {
            return;
        }
        // The picture changes with the backlight: drawn first.
        if was_scaled || top.scaled {
            std::thread::sleep(tuning.lead);
        }
        if setter.write(dir, value, system) {
            top.set = Some(value);
            return;
        }
        let actual = sys::read::<u32>(dir.join("brightness"));
        let read = actual.map_or_else(|| "unknown, so as the brightness".to_owned(), |raw| raw.to_string());
        log::warn!("headroom: the top backlight not set to raw {value}: the picture drawn for it as it reads, {read}");
        top.set = actual;
        top.report(actual.unwrap_or(top.user), sink);
    }
}

impl Top {
    /// The top screen's backlight `name`, as the profile names it, with nothing known of it yet.
    fn new(name: Option<&'static str>) -> Top {
        Top {
            name,
            wanted: false,
            on: false,
            set: None,
            user: 0,
            available: 0,
            room: 100,
            ramp: None,
            reported: Changed::default(),
            scaled: false,
            told_none: false,
        }
    }

    /// Tells the state the top's backlight is set to `set` (see [`Headroom`]), if that is news.
    fn report(&mut self, set: u32, sink: &impl Sink) {
        self.scaled = set != self.user;
        if let Some(reading) = self.reported.offer(Headroom { user: self.user, set, available: self.available, room: self.room }) {
            // (Closed only as ClamShell ends.)
            let _ = sink.send(clamshell_state::Event::Reading(clamshell_state::Reading::Headroom(reading)));
        }
    }
}

/// The system's backlights, which only root may write.
const SYSTEM: &str = "/sys/class/backlight";

/// Sets the system's backlights through logind's session, which lets the session's user set them, and a
/// stand-in's by writing its files. The logind connection is kept, and made again after the bus fails.
struct Setter {
    logind: Kept,
    bus: Quiet,
    set: Quiet,
}

impl Default for Setter {
    fn default() -> Setter {
        Setter { logind: Kept::system(), bus: Quiet::default(), set: Quiet::default() }
    }
}

impl Setter {
    fn set(&mut self, dir: &Path, level: u8, share: u8, min: u32, system: bool) {
        let Some(max) = sys::read::<u32>(dir.join("max_brightness")) else {
            return;
        };
        self.write(dir, raw(level, share, min, max), system);
    }

    /// Writes `value` to the backlight at `dir`. Returns whether it was set (a panel that is off keeps
    /// the value, and counts as set).
    fn write(&mut self, dir: &Path, value: u32, system: bool) -> bool {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else { return false };
        if !system {
            return match std::fs::write(dir.join("brightness"), value.to_string()) {
                Ok(()) => {
                    self.set.ok();
                    true
                }
                Err(e) => {
                    self.set.failed(&format!("brightness {name}"), &e);
                    false
                }
            };
        }
        let conn = match self.logind.get() {
            Ok(conn) => {
                self.bus.ok();
                conn
            }
            Err(e) => {
                self.bus.failed("brightness: system bus", &e);
                return false;
            }
        };
        let set = conn.call::<()>(
            "org.freedesktop.login1",
            "/org/freedesktop/login1/session/auto",
            "org.freedesktop.login1.Session",
            "SetBrightness",
            ("backlight", name, value),
        );
        match set {
            Ok(()) => {
                self.set.ok();
                true
            }
            Err(e) => {
                self.logind.failed(&e);
                if powered_down(dir) {
                    // A panel that is off can't take the level, as when the bottom screen is off. The kernel
                    // keeps it and sets it as the panel comes on, so nothing is lost.
                    log::debug!("brightness {name} through logind, its panel off: {e}");
                    true
                } else {
                    self.set.failed(&format!("brightness {name} through logind"), &e);
                    false
                }
            }
        }
    }
}

/// Whether the backlight's panel is powered down (`bl_power` other than 0, as the kernel sets it while
/// the panel is off).
fn powered_down(dir: &Path) -> bool {
    sys::read::<u32>(dir.join("bl_power")).is_some_and(|power| power != 0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn levels_as_raw_values_never_turn_the_panel_off() {
        assert_eq!(raw(100, 100, 0, 4095), 4095);
        assert_eq!(raw(50, 100, 0, 255), 55, "along the curve: half the level, a fifth of the light");
        assert_eq!(raw(50, 100, 0, 400), raw(100, 50, 0, 400), "the level times the share");
        assert_eq!(raw(0, 100, 0, 255), 1);
        assert_eq!(raw(5, 5, 0, 255), 1, "never off");
        assert_eq!(raw(200, 200, 0, 10), 10);
    }

    /// A panel that shows nothing below a raw value has its levels spread from that value to its maximum,
    /// so that the lowest level, and a dimmed one, stay visible; the read level is the same mapping back.
    #[test]
    fn levels_start_at_the_lowest_visible_raw_value() {
        assert_eq!(raw(0, 100, 200, 65535), 200, "the lowest level shows");
        assert_eq!(raw(1, 30, 200, 65535), 200, "the lowest visible, along the curve");
        assert_eq!(raw(50, 100, 200, 65535), 14419);
        assert_eq!(raw(100, 100, 200, 65535), 65535);
        assert_eq!(raw(50, 100, 300, 255), 255, "a minimum above the maximum");
        for l in [0, 1, 10, 33, 50, 100] {
            assert_eq!(level(raw(l, 100, 200, 65535), 200, 65535), l);
        }
        // (255 steps are coarse at the curve's low end: a low level reads back near itself.)
        for l in [0, 33, 50, 100] {
            assert_eq!(level(raw(l, 100, 0, 255), 0, 255), l);
        }
    }

    /// The second screen's backlight is set to its own level, from its minimum, and the other to the
    /// level.
    #[test]
    fn the_bottom_backlight_has_its_own_level_and_minimum() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = DeviceProfile::thor();
        for name in ["ae94000.dsi.0", "ae96000.dsi.0"] {
            std::fs::create_dir_all(tmp.path().join(name)).unwrap();
            std::fs::write(tmp.path().join(name).join("max_brightness"), "65535\n").unwrap();
        }
        let backlights = Backlights::new(tmp.path().to_path_buf(), profile);
        let command = Command { level: 60, bottom: 0, shares: Vec::new(), headroom: false };
        let (sink, _readings) = std::sync::mpsc::channel();
        backlights.set(&mut Setter::default(), &mut Top::new(profile.top.backlight), &command, Tuning::default(), false, &sink);
        let read = |name: &str| std::fs::read_to_string(tmp.path().join(name).join("brightness")).unwrap();
        assert_eq!(read("ae94000.dsi.0"), "256", "the bottom one dimmed, at its minimum");
        assert_eq!(read("ae96000.dsi.0"), "21301");
        assert_eq!(backlights.level(), Some(0), "read back through its minimum");
    }

    #[test]
    fn backlights_by_name_and_the_first_ones_level() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for (name, now) in [("b", 10), ("a", 55)] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("max_brightness"), "255\n").unwrap();
            std::fs::write(dir.join(name).join("brightness"), format!("{now}\n")).unwrap();
        }
        let backlights = Backlights::new(dir.to_path_buf(), DeviceProfile::generic());
        assert_eq!(backlights.names(), vec!["a", "b"]);
        assert_eq!(backlights.level(), Some(50));
        assert_eq!(Backlights::new(dir.join("none"), DeviceProfile::generic()).level(), None);
    }

    #[test]
    fn a_stand_in_is_written_and_a_panel_off_is_known() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("max_brightness"), "255\n").unwrap();
        std::fs::write(dir.join("bl_power"), "0\n").unwrap();
        Setter::default().set(&dir, 50, 100, 0, false);
        assert_eq!(std::fs::read_to_string(dir.join("brightness")).unwrap(), "55");
        assert!(!powered_down(&dir));
        std::fs::write(dir.join("bl_power"), "4\n").unwrap();
        assert!(powered_down(&dir));
        assert!(!powered_down(&tmp.path().join("none")), "unknown: taken as on");
    }

    /// The headroom mode's backlight value: the brightness times the cap, at most the panel's maximum;
    /// the brightness itself when that leaves less than 1.2 above it, or the cap is below that. The Thor's
    /// top panel at level 60 (raw 1331 of 4096 along the curve) has 3.08.
    #[test]
    fn the_headroom_is_the_cap_within_the_panels_maximum_and_none_below_the_least() {
        assert_eq!(available(1024, 4096, 4.0), 4096, "4: the whole cap");
        assert_eq!(available(2048, 4096, 4.0), 4096, "2: up to the maximum");
        assert_eq!(available(100, 4096, 4.0), 400, "dim: the cap, below the maximum");
        assert_eq!(available(3500, 4096, 4.0), 3500, "1.17: under the least, none");
        assert_eq!(available(3400, 4096, 4.0), 4096, "1.20: worth it");
        assert_eq!(available(1024, 4096, 1.0), 1024, "a cap of 1: off");
        assert_eq!(available(4096, 4096, 4.0), 4096, "at the top already");
        assert_eq!(available(0, 4096, 4.0), 4, "never from 0");
        let user = raw(60, 100, 0, 4096);
        assert_eq!(user, 1331);
        assert!((f64::from(available(user, 4096, 4.0)) / f64::from(user) - 3.08).abs() < 0.01);
        // The top's share counts as the level does.
        assert_eq!(raw(60, 100, 0, 4096), raw(100, 60, 0, 4096));
    }

    /// A ramp goes from its start to its end in even ratios, never past either, the last step exactly the
    /// end; drawn at `user / value` at each, the light of white is `user`'s at every step.
    #[test]
    fn a_ramp_keeps_white_where_the_brightness_puts_it() {
        for (from, to, user) in [(1024, 4096, 1024), (4096, 1024, 1024), (1331, 4096, 1331), (4096, 1500, 1500), (800, 3200, 800)] {
            let n = 25;
            let steps: Vec<u32> = (0..=n).map(|k| ramp(from, to, k, n)).collect();
            assert_eq!((steps.first().copied(), steps.last().copied()), (Some(from), Some(to)));
            let ratio = (f64::from(to) / f64::from(from)).abs().ln().abs() / f64::from(n);
            for pair in steps.windows(2) {
                let [a, b] = [pair[0], pair[1]];
                assert!(if to > from { b >= a } else { b <= a }, "{from} to {to}: {steps:?}");
                assert!((f64::from(b) / f64::from(a)).ln().abs() <= ratio + 0.002, "even ratios: {a} to {b}");
            }
            for set in steps {
                let scale = Headroom { user, set, available: to.max(from), room: 400 }.scale();
                assert!((f64::from(set) / scale - f64::from(user)).abs() < 1e-9, "white at the brightness's light");
            }
        }
        assert_eq!(ramp(1000, 4000, 7, 1), 4000, "one step: at once");
    }

    /// A stand-in for the Thor's two backlights, the top's of `max`, set to `now`.
    fn thor_backlights(max: u32, now: u32) -> (tempfile::TempDir, Backlights) {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["ae94000.dsi.0", "ae96000.dsi.0"] {
            std::fs::create_dir_all(tmp.path().join(name)).unwrap();
            std::fs::write(tmp.path().join(name).join("max_brightness"), format!("{max}\n")).unwrap();
            std::fs::write(tmp.path().join(name).join("brightness"), format!("{now}\n")).unwrap();
        }
        let backlights = Backlights::new(tmp.path().to_path_buf(), DeviceProfile::thor());
        (tmp, backlights)
    }

    fn headrooms(readings: &std::sync::mpsc::Receiver<clamshell_state::Event>) -> Vec<Headroom> {
        readings
            .try_iter()
            .filter_map(|event| match event {
                clamshell_state::Event::Reading(clamshell_state::Reading::Headroom(headroom)) => Some(headroom),
                _ => None,
            })
            .collect()
    }

    /// Into the headroom mode and out of it, the thread steps the top's backlight up to the mode's value
    /// and back, reporting each step before it writes it; white's light, `set` times the picture's
    /// `user / set`, is the brightness's throughout. Within the mode a new brightness changes the picture's
    /// scale and leaves the backlight at its maximum. The bottom backlight is set as ever.
    #[test]
    fn the_headroom_mode_steps_the_top_backlight_and_reports_each_step() {
        let (tmp, backlights) = thor_backlights(4096, 1331);
        let top_file = tmp.path().join("ae96000.dsi.0").join("brightness");
        let read = || std::fs::read_to_string(&top_file).unwrap().trim().parse::<u32>().unwrap();
        let tuning = Tuning { cap: 4.0, ramp: Duration::from_millis(40), step: Duration::from_millis(10), lead: Duration::ZERO };
        let (sink, readings) = std::sync::mpsc::channel();
        let mut top = Top::new(DeviceProfile::thor().top.backlight);
        let mut setter = Setter::default();
        let command = |level, headroom| Command { level, bottom: level, shares: Vec::new(), headroom };
        backlights.set(&mut setter, &mut top, &command(60, false), tuning, false, &sink);
        assert_eq!(headrooms(&readings), [Headroom { user: 1331, set: 1331, available: 4096, room: 400 }], "out of the mode: the mode's room told");
        backlights.set(&mut setter, &mut top, &command(60, true), tuning, false, &sink);
        while top.ramp.is_some() {
            backlights.step(&mut setter, &mut top, tuning, false, &sink);
        }
        let up = headrooms(&readings);
        assert_eq!(up.len(), 4, "{up:?}");
        assert_eq!(up.last().map(|h| h.set), Some(4096));
        assert_eq!(read(), 4096);
        assert!(up.windows(2).all(|pair| pair[0].set < pair[1].set), "{up:?}");
        assert!(up.iter().all(|h| h.user == 1331 && h.available == 4096));
        // The brightness slid in the mode: the scale, not the backlight.
        backlights.set(&mut setter, &mut top, &command(80, true), tuning, false, &sink);
        let slid = headrooms(&readings);
        assert_eq!(slid, [Headroom { user: raw(80, 100, 0, 4096), set: 4096, available: 4096, room: 400 }]);
        assert_eq!(read(), 4096);
        assert!(top.ramp.is_none());
        // Out, in steps back to the brightness.
        backlights.set(&mut setter, &mut top, &command(80, false), tuning, false, &sink);
        while top.ramp.is_some() {
            backlights.step(&mut setter, &mut top, tuning, false, &sink);
        }
        let down = headrooms(&readings);
        assert_eq!(down.last().map(|h| (h.set, h.user)), Some((raw(80, 100, 0, 4096), raw(80, 100, 0, 4096))));
        assert_eq!(read(), raw(80, 100, 0, 4096));
        assert!(down.windows(2).all(|pair| pair[0].set > pair[1].set), "{down:?}");
        let bottom = std::fs::read_to_string(tmp.path().join("ae94000.dsi.0").join("brightness")).unwrap();
        assert_eq!(bottom.trim(), raw(80, 100, DeviceProfile::thor().bottom.backlight_minimum, 4096).to_string());
    }

    /// Wanted at the top brightness the mode has no room and sets nothing above it; the brightness then
    /// lowered with the mode still wanted brings it in, in steps, as wanting it would (as on the device:
    /// an HDR film started at 100, the brightness slid to 50); raised to the top again, it goes out.
    #[test]
    fn a_brightness_lowered_while_the_mode_is_wanted_brings_it_in_steps() {
        let (tmp, backlights) = thor_backlights(4096, 4096);
        let top_file = tmp.path().join("ae96000.dsi.0").join("brightness");
        let read = || std::fs::read_to_string(&top_file).unwrap().trim().parse::<u32>().unwrap();
        let tuning = Tuning { cap: 4.0, ramp: Duration::from_millis(40), step: Duration::from_millis(10), lead: Duration::ZERO };
        let (sink, readings) = std::sync::mpsc::channel();
        let mut top = Top::new(DeviceProfile::thor().top.backlight);
        let mut setter = Setter::default();
        let command = |level| Command { level, bottom: level, shares: Vec::new(), headroom: true };
        backlights.set(&mut setter, &mut top, &command(100), tuning, false, &sink);
        assert_eq!(headrooms(&readings), [Headroom { user: 4096, set: 4096, available: 4096, room: 400 }], "no room: told, set nothing above");
        assert!(!top.on && top.ramp.is_none());
        backlights.set(&mut setter, &mut top, &command(50), tuning, false, &sink);
        assert!(top.on && top.ramp.is_some(), "in, in steps");
        while top.ramp.is_some() {
            backlights.step(&mut setter, &mut top, tuning, false, &sink);
        }
        let user = raw(50, 100, 0, 4096);
        let up = headrooms(&readings);
        assert_eq!(up.len(), 4, "{up:?}");
        assert!(up.iter().all(|h| h.user == user && h.set > user), "drawn to match from the first step: {up:?}");
        assert_eq!((up.last().map(|h| h.set), read()), (Some(available(user, 4096, 4.0)), available(user, 4096, 4.0)));
        backlights.set(&mut setter, &mut top, &command(100), tuning, false, &sink);
        assert!(!top.on);
        while top.ramp.is_some() {
            backlights.step(&mut setter, &mut top, tuning, false, &sink);
        }
        assert_eq!(read(), 4096);
        assert_eq!(headrooms(&readings).last(), Some(&Headroom { user: 4096, set: 4096, available: 4096, room: 400 }));
    }

    /// A command during a ramp ends it, going on from where the backlight is: the mode asked off halfway
    /// up comes back down from there.
    #[test]
    fn a_command_during_a_ramp_goes_on_from_where_the_backlight_is() {
        let (tmp, backlights) = thor_backlights(4096, 1024);
        let tuning = Tuning { cap: 4.0, ramp: Duration::from_millis(40), step: Duration::from_millis(10), lead: Duration::ZERO };
        let (sink, readings) = std::sync::mpsc::channel();
        let mut top = Top::new(DeviceProfile::thor().top.backlight);
        let mut setter = Setter::default();
        let command = |headroom| Command { level: 100, bottom: 100, shares: vec![Share { backlight: "ae96000.dsi.0".into(), share: 53 }], headroom };
        backlights.set(&mut setter, &mut top, &command(true), tuning, false, &sink);
        backlights.step(&mut setter, &mut top, tuning, false, &sink);
        let halfway = headrooms(&readings).last().map(|h| h.set).unwrap();
        assert!(halfway > 1024 && halfway < 4096, "{halfway}");
        backlights.set(&mut setter, &mut top, &command(false), tuning, false, &sink);
        let first_down = headrooms(&readings);
        assert!(first_down.first().is_some_and(|h| h.set < halfway && h.set > h.user), "from where it was: {first_down:?}");
        while top.ramp.is_some() {
            backlights.step(&mut setter, &mut top, tuning, false, &sink);
        }
        let top_file = tmp.path().join("ae96000.dsi.0").join("brightness");
        assert_eq!(std::fs::read_to_string(top_file).unwrap(), raw(100, 53, 0, 4096).to_string());
    }

    /// A top backlight that can't be set is reported as it reads, so that the picture isn't drawn dimmer
    /// for a backlight that didn't go brighter.
    #[test]
    fn a_top_backlight_not_set_is_reported_as_it_is() {
        let (tmp, backlights) = thor_backlights(4096, 1024);
        let top_file = tmp.path().join("ae96000.dsi.0").join("brightness");
        std::fs::remove_file(&top_file).unwrap();
        std::fs::create_dir(&top_file).unwrap();
        let tuning = Tuning { ramp: Duration::ZERO, lead: Duration::ZERO, ..Tuning::default() };
        let (sink, readings) = std::sync::mpsc::channel();
        let mut top = Top::new(DeviceProfile::thor().top.backlight);
        let command = Command { level: 100, bottom: 100, shares: vec![Share { backlight: "ae96000.dsi.0".into(), share: 53 }], headroom: true };
        backlights.set(&mut Setter::default(), &mut top, &command, tuning, false, &sink);
        let told = headrooms(&readings);
        let user = raw(100, 53, 0, 4096);
        assert_eq!(told.last(), Some(&Headroom { user, set: user, available: available(user, 4096, 4.0), room: 400 }), "{told:?}");
    }

    /// The thread runs a ramp's steps between commands, a step apart, to its end.
    #[test]
    fn the_thread_runs_the_ramp_to_its_end() {
        let (tmp, backlights) = thor_backlights(4096, 1024);
        let tuning = Tuning { cap: 4.0, ramp: Duration::from_millis(50), step: Duration::from_millis(10), lead: Duration::from_millis(1) };
        let (sink, readings) = std::sync::mpsc::channel();
        let worker = spawn(backlights, tuning, sink).unwrap();
        let share = vec![Share { backlight: "ae96000.dsi.0".into(), share: 53 }];
        worker.send(Command { level: 100, bottom: 100, shares: share, headroom: true });
        let started = Instant::now();
        let mut told = Vec::new();
        while told.last().is_none_or(|h: &Headroom| h.set != h.available) && started.elapsed() < Duration::from_secs(5) {
            if let Ok(clamshell_state::Event::Reading(clamshell_state::Reading::Headroom(h))) = readings.recv_timeout(Duration::from_secs(1)) {
                told.push(h);
            }
        }
        assert_eq!(told.len(), 5, "{told:?}");
        assert!(started.elapsed() >= Duration::from_millis(40), "a step apart");
        std::thread::sleep(Duration::from_millis(20));
        let top = std::fs::read_to_string(tmp.path().join("ae96000.dsi.0").join("brightness")).unwrap();
        assert_eq!(top, available(raw(100, 53, 0, 4096), 4096, 4.0).to_string());
    }

    #[test]
    fn the_tuning_is_read_from_the_environment_with_defaults() {
        let vars = |name: &str| match name {
            "CLAMSHELL_HEADROOM_CAP" => Some("3.5".to_owned()),
            "CLAMSHELL_HEADROOM_LEAD_MS" => Some("12".to_owned()),
            "CLAMSHELL_HEADROOM_STEP_MS" => Some("fast".to_owned()),
            _ => None,
        };
        let tuning = Tuning::from_env(vars);
        assert_eq!(tuning, Tuning { cap: 3.5, lead: Duration::from_millis(12), ..Tuning::default() });
        assert_eq!(Tuning::default().steps(), 25);
        assert_eq!(Tuning { ramp: Duration::ZERO, ..Tuning::default() }.steps(), 1);
    }
}
