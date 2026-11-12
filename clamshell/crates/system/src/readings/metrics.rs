//! Reads the system's metrics for the sysinfo mode: CPU load (total and per core) and frequency, GPU
//! load and frequency, temperatures, memory and battery power. They are read once a second while they
//! can be seen, meaning the sysinfo or Power tab is open, ClamShell's view is on the bottom screen and
//! the screens are on. Otherwise they are read every five seconds, which keeps the graphs' history at a
//! coarser rate. While the screens are off nothing is read: the graphs add nothing then, and the
//! battery's and the thermal zones' files wake the CPU and the firmware behind them.
//!
//! Shown again, or with the screens back on, they are read at once and once more a quarter of a second
//! later, so the loads, which are rates over the interval between readings, are of now within a moment.
//!
//! Every source is optional, and what a machine lacks stays `None`. The sources are /proc/stat,
//! /proc/meminfo, cpufreq, hwmon and thermal zones, amdgpu on a desktop or devfreq for the Thor's Adreno,
//! and the battery's power supply.
//!
//! GPU load comes from amdgpu's busy file where there is one. Otherwise, as for the Thor's Adreno, it is
//! the GPU time of every DRM client over the interval (see [`crate::os::drm`]), which walks every
//! process's descriptors: it is read only while the metrics can be seen, and the hidden history has no
//! GPU load then.

use std::io;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use clamshell_state::status::metrics::{MAX_CORES, Metrics};
use clamshell_state::{Event, Reading};

use crate::os::worker::{Next, Worker};
use crate::os::{drm, sys, worker};
use crate::{Closed, Sink};

/// How often the metrics are read while they can be seen, and otherwise. While hidden, the graphs keep
/// a coarser history at less cost.
const SHOWN_EVERY: Duration = Duration::from_secs(1);
const HIDDEN_EVERY: Duration = Duration::from_secs(5);
/// Once they can be seen again, they are read at once and then again after this, rather than a second
/// later: the loads are rates over the interval between two readings, and the GPU's per-client fallback
/// has no interval until its second sample.
const AGAIN_AFTER: Duration = Duration::from_millis(250);

/// What the metrics thread is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    /// Whether the metrics are shown (the sysinfo or Power tab): read every second, else every five.
    Shown(bool),
    /// Whether the screens are on ([`clamshell_state::Watch::Status`]). While they are off nothing is read.
    Screens(bool),
}

/// Starts the metrics thread. Its commands say whether the metrics can be seen and whether the screens
/// are on; they are read at once when either comes.
pub(crate) fn spawn(sink: impl Sink) -> io::Result<Worker<Command>> {
    Worker::spawn(clamshell_state::Thread::Metrics.name(), move |commands| {
        let _ = follow(&sink, commands);
    })
}

/// Reads and sends the metrics as [`Pace`] says, until the UI is gone. Commands that wait together are
/// taken together, so the screens and a tab coming back at once read once.
fn follow(sink: &impl Sink, commands: &Receiver<Command>) -> Result<(), Closed> {
    let mut previous = read_cpu_times();
    let mut gpu = GpuTimes::default();
    let mut pace = Pace::default();
    let mut wait = pace.next();
    loop {
        match worker::next(commands, wait) {
            Next::Command(command) => {
                pace.take(command);
                while let Ok(command) = commands.try_recv() {
                    pace.take(command);
                }
            }
            Next::Elapsed => {}
            Next::Disconnected => return Ok(()),
        }
        if !pace.screens {
            wait = pace.next();
            continue;
        }
        let now = read_cpu_times();
        let mut m = read(&previous, &now);
        (m.gpu, m.gpu_held) = match gpu.load(m.gpu, pace.shown, gpu_time) {
            Gpu::Load(load) => (Some(load), false),
            Gpu::Missing => (None, false),
            Gpu::Unread => (None, true),
        };
        sink.send(Event::Reading(Reading::Metrics(m)))?;
        previous = now;
        wait = pace.next();
    }
}

/// When the next reading is due. A command reads at once, unless the screens are off; shown again after
/// being hidden, or with the screens back on, the reading after that comes [`AGAIN_AFTER`] later, and then
/// every [`SHOWN_EVERY`]. Hidden, every [`HIDDEN_EVERY`]. With the screens off, none.
#[derive(Debug)]
struct Pace {
    shown: bool,
    /// The screens are on, as they are at the start.
    screens: bool,
    again: bool,
}

