//! The bar's status: battery, the Wi-Fi network joined (from NetworkManager), volume and brightness.
//! They are read every few seconds while the screens are on, and sent when they change. While the screens
//! are off, only the battery is read, once a minute for its warnings, so `pw-dump` isn't started.

use std::io;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use clamshell_state::{Event, Reading, Status};

use crate::audio::{mixer, sound::Carried};
use crate::display::brightness::Backlights;
use crate::network::wifi;
use crate::os::dbus::Kept;
use crate::os::sys;
use crate::os::worker::{Changed, Quiet, Shown, Worker};
use crate::{Closed, Sink};

/// How often the status is read. Battery and Wi-Fi change slowly, and a volume changed outside ClamShell
/// shows within this time. ClamShell's own controls show their changes at once.
const EVERY: Duration = Duration::from_secs(5);
/// How often only the battery is read while the screens are off.
const UNSEEN_EVERY: Duration = Duration::from_secs(60);

/// Starts the status thread. Its commands say whether the screens are on (see
/// [`clamshell_state::Watch::Status`]).
pub(crate) fn spawn(backlights: Backlights, carried: Carried, sink: impl Sink) -> io::Result<Worker<Shown>> {
    Worker::spawn(clamshell_state::Thread::Status.name(), move |seen| {
        let _ = follow(&backlights, &carried, &sink, seen);
    })
}

fn follow(backlights: &Backlights, carried: &Carried, sink: &impl Sink, commands: &Receiver<Shown>) -> Result<(), Closed> {
    let mut last = Changed::default();
    let mut seen = true;
    let mut nm = Nm::default();
    // While unseen, the battery is read again and the rest stays as last read.
    let mut status = Status::default();
    loop {
        if seen {
            status = read(backlights, carried, &mut nm);
        } else {
            (status.battery, (status.charging, status.full, status.discharging)) = read_battery().unwrap_or((None, (false, false, false)));
        }
        if let Some(changed) = last.offer(status.clone()) {
            sink.send(Event::Reading(Reading::Status(changed)))?;
        }
        match commands.recv_timeout(if seen { EVERY } else { UNSEEN_EVERY }) {
            Ok(Shown(on)) => seen = on,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

/// The status, its volume and mute with the number of the last sound command carried out before they
/// were read.
fn read(backlights: &Backlights, carried: &Carried, nm: &mut Nm) -> Status {
    let (battery, (charging, full, discharging)) = read_battery().unwrap_or((None, (false, false, false)));
    let wifi = nm.link();
    let (sound_seen, read) = mixer::read_volume(carried);
    let (volume, muted) = read.map_or((None, false), |(v, m)| (Some(v), m));
    Status { battery, charging, full, discharging, wifi, volume, muted, sound_seen, brightness: backlights.level() }
}

/// The system's battery: its capacity and what its status says (see [`battery_state`]).
fn read_battery() -> Option<(Option<u8>, (bool, bool, bool))> {
    let dir = sys::system_battery()?;
    let capacity = sys::read::<u8>(dir.join("capacity")).map(|c| c.min(100));
    Some((capacity, battery_state(sys::read::<String>(dir.join("status")).as_deref())))
}

/// From the battery's status: whether it is on the charger, charging or full; whether it is full; and
/// whether it is discharging. Discharging means running on battery, not held at a charge limit on the
/// charger, which reads "Not charging".
fn battery_state(status: Option<&str>) -> (bool, bool, bool) {
    (matches!(status, Some("Charging" | "Full")), status == Some("Full"), status == Some("Discharging"))
}

/// NetworkManager on the system bus, kept between readings.
struct Nm {
    bus: Kept,
    quiet: Quiet,
}

impl Default for Nm {
    fn default() -> Self {
        Nm { bus: Kept::system(), quiet: Quiet::default() }
    }
}

impl Nm {
    /// The network joined, or `None` when there is none or NetworkManager can't be asked (warned about
    /// once, until it answers again).
    fn link(&mut self) -> Option<clamshell_state::radios::wifi::Link> {
        let link = self.bus.get().and_then(wifi::link);
        match link {
            Ok(link) => {
                self.quiet.ok();
                link
            }
            Err(e) => {
                self.bus.failed(&e);
                self.quiet.failed("status: Wi-Fi from NetworkManager", &e);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_battery_is_on_the_charger_and_full() {
        assert_eq!(battery_state(Some("Full")), (true, true, false));
        assert_eq!(battery_state(Some("Charging")), (true, false, false));
        assert_eq!(battery_state(Some("Not charging")), (false, false, false), "held at a limit");
        assert_eq!(battery_state(Some("Discharging")), (false, false, true));
    }
}
