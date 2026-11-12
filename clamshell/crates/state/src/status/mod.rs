//! The system as the bar, the sysinfo tab and the Power tab show it: the last status reading, the
//! metrics with a minute of history, the battery's history and what is using it, the time zones and the
//! account. The volume and brightness readings in the status go to [`crate::levels::Levels`], which
//! shows them.

pub mod battery;
pub mod metrics;
pub mod time;

use crate::notifications::{Notification, NotificationId, Urgency};
use battery::{Battery, Group};
use metrics::{History, Metrics};
use time::{TimePage, TimeZones};

/// Battery levels at which a notification warns, over the bottom screen, while discharging. Each warns
/// once until the battery stops discharging. On the charger with the charge held at a limit, it isn't
/// charging but isn't discharging either. UPower acts at 3 % (thor-system's UPower.conf): it hibernates where
/// the system can and powers off where it can't, as on the Thor for now.
const WARN_AT: [u8; 2] = [10, 5];

/// The system's status as system threads read it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Status {
    /// Battery charge 0-100, if there is a battery.
    pub battery: Option<u8>,
    /// On the charger, charging or full.
    pub charging: bool,
    /// On the charger with the battery full, as its firmware says.
    pub full: bool,
    /// On battery, meaning the battery is discharging. False on the charger, whether or not the charge
    /// is held at a limit.
    pub discharging: bool,
    /// The Wi-Fi network joined, as NetworkManager has it, `None` when not connected. The bar and the
    /// Device view both show this one reading.
    pub wifi: Option<crate::radios::wifi::Link>,
    /// Output volume 0-100, if known, and whether it is muted.
    pub volume: Option<u8>,
    pub muted: bool,
    /// The number of the last sound command carried out when these were read (see
    /// [`crate::levels::Levels`]).
    pub sound_seen: u64,
    /// The first backlight's level 0-100 as read, if there is a backlight. It stands for the brightness
    /// until ClamShell sets one (see [`crate::levels::Brightness`]).
    pub brightness: Option<u8>,
}

/// Versions read from the package database; the alternative also requires its installed files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    pub mesa: Option<std::sync::Arc<str>>,
    pub turnip_devel: Option<std::sync::Arc<str>>,
}

#[derive(Debug, Clone, Default)]
pub struct Sys {
    installed: Installed,
    /// The last status reading, as read. The levels that are shown come from [`crate::levels::Levels`].
    status: Status,
    metrics: Metrics,
    history: History,
    battery: Battery,
    /// The time zone and the ones to choose from, as last read.
    time: TimeZones,
    /// The lowest of [`WARN_AT`] warned about since the battery last charged.
    warned: Option<u8>,
    /// The Power tab row whose menu is open (see [`battery`]).
    spender_menu: Option<Group>,
    /// Show clocks in 12-hour format (see [`time`]).
    twelve_hour: bool,
    /// What the time tab shows: its main page, the regions, or a region's zones.
    time_page: TimePage,
}

impl Sys {
    pub(crate) fn new(twelve_hour: bool) -> Sys {
        Sys { twelve_hour, ..Sys::default() }
    }

    /// The installed graphics components, as last read.
    pub fn installed(&self) -> &Installed {
        &self.installed
    }

    pub(crate) fn read_installed(&mut self, installed: Installed) {
        self.installed = installed;
    }