impl Default for Pace {
    fn default() -> Self {
        Pace { shown: false, screens: true, again: false }
    }
}

impl Pace {
    fn take(&mut self, command: Command) {
        match command {
            Command::Shown(shown) => {
                self.again |= shown && !self.shown;
                self.shown = shown;
            }
            Command::Screens(on) => {
                self.again |= on && !self.screens;
                self.screens = on;
            }
        }
    }

    /// The wait after a reading, or after a command with the screens off.
    fn next(&mut self) -> Option<Duration> {
        if !self.screens {
            return None;
        }
        Some(match (std::mem::take(&mut self.again), self.shown) {
            (true, _) => AGAIN_AFTER,
            (false, true) => SHOWN_EVERY,
            (false, false) => HIDDEN_EVERY,
        })
    }
}

/// The GPU's load in one reading.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Gpu {
    Load(f32),
    /// This machine gives none.
    Missing,
    /// None this time: hidden, or the fallback's interval isn't valid yet. The state keeps the last.
    Unread,
}

/// The per-client fallback's last sample. A direct busy reading discards that baseline so a source
/// disappearing starts a fresh interval rather than comparing counters across the gap.
#[derive(Default)]
struct GpuTimes(Option<(u64, Instant)>);

impl GpuTimes {
    /// The GPU's load: `busy` where the GPU says it, else from the clients' times `scan` gives, over the
    /// interval since the last. The scan is costly, so it is made only while `shown`; hidden, the
    /// baseline is dropped and the first interval once shown again seeds a new one.
    fn load(&mut self, busy: Option<f32>, shown: bool, scan: impl FnOnce() -> Option<(u64, Instant)>) -> Gpu {
        if let Some(busy) = busy {
            self.0 = None;
            return Gpu::Load(busy);
        }
        if !shown {
            self.0 = None;
            return Gpu::Unread;
        }
        let Some((t1, i1)) = scan() else {
            self.0 = None;
            return Gpu::Missing;
        };
        let Some((t0, i0)) = self.0.replace((t1, i1)) else {
            return Gpu::Unread;
        };
        let wall = i1.checked_duration_since(i0).map_or(0.0, |d| d.as_nanos() as f64);
        // Exiting clients can lower the total. Keep the new baseline but report no load then.
        if t1 >= t0 && wall > 0.0 { Gpu::Load(((t1 - t0) as f64 / wall).clamp(0.0, 1.0) as f32) } else { Gpu::Unread }
    }
}

fn gpu_time() -> Option<(u64, Instant)> {
    drm::total_ns().map(|t| (t, Instant::now()))
}

/// (busy, total) jiffies for the whole CPU, then for each core.
type CpuTimes = Vec<(u64, u64)>;

fn read_cpu_times() -> CpuTimes {
    sys::text("/proc/stat").map(|s| parse_proc_stat(&s)).unwrap_or_default()
}

/// The busy and total time of each `cpu` line in /proc/stat. Busy is everything but idle and iowait.
fn parse_proc_stat(text: &str) -> CpuTimes {
    text.lines()
        .filter(|l| l.starts_with("cpu"))
        .map(|l| {
            let fields: Vec<u64> =
                l.split_whitespace().skip(1).filter_map(|f| f.parse().inspect_err(|e| log::debug!("metrics: /proc/stat: {f:?}: {e}")).ok()).collect();
            let total: u64 = fields.iter().sum();
            let idle = fields.get(3).copied().unwrap_or(0) + fields.get(4).copied().unwrap_or(0);
            (total.saturating_sub(idle), total)
        })
        .collect()
}

fn load((busy0, total0): (u64, u64), (busy1, total1): (u64, u64)) -> Option<f32> {
    let total = total1.checked_sub(total0).filter(|&t| t > 0)?;
    Some((busy1.saturating_sub(busy0) as f32 / total as f32).clamp(0.0, 1.0))
}

/// MemTotal, MemAvailable, SwapTotal, SwapFree from /proc/meminfo, in bytes.
fn parse_meminfo(text: &str) -> (u64, u64, u64, u64) {
    let field = |name: &str| {
        text.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().inspect_err(|e| log::debug!("metrics: /proc/meminfo: {name} {v:?}: {e}")).ok())
            .map_or(0, |kb| kb * 1024)
    };
    (field("MemTotal:"), field("MemAvailable:"), field("SwapTotal:"), field("SwapFree:"))
}

