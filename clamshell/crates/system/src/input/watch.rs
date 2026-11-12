//! Watching the input devices. Every device is read but not grabbed, so the compositor and logind still
//! get everything. The devices are read for two things:
//!
//! - Input on any of them, for idle. It is sent at most every [`ACTIVITY_EVERY`] while there is some.
//!   Input means keys, buttons, relative motion, and absolute axes that moved a real distance, since a
//!   resting stick's jitter isn't input.
//! - In the device's own session, the device's hardware keys. These are volume, mute and brightness on
//!   small button devices such as gpio-keys or a headset's buttons, never on a full keyboard, whose keys
//!   are the desktop's business. The lid is read too: its state goes to the state's idle, which sleeps
//!   with it closed and no input, and to the power key's wakeup ([`crate::power::lid`]).
//! - In the device's own session, the power key, on the device the profile names. While it is read, it
//!   is taken from logind, and its presses go to the state; held for a long press, it powers off
//!   ([`crate::power::key`]).
//!
//! Devices that come and go are picked up as /dev/input changes, through inotify, or without it within
//! [`RESCAN_EVERY`]. Grabbed devices such as the controller show nothing here. Their input reaches the
//! state through their own paths and the virtual devices they feed.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use clamshell_state::Event;
use clamshell_state::HardwareKey;
use clamshell_state::idle::IdleEvent;
use clamshell_state::power::PowerAct;
use evdev::raw_stream::RawDevice;
use evdev::{AbsoluteAxisCode, AttributeSetRef, EventType, KeyCode, PropType, SwitchCode, SynchronizationCode};
use std::os::fd::OwnedFd;

use rustix::event::{PollFd, PollFlags};
use rustix::fs::inotify;

use crate::os::evdev::{Press, Range, Raw};
use crate::os::worker;
use crate::power::key::{self, Key, Lock};
use crate::power::lid;
use crate::{Closed, Sink};

/// Input is reported at most this often.
const ACTIVITY_EVERY: Duration = Duration::from_secs(3);
/// How often new devices are looked for without inotify.
const RESCAN_EVERY: Duration = Duration::from_secs(5);
/// The lid's switch is read at least this often, besides its events, which a wake may lose: closing
/// the lid on a sleeping device woke it, and the closing was never reported.
const LID_READ_EVERY: Duration = Duration::from_secs(5);
/// An absolute axis counts as input once it has moved this fraction of its range since it last counted.
const ABS_MOVE: f32 = 0.05;

/// A device read for input.
struct Watched {
    path: PathBuf,
    device: RawDevice,
    /// Whether its volume and brightness keys are the device's (see the module docs).
    hardware_keys: bool,
    /// Whether it has the lid's switch.
    lid: bool,
    /// Its power key, if it is the profile's power key device and read for it.
    power: Option<Key>,
    /// Each absolute axis' range and the value it last counted at.
    axes: HashMap<u16, (Range, i32)>,
}