    /// The last status reading. Its volume and mute are as read: the levels shown are
    /// [`crate::levels::Levels`]'s.
    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn metrics(&self) -> &Metrics {
        &self.metrics
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn battery(&self) -> &Battery {
        &self.battery
    }

    pub fn time_zones(&self) -> &TimeZones {
        &self.time
    }

    /// A reading of the battery's history and what is using the machine. A row's menu closes once the
    /// row is gone.
    pub(crate) fn read_battery(&mut self, battery: Battery) {
        self.battery = battery;
        if let Some(group) = &self.spender_menu
            && !self.battery.spenders.iter().any(|s| s.group == *group)
        {
            self.spender_menu = None;
        }
    }

    /// A tab was left: the time tab goes back to its main page, and the Power tab's menu closes.
    pub(crate) fn left_tab(&mut self) {
        self.time_page = TimePage::Main;
        self.spender_menu = None;
    }

    /// A reading of the time zones.
    pub(crate) fn read_time(&mut self, time: TimeZones) {
        self.time = time;
    }

    /// A status reading. What the bar shows of the volume and mute comes from the levels.
    pub(crate) fn read_status(&mut self, status: Status) {
        self.status = status;
    }

    /// Runs after a status reading. Returns a warning when the battery has fallen to one of [`WARN_AT`],
    /// the lower one critical, so it stays until dismissed and wakes the screens. Each replaces the one
    /// before.
    pub(crate) fn battery_warning(&mut self) -> Option<Notification> {
        let Status { battery: Some(level), discharging: true, .. } = self.status else {
            self.warned = None;
            return None;
        };
        let at = WARN_AT.into_iter().filter(|&t| level <= t).min()?;
        if self.warned.is_some_and(|w| w <= at) {
            return None;
        }
        self.warned = Some(at);
        Some(Notification {
            id: NotificationId::Battery,
            app: "ClamShell".to_owned(),
            summary: format!("Battery at {level} %"),
            body: "Plug in the charger: at 3 % the device shuts down.".to_owned(),
            urgency: if at == WARN_AT[1] { Urgency::Critical } else { Urgency::Normal },
            action: None,
            timeout_ms: -1,
        })
    }

    /// A metrics reading. The frame rate comes separately (see [`Sys::frames`]) and is kept, and so is the
    /// GPU load when this reading has none to give (`gpu_held`). The graphs' history takes it only while
    /// the screens are on (`screens_on`): while they are off, the graphs stay as they were and go on from
    /// where they woke, with neither a gap nor zeros for the time off.
    pub(crate) fn read_metrics(&mut self, mut m: Metrics, screens_on: bool) {
        m.fps = self.metrics.fps;
        m.frame_ms = self.metrics.frame_ms;
        if m.gpu_held {
            m.gpu = self.metrics.gpu;
        }
        self.metrics = m;
        if screens_on {
            self.history.push(&m);
        }
    }

    pub(crate) fn frames(&mut self, fps: Option<f32>, frame_ms: Option<f32>) {
        self.metrics.fps = fps;
        self.metrics.frame_ms = frame_ms;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::testkit::*;
    use crate::*;

    use crate::notifications::{NotificationId, Urgency};

    /// The battery's notification a status reading gave, if any. The one before is dismissed first.
    fn warned(s: &mut State, battery: Option<u8>, discharging: bool) -> Option<(String, Urgency)> {
        s.applied(crate::notifications::NotificationEvent::Dismissed(NotificationId::Battery).into());
        s.applied(Reading::Status(Status { battery, discharging, ..Status::default() }).into());
        s.notifications().get(NotificationId::Battery).map(|n| (n.summary.clone(), n.urgency))
    }

    #[test]
    fn the_battery_warns_only_while_discharging() {
        let mut s = state();
        let warns = |s: &mut State, battery, discharging| warned(s, Some(battery), discharging).is_some();
        assert!(!warns(&mut s, 9, false), "on the charger, held at a limit: not charging, not discharging");
        assert!(warns(&mut s, 9, true));
        assert!(!warns(&mut s, 8, true), "once");
        assert!(warns(&mut s, 5, true), "the lower one");
        assert!(!warns(&mut s, 5, false));
        assert!(warns(&mut s, 5, true), "again after the charger");
    }

    /// The warning says the level and what to do; the one at 5 % is critical, so it stays until
    /// dismissed and wakes the screens. A fall past both at once warns once, critically. Each replaces the
    /// one before, and none goes to the bus.
    #[test]
    fn the_battery_warning_says_the_level_and_is_critical_at_5() {
        let mut s = state();
        let notify = |s: &mut State, battery: Option<u8>| warned(s, battery, true);
        assert_eq!(notify(&mut s, Some(11)), None);
        assert_eq!(notify(&mut s, None), None, "no battery");
        assert_eq!(notify(&mut s, Some(10)), Some(("Battery at 10 %".into(), Urgency::Normal)));
        let body = &s.notifications().get(NotificationId::Battery).unwrap().body;
        assert_eq!(body, "Plug in the charger: at 3 % the device shuts down.");
        assert_eq!(notify(&mut s, Some(5)), Some(("Battery at 5 %".into(), Urgency::Critical)));
        assert_eq!(notify(&mut s, Some(4)), None, "once");
        let mut s = state();
        assert_eq!(notify(&mut s, Some(4)), Some(("Battery at 4 %".into(), Urgency::Critical)), "past both at once");
        assert_eq!(notify(&mut s, Some(9)), None, "a higher reading while discharging doesn't warn again");
        // A lower warning replaces the one before.
        let mut s = state();
        let low = |s: &mut State, battery| s.applied(Reading::Status(Status { battery: Some(battery), discharging: true, ..Status::default() }).into());
        low(&mut s, 9);
        low(&mut s, 4);
        assert_eq!(s.notifications().iter().map(|n| n.summary.as_str()).collect::<Vec<_>>(), ["Battery at 4 %"]);
        let fx = s.applied(crate::notifications::NotificationEvent::Dismissed(NotificationId::Battery).into());
        assert!(fx.is_empty() && s.notifications().is_empty(), "ClamShell's own close without a word to the bus: {fx:?}");
    }

    /// The screens off, the metrics' watch is off; on again, it is on. The values and the graphs read
    /// before stay shown throughout: readings while off change the values but add nothing to the
    /// graphs, and a reading without a GPU load keeps the last load, out of its graph.
    #[test]
    fn readings_and_their_graphs_stay_while_the_screens_are_off_and_on_again() {
        use crate::idle::{IdleEvent, Stage};
        use crate::status::metrics::Metrics;
        let mut s = state();
        tap(&mut s, Id::Tab(Tab::Sysinfo));
        s.applied(Event::tick(1000));
        s.applied(Event::Idle(IdleEvent::Watching(true)));
        let reading = |cpu: f32, gpu: Option<f32>| {
            Reading::Metrics(Metrics { cpu: Some(cpu), gpu, gpu_held: gpu.is_none(), mem_total: 8, mem_used: 2, ..Metrics::default() })
        };
        read(&mut s, reading(0.25, Some(0.5)));
        read(&mut s, reading(0.5, Some(0.75)));
        let graphs = |s: &State| {
            let h = s.sys().history();
            (h.cpu.iter().collect::<Vec<_>>(), h.gpu.iter().collect::<Vec<_>>(), h.mem.len())
        };
        let before = graphs(&s);
        assert_eq!(before, (vec![0.25, 0.5], vec![0.5, 0.75], 2));
        let fx = s.applied(Event::tick(1300));
        assert_eq!(s.idle().stage(), Stage::Off);
        assert!(fx.contains(&Effect::Watch(Watch::Metrics, false)), "{fx:?}");
        read(&mut s, reading(0.125, None));
        assert_eq!(graphs(&s), before, "nothing added while off");
        assert_eq!((s.sys().metrics().cpu, s.sys().metrics().gpu), (Some(0.125), Some(0.75)), "the GPU load kept");
        let fx = s.applied(Event::Idle(IdleEvent::DeviceInput));
        assert!(fx.contains(&Effect::Watch(Watch::Metrics, true)), "{fx:?}");
        assert_eq!(graphs(&s), before, "on again: still shown");
        assert_eq!(s.sys().metrics().gpu, Some(0.75));
        // The reading at once on waking has no GPU interval yet; the one soon after has.
        read(&mut s, reading(1.0, None));
        assert_eq!(graphs(&s), (vec![0.25, 0.5, 1.0], vec![0.5, 0.75], 3), "on from where it was");
        assert_eq!(s.sys().metrics().gpu, Some(0.75));
        read(&mut s, reading(1.0, Some(0.25)));
        assert_eq!(graphs(&s).1, vec![0.5, 0.75, 0.25]);
        assert_eq!(s.sys().metrics().gpu, Some(0.25));
    }

    #[test]
    fn the_frame_rate_is_kept_apart_from_the_metrics() {
        let mut s = state();
        tap(&mut s, Id::Tab(Tab::Sysinfo));
        read(&mut s, Reading::Frames { fps: Some(60.0), frame_ms: Some(16.7) });
        assert_eq!(s.sys().metrics().fps, Some(60.0));
        read(&mut s, Reading::Metrics(crate::status::metrics::Metrics::default()));
        assert_eq!(s.sys().metrics().fps, Some(60.0), "the frame rate comes separately");
    }
}