/// The current GPU clock in MHz, from amdgpu's level list ("1: 1800Mhz *").
fn parse_dpm_clock(text: &str) -> Option<u32> {
    let line = text.lines().find(|l| l.trim_end().ends_with('*'))?;
    let clock = line.split_whitespace().find(|w| w.to_ascii_lowercase().ends_with("mhz"))?;
    clock.get(..clock.len() - 3)?.parse().inspect_err(|e| log::debug!("metrics: pp_dpm_sclk: {clock:?}: {e}")).ok()
}

fn read(previous: &CpuTimes, now: &CpuTimes) -> Metrics {
    // CPU load: the first line is the total, then one per core.
    let mut m = Metrics { cpu: previous.first().zip(now.first()).and_then(|(a, b)| load(*a, *b)), ..Metrics::default() };
    let cores = previous.iter().zip(now.iter()).skip(1).take(MAX_CORES);
    for (slot, (a, b)) in m.cores.iter_mut().zip(cores) {
        *slot = load(*a, *b).unwrap_or(0.0);
        m.core_count += 1;
    }
    m.cpu_mhz =
        (0..256).map_while(|i| sys::read::<f64>(format!("/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq"))).map(|khz| (khz / 1000.0) as u32).max();

    (m.gpu, m.gpu_mhz) = read_gpu();

    // Temperatures: hwmon chips by name and thermal zones by type, taking the hottest of each kind.
    let hottest = |slot: &mut Option<f32>, millideg: f64| {
        let c = (millideg / 1000.0) as f32;
        if c > -40.0 && c < 150.0 && slot.is_none_or(|t| c > t) {
            *slot = Some(c);
        }
    };
    for chip in sys::entries("/sys/class/hwmon") {
        let name = sys::read::<String>(chip.join("name")).unwrap_or_default();
        if name == "pwmfan" {
            m.fan_rpm = sys::read(chip.join("fan1_input"));
            continue;
        }
        let kind = match name.as_str() {
            "k10temp" | "coretemp" | "zenpower" | "cpu_thermal" => &mut m.cpu_temp,
            "amdgpu" | "nouveau" | "gpu_thermal" => &mut m.gpu_temp,
            _ => continue,
        };
        // temp1 is the package (Tctl) or the GPU edge on these chips.
        if let Some(t) = sys::read::<f64>(chip.join("temp1_input")) {
            hottest(kind, t);
        }
    }
    for zone in sys::entries("/sys/class/thermal") {
        let kind = sys::text(zone.join("type")).unwrap_or_default().to_ascii_lowercase();
        let Some(t) = sys::read::<f64>(zone.join("temp")) else {
            continue;
        };
        if kind.contains("cpu") {
            hottest(&mut m.cpu_temp, t);
        } else if kind.contains("gpu") {
            hottest(&mut m.gpu_temp, t);
        }
    }

    // Memory.
    if let Some(text) = sys::text("/proc/meminfo") {
        let (total, available, swap_total, swap_free) = parse_meminfo(&text);
        m.mem_total = total;
        m.mem_used = total.saturating_sub(available);
        m.swap_used = swap_total.saturating_sub(swap_free);
    }

    // Battery power and time left.
    if let Some(dir) = sys::system_battery() {
        let number = |name: &str| sys::read::<f64>(dir.join(name));
        let watts = number("power_now").map(|uw| uw / 1e6).or_else(|| Some(number("current_now")?.abs() * number("voltage_now")? / 1e12));
        let discharging = sys::read::<String>(dir.join("status")).as_deref() == Some("Discharging");
        m.power_w = watts.map(|w| if discharging { w as f32 } else { -(w as f32) });
        if discharging && let Some(w) = watts.filter(|&w| w > 0.1) {
            let wh = number("energy_now").map(|uwh| uwh / 1e6).or_else(|| Some(number("charge_now")? * number("voltage_now")? / 1e12));
            m.minutes_left = wh.map(|wh| (wh / w * 60.0) as u32);
        }
    }
    m
}