impl Watched {
    /// `power_key`: the name part of the profile's power key device, where its key is to be read.
    fn open(path: PathBuf, device: RawDevice, power_key: Option<&str>) -> Option<Watched> {
        // Accelerometers report all the time, which isn't input.
        if device.properties().contains(PropType::ACCELEROMETER) {
            return None;
        }
        if let Err(e) = crate::os::set_nonblocking(&device) {
            log::debug!("input watch: {}: {e}", path.display());
            return None;
        }
        let hardware_keys = device.supported_keys().is_some_and(has_hardware_keys);
        let state = device.get_abs_state().inspect_err(|e| log::debug!("input watch: {}: axes: {e}", path.display())).ok();
        let axes = device
            .supported_absolute_axes()
            .map(|set| {
                set.iter()
                    .filter_map(|axis| {
                        let info = state.as_ref()?.get(usize::from(axis.0))?;
                        Some((axis.0, (Range { min: info.minimum, max: info.maximum }, info.value)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let lid = device.supported_switches().is_some_and(|set| set.contains(SwitchCode::SW_LID));
        let power = (device.supported_keys().is_some_and(|keys| keys.contains(KeyCode::KEY_POWER))
            && power_key.is_some_and(|name| device.name().is_some_and(|n| n.contains(name))))
        .then(Key::default);
        Some(Watched { path, device, hardware_keys, lid, power, axes })
    }

    /// Whether `raw` is input. Remembers the value an axis last counted at.
    fn is_input(&mut self, raw: Raw) -> bool {
        match raw.kind {
            EventType::KEY | EventType::RELATIVE => true,
            EventType::ABSOLUTE => match self.axes.get_mut(&raw.code) {
                Some((range, last)) => {
                    let moved = (raw.value - *last).unsigned_abs() as f32 / (range.max - range.min).max(1) as f32;
                    if moved >= ABS_MOVE {
                        *last = raw.value;
                    }
                    moved >= ABS_MOVE
                }
                // An axis the device didn't say it had counts, except a slot change.
                None => AbsoluteAxisCode(raw.code) != AbsoluteAxisCode::ABS_MT_SLOT,
            },
            _ => false,
        }
    }
}

/// The keys [`device_key`] reads.
const HARDWARE_KEYS: [KeyCode; 5] = [KeyCode::KEY_VOLUMEUP, KeyCode::KEY_VOLUMEDOWN, KeyCode::KEY_MUTE, KeyCode::KEY_BRIGHTNESSUP, KeyCode::KEY_BRIGHTNESSDOWN];

/// Whether a device with `keys` is one whose hardware keys are taken: it has any of them and isn't a full
/// keyboard. A device may have one key alone, such as the Thor's volume down on pmic_resin.
fn has_hardware_keys(keys: &AttributeSetRef<KeyCode>) -> bool {
    HARDWARE_KEYS.iter().any(|&k| keys.contains(k)) && !keys.contains(KeyCode::KEY_A)
}

/// A hardware key's meaning, if `raw` is one pressed or held. Holding it repeats.
fn device_key(raw: Raw) -> Option<HardwareKey> {
    let (key, press) = raw.as_key()?;
    if !press.held() {
        return None;
    }
    Some(match key {
        KeyCode::KEY_VOLUMEUP => HardwareKey::VolumeUp,
        KeyCode::KEY_VOLUMEDOWN => HardwareKey::VolumeDown,
        KeyCode::KEY_MUTE if press == Press::Down => HardwareKey::Mute,
        KeyCode::KEY_BRIGHTNESSUP => HardwareKey::BrightnessUp,
        KeyCode::KEY_BRIGHTNESSDOWN => HardwareKey::BrightnessDown,
        _ => return None,
    })
}

/// A non-blocking inotify watch of /dev/input. It sees a device's node appear and udev give it its
/// permissions, and either means look again. The pad thread has a watch of its own.
pub(crate) fn devices_watch() -> Option<rustix::fd::OwnedFd> {
    let fd = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC).inspect_err(|e| log::warn!("inotify: {e}")).ok()?;
    inotify::add_watch(&fd, "/dev/input", inotify::WatchFlags::CREATE | inotify::WatchFlags::ATTRIB | inotify::WatchFlags::MOVED_TO)
        .inspect_err(|e| log::warn!("inotify: watching /dev/input: {e}"))
        .ok()?;
    Some(fd)
}

/// Starts watching. With `hardware_keys` it takes the device's hardware keys, which is for the device's
/// own session only.
pub(crate) fn spawn(hardware_keys: bool, power_key: Option<&'static str>, sink: impl Sink) -> io::Result<()> {
    worker::lasting(clamshell_state::Thread::InputWatch.name(), move || {
        if let Err(Closed) = watch(hardware_keys, power_key, &sink) {
            log::debug!("input watch: the UI is gone");
        }
    })
}

fn watch(take_keys: bool, power_key: Option<&'static str>, sink: &impl Sink) -> Result<(), Closed> {
    // The lid's state goes to idle, and to the power key's wakeup where the profile has one.
    let lid_sent = std::cell::Cell::new(None::<bool>);
    let lid = |closed: bool| -> Result<(), Closed> {
        lid_sent.set(Some(closed));
        if let Some(key) = power_key {
            lid::closed(key, closed);
        }
        sink.send(Event::Idle(IdleEvent::Lid(closed)))
    };
    // The lid's latest state read while reading the devices, sent after.
    let mut lid_read = None;
    let mut devices: Vec<Watched> = Vec::new();
    let mut scanned: Option<Instant> = None;
    let mut reported: Option<Instant> = None;
    let mut watching = None;
    let mut raws = Vec::new();
    let notify = devices_watch();
    let mut look = true;
    // Only in the device's session is the power key taken from logind.
    let power_key = power_key.filter(|_| take_keys);
    let mut lock = Lock::default();
    let mut presses = Vec::new();
    loop {
        if look || (notify.is_none() && scanned.is_none_or(|t| t.elapsed() >= RESCAN_EVERY)) {
            scanned = Some(Instant::now());
            for (path, device) in evdev::raw_stream::enumerate() {
                if !devices.iter().any(|d| d.path == path)
                    && let Some(w) = Watched::open(path, device, power_key)
                {
                    let what = if w.power.is_some() {
                        " (the power key)"
                    } else if w.hardware_keys {
                        " (hardware keys)"
                    } else {
                        ""
                    };
                    log::debug!("input watch: {}{what}", w.device.name().unwrap_or("?"));
                    if take_keys && w.lid {
                        let closed = lid_switch(&w);
                        log::info!("lid {}", if closed { "closed: screens off" } else { "open" });
                        lid(closed)?;
                    }
                    devices.push(w);
                }
            }
            // Whether there is anything to watch. Without permission to read /dev/input there is nothing.
            let now = !devices.is_empty();
            if watching != Some(now) {
                watching = Some(now);
                if !now {
                    log::info!("input watch: no input device can be read; idle relies on the compositor");
                }
                sink.send(Event::Idle(IdleEvent::Watching(now)))?;
            }
        }
        // The power key is logind's unless its device is read.
        let held = lock.follow(devices.iter().any(|d| d.power.is_some()), Instant::now(), key::take);
        // Woken for a long press, while the key is ClamShell's, or to take the lock again.
        let long_presses = devices.iter().filter(|_| held).filter_map(|d| d.power.as_ref()?.long_press_at());
        let lid_due = devices.iter().any(|d| take_keys && d.lid).then(|| Instant::now() + LID_READ_EVERY);
        let due = long_presses.chain(lock.retry_at()).chain(lid_due).min();
        look = wait(&devices, notify.as_ref(), due);
        let now = Instant::now();
        let mut input = false;
        let mut keys = Vec::new();
        devices.retain_mut(|d| {
            raws.clear();
            match crate::os::ready(d.device.fetch_events()) {
                Ok(Some(events)) => raws.extend(events.map(Raw::from)),
                Ok(None) => {}
                // Unplugged.
                Err(e) => {
                    log::debug!("input watch: {}: {e}", d.path.display());
                    return false;
                }
            }
            for &raw in &raws {
                input |= d.is_input(raw);
                if take_keys && d.hardware_keys {
                    keys.extend(device_key(raw));
                }
                if let Some(power) = &mut d.power
                    && let Some((KeyCode::KEY_POWER, press)) = raw.as_key()
                    && let Some(event) = power.pressed(press, now)
                    && held
                {
                    presses.push(event);
                }
                if take_keys && d.lid && raw.kind == EventType::SWITCH && raw.code == SwitchCode::SW_LID.0 {
                    // Closed, the state's idle turns the screens off at once.
                    if raw.value != 0 {
                        log::info!("lid closed: screens off");
                    } else {
                        log::info!("lid open");
                    }
                    lid_read = Some(raw.value != 0);
                }
                // Events were dropped, perhaps the lid's among them, so read the lid as it is now.
                if take_keys && d.lid && raw.kind == EventType::SYNCHRONIZATION && raw.code == SynchronizationCode::SYN_DROPPED.0 {
                    lid_read = Some(lid_switch(d));
                }
                // The power key's release may be among the dropped events.
                if raw.kind == EventType::SYNCHRONIZATION
                    && raw.code == SynchronizationCode::SYN_DROPPED.0
                    && d.power.is_some()
                    && !power_down(d)
                    && let Some(power) = &mut d.power
                {
                    power.up();
                }
            }
            true
        });
        for key in keys {
            sink.send(Event::HardwareKey(key))?;
        }
        // The switch as it is now, where no event said otherwise: a change its events missed.
        if let Some(d) = devices.iter().find(|d| take_keys && d.lid) {
            if lid_read.is_none() {
                let closed = lid_switch(d);
                if lid_sent.get().is_some_and(|sent| sent != closed) {
                    log::info!("lid {}, read (its event was missed)", if closed { "closed: screens off" } else { "open" });
                    lid_read = Some(closed);
                }
            }
            if let Some(closed) = lid_read.take() {
                lid(closed)?;
            }
        }
        // A wake by the power key is reported before the key, so that its press is known as the one that
        // woke the device.
        if !presses.is_empty() && crate::time::wake::noticed() {
            log::info!("woke from sleep");
            sink.send(Event::Resumed)?;
        }
        for event in presses.drain(..) {
            sink.send(Event::PowerKey(event))?;
        }
        if lock.held() {
            long_press(&mut devices, now, sink)?;
        }
        if input && reported.is_none_or(|t| t.elapsed() >= ACTIVITY_EVERY) {
            reported = Some(Instant::now());
            sink.send(Event::Idle(IdleEvent::DeviceInput))?;
        }
    }
}

/// Whether the power key on `w` is down. If it can't be read, it counts as up.
fn power_down(w: &Watched) -> bool {
    w.device
        .get_key_state()
        .inspect_err(|e| log::warn!("input watch: {}: the power key: {e}", w.path.display()))
        .is_ok_and(|keys| keys.contains(KeyCode::KEY_POWER))
}

/// Powers off if the power key has been held for a long press at `now`, as logind would. The key is read
/// first, so that a release lost with dropped events doesn't power off. A refusal is said by the state.
fn long_press(devices: &mut [Watched], now: Instant, sink: &impl Sink) -> Result<(), Closed> {
    for d in devices.iter_mut() {
        let Some(power) = &mut d.power else { continue };
        if !power.long_press(now) {
            continue;
        }
        if !power_down(d) {
            log::warn!("input watch: {}: the power key is up, its release missed; no power off", d.path.display());
            if let Some(power) = &mut d.power {
                power.up();
            }
            continue;
        }
        if let Err(e) = key::power_off() {
            log::warn!("power key: powering off: {e}");
            sink.send(Event::PowerFailed(PowerAct::ShutDown, e.to_string()))?;
        }
        return Ok(());
    }
    Ok(())
}

/// Whether the lid's switch on `w` is closed. If it can't be read, it counts as open.
fn lid_switch(w: &Watched) -> bool {
    w.device
        .get_switch_state()
        .inspect_err(|e| log::warn!("input watch: {}: the lid switch: {e}", w.path.display()))
        .is_ok_and(|on| on.contains(SwitchCode::SW_LID))
}

/// Waits until a device has events or /dev/input changed (`notify`), or until `due`. Without `notify` it
/// waits at most [`RESCAN_EVERY`]. Returns whether to look for devices again.
fn wait(devices: &[Watched], notify: Option<&OwnedFd>, due: Option<Instant>) -> bool {
    let mut fds: Vec<PollFd> = devices.iter().map(|d| PollFd::new(&d.device, PollFlags::IN)).collect();
    let until = due.map(|t| t.saturating_duration_since(Instant::now()));
    let Some(notify) = notify else {
        let wait = until.map_or(RESCAN_EVERY, |t| t.min(RESCAN_EVERY));
        let timeout = crate::os::sys::timespec(wait);
        if fds.is_empty() {
            std::thread::sleep(wait);
        } else {
            if let Err(e) = rustix::event::poll(&mut fds, Some(&timeout)) {
                log::debug!("input watch: polling: {e}");
            }
        }
        return false;
    };
    fds.push(PollFd::new(notify, PollFlags::IN));
    let timeout = until.map(crate::os::sys::timespec);
    if let Err(e) = rustix::event::poll(&mut fds, timeout.as_ref()) {
        log::debug!("input watch: polling: {e}");
    }
    let changed = fds.last().is_some_and(|f| f.revents().contains(PollFlags::IN));
    if changed {
        let mut buf = [std::mem::MaybeUninit::uninit(); 4096];
        let mut reader = inotify::Reader::new(notify, &mut buf);
        while reader.next().is_ok() {}
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_with_any_hardware_key_are_taken_and_keyboards_not() {
        let keys = |codes: &[KeyCode]| codes.iter().copied().collect::<evdev::AttributeSet<KeyCode>>();
        // The Thor: volume down alone on pmic_resin, volume up on gpio-keys.
        assert!(has_hardware_keys(&keys(&[KeyCode::KEY_VOLUMEDOWN])), "pmic_resin");
        assert!(has_hardware_keys(&keys(&[KeyCode::KEY_VOLUMEUP])), "gpio-keys");
        for &key in &HARDWARE_KEYS {
            assert!(has_hardware_keys(&keys(&[key])), "{key:?} alone");
        }
        assert!(!has_hardware_keys(&keys(&[KeyCode::KEY_VOLUMEUP, KeyCode::KEY_VOLUMEDOWN, KeyCode::KEY_A])), "a keyboard");
        assert!(!has_hardware_keys(&keys(&[KeyCode::KEY_POWER])), "the power key alone");
    }

    #[test]
    fn hardware_keys_and_their_presses() {
        let key = |code: KeyCode, press: Press| Raw::key(code, press);
        assert_eq!(device_key(key(KeyCode::KEY_VOLUMEUP, Press::Down)), Some(HardwareKey::VolumeUp));
        assert_eq!(device_key(key(KeyCode::KEY_VOLUMEDOWN, Press::Repeat)), Some(HardwareKey::VolumeDown), "held: repeats");
        assert_eq!(device_key(key(KeyCode::KEY_VOLUMEUP, Press::Up)), None);
        assert_eq!(device_key(key(KeyCode::KEY_MUTE, Press::Repeat)), None, "mute toggles once");
        assert_eq!(device_key(key(KeyCode::KEY_A, Press::Down)), None);
    }
}