/// The direct GPU load and clock, where the kernel exposes them.
fn read_gpu() -> (Option<f32>, Option<u32>) {
    let mut m = Metrics::default();
    // GPU: amdgpu on a desktop, or else a devfreq device named like a GPU (Adreno's is 3d00000.gpu).
    for card in sys::entries("/sys/class/drm") {
        let device = card.join("device");
        if let Some(busy) = sys::read::<f64>(device.join("gpu_busy_percent")) {
            m.gpu = Some((busy / 100.0) as f32);
            m.gpu_mhz = sys::text(device.join("pp_dpm_sclk")).as_deref().and_then(parse_dpm_clock);
            break;
        }
    }
    if m.gpu_mhz.is_none() {
        m.gpu_mhz = sys::entries("/sys/class/devfreq")
            .into_iter()
            .find(|d| d.file_name().is_some_and(|n| n.to_string_lossy().contains("gpu")))
            .and_then(|d| sys::read::<f64>(d.join("cur_freq")))
            .map(|hz| (hz / 1e6) as u32);
    }

    (m.gpu, m.gpu_mhz)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_direct_gpu_reading_never_scans_processes_and_clears_the_fallback() {
        let mut gpu = GpuTimes::default();
        let at = Instant::now();
        assert_eq!(gpu.load(None, true, || Some((100, at))), Gpu::Unread);
        let scanned = std::cell::Cell::new(false);
        for busy in [0.0, 0.5, 1.0] {
            assert_eq!(
                gpu.load(Some(busy), true, || {
                    scanned.set(true);
                    Some((200, at))
                }),
                Gpu::Load(busy)
            );
        }
        assert!(!scanned.get());
        assert_eq!(gpu.load(None, true, || Some((900, at + Duration::from_secs(10)))), Gpu::Unread, "a lost direct source seeds a new baseline");
        assert_eq!(gpu.load(None, true, || Some((500_000_900, at + Duration::from_secs(11)))), Gpu::Load(0.5));
    }

    #[test]
    fn gpu_fallback_handles_missing_reset_and_repeated_samples() {
        let mut gpu = GpuTimes::default();
        let at = Instant::now();
        assert_eq!(gpu.load(None, true, || None), Gpu::Missing);
        assert_eq!(gpu.load(None, true, || Some((100, at))), Gpu::Unread, "a first interval");
        assert_eq!(gpu.load(None, false, || panic!("no scan while hidden")), Gpu::Unread);
        assert_eq!(gpu.load(None, true, || Some((100, at))), Gpu::Unread, "shown again: a new baseline");
        assert_eq!(gpu.load(None, true, || Some((100, at))), Gpu::Unread, "no elapsed time");
        assert_eq!(gpu.load(None, true, || Some((250_000_100, at + Duration::from_secs(1)))), Gpu::Load(0.25));
        assert_eq!(gpu.load(None, true, || Some((5, at + Duration::from_secs(2)))), Gpu::Unread, "a client exited");
        assert_eq!(gpu.load(None, true, || Some((500_000_005, at + Duration::from_secs(3)))), Gpu::Load(0.5));
        assert_eq!(gpu.load(None, true, || None), Gpu::Missing);
        assert_eq!(gpu.load(None, true, || Some((900, at + Duration::from_secs(4)))), Gpu::Unread, "missing counters reset the interval");
        assert_eq!(gpu.load(None, true, || Some((2_000_000_900, at + Duration::from_secs(5)))), Gpu::Load(1.0), "load is clamped");
    }

    /// Shown again, a reading comes at once (the command) and the next after AGAIN_AFTER, then every
    /// second; a repeated command doesn't hurry it again, and hidden it is every five seconds.
    #[test]
    fn shown_again_the_second_reading_comes_soon() {
        let mut pace = Pace::default();
        assert_eq!(pace.next(), Some(HIDDEN_EVERY));
        pace.take(Command::Shown(true));
        assert_eq!([pace.next(), pace.next(), pace.next()], [AGAIN_AFTER, SHOWN_EVERY, SHOWN_EVERY].map(Some));
        pace.take(Command::Shown(true));
        assert_eq!(pace.next(), Some(SHOWN_EVERY), "already shown");
        pace.take(Command::Shown(false));
        assert_eq!(pace.next(), Some(HIDDEN_EVERY));
        pace.take(Command::Shown(true));
        assert_eq!(pace.next(), Some(AGAIN_AFTER));
    }

    /// With the screens off nothing is due, shown or not; back on, the next reading comes soon, then as
    /// shown or hidden says.
    #[test]
    fn with_the_screens_off_nothing_is_read() {
        let mut pace = Pace::default();
        pace.take(Command::Screens(false));
        assert_eq!(pace.next(), None);
        pace.take(Command::Shown(false));
        assert_eq!(pace.next(), None, "a command doesn't read with the screens off");
        pace.take(Command::Screens(true));
        assert_eq!([pace.next(), pace.next()], [Some(AGAIN_AFTER), Some(HIDDEN_EVERY)]);
        pace.take(Command::Screens(true));
        assert_eq!(pace.next(), Some(HIDDEN_EVERY), "already on");
    }

    /// Through the thread: hidden, nothing comes for five seconds; shown, the first reading comes at
    /// once and the second after AGAIN_AFTER, not a second later.
    #[test]
    fn the_thread_reads_at_once_when_shown_and_again_soon_after() {
        let (events, received) = std::sync::mpsc::channel();
        let (commands, taken) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || follow(&events, &taken));
        let reading = |within: Duration| match received.recv_timeout(within) {
            Ok(Event::Reading(Reading::Metrics(m))) => Some(m),
            Ok(other) => panic!("{other:?}"),
            Err(_) => None,
        };
        assert!(reading(Duration::from_millis(300)).is_none(), "hidden: none yet");
        let start = Instant::now();
        commands.send(Command::Shown(true)).unwrap();
        assert!(reading(Duration::from_millis(200)).is_some(), "at once");
        assert!(reading(Duration::from_millis(800)).is_some(), "soon after");
        let second = start.elapsed();
        assert!(second >= AGAIN_AFTER && second < SHOWN_EVERY, "{second:?}");
        drop(commands);
        thread.join().unwrap().unwrap();
    }

    /// Through the thread: with the screens off, no reading comes, not even for a command; back on, one
    /// comes at once and the next soon after; the screens and the tab coming back together read once.
    #[test]
    fn the_thread_reads_nothing_while_the_screens_are_off() {
        let (events, received) = std::sync::mpsc::channel();
        let (commands, taken) = std::sync::mpsc::channel();
        commands.send(Command::Screens(false)).unwrap();
        let thread = std::thread::spawn(move || follow(&events, &taken));
        let reading = |within: Duration| match received.recv_timeout(within) {
            Ok(Event::Reading(Reading::Metrics(m))) => Some(m),
            Ok(other) => panic!("{other:?}"),
            Err(_) => None,
        };
        commands.send(Command::Shown(false)).unwrap();
        assert!(reading(Duration::from_millis(300)).is_none(), "screens off: none");
        let start = Instant::now();
        commands.send(Command::Screens(true)).unwrap();
        commands.send(Command::Shown(true)).unwrap();
        assert!(reading(Duration::from_millis(200)).is_some(), "at once");
        assert!(reading(Duration::from_millis(800)).is_some(), "soon after");
        let second = start.elapsed();
        assert!(second >= AGAIN_AFTER && second < SHOWN_EVERY, "one reading for both commands, then the next soon: {second:?}");
        drop(commands);
        thread.join().unwrap().unwrap();
    }

    #[test]
    fn cpu_load_from_two_readings() {
        let a = parse_proc_stat("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 50 0 50 350 50 0 0 0 0 0\n");
        let b = parse_proc_stat("cpu  200 0 200 900 100 0 0 0 0 0\ncpu0 150 0 50 350 50 0 0 0 0 0\n");
        assert_eq!(a.len(), 2);
        // Total: busy +200 of +400.
        assert_eq!(load(a[0], b[0]), Some(0.5));
        // Core 0: busy +100 of +100.
        assert_eq!(load(a[1], b[1]), Some(1.0));
    }

    #[test]
    fn meminfo_in_bytes() {
        let text = "MemTotal:       1000 kB\nMemFree: 1 kB\nMemAvailable:    400 kB\nSwapTotal: 100 kB\nSwapFree: 60 kB\n";
        assert_eq!(parse_meminfo(text), (1_024_000, 409_600, 102_400, 61_440));
    }

    #[test]
    fn amdgpu_current_clock() {
        assert_eq!(parse_dpm_clock("0: 500Mhz\n1: 1800Mhz *\n2: 2400Mhz\n"), Some(1800));
        assert_eq!(parse_dpm_clock("S: 19Mhz *\n"), Some(19));
        assert_eq!(parse_dpm_clock("0: 500Mhz\n"), None);
    }

    #[test]
    fn reads_this_machine_without_failing() {
        let a = read_cpu_times();
        std::thread::sleep(Duration::from_millis(50));
        let m = read(&a, &read_cpu_times());
        eprintln!("{m:?}");
        assert!(m.mem_total > 0);
    }
}
