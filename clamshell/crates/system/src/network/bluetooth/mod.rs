//! Bluetooth through BlueZ on the system bus. The adapter and its devices are read every few seconds, or
//! every second while the Bluetooth tab is open, and sent as [`Reading::Bluetooth`] when they change.
//! While the tab is open, it also looks for new devices. While the screens are off they aren't read,
//! since nothing shows them, and each reading wakes BlueZ and the bus too; they are read at once when
//! the screens come back.
//!
//! Connecting a new device pairs, trusts and connects it. For the pairing, an agent is registered as
//! DisplayYesNo (see [`bluez::agent`]): a keyboard is shown the code to type, a device with a screen the
//! code to compare, and headphones and controllers pair without one. It is unregistered afterwards, so a
//! desktop's own agent otherwise stays the default. Connecting, and pairing, which can take long,
//! run on a worker of their own, so the list, the radio's switch and leaving the tab don't wait for it.
//! Every call has a time limit.

mod bluez;

use std::fmt;
use std::io;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use clamshell_state::radios::bluetooth::{self, Action, Bluetooth, Command, Device, Kind, Problem, Reason};
use clamshell_state::{Event, Reading};

use crate::os::dbus::{self, Bus, Path, Props};
use crate::os::worker::{self, Changed, Ended, Next, Service, Worker, lost_on};
use crate::{Closed, Sink};
use bluez::{ADAPTER, AGENT_MANAGER, AGENT_PATH, DEVICE, ManagedObjects, SERVICE, device_path};

const READ_WATCHING: Duration = Duration::from_secs(1);
const READ_IDLE: Duration = Duration::from_secs(5);
/// How long a call may take. Pairing waits for the device, and BlueZ gives up within about half a minute.
const CALL_LIMIT: Duration = Duration::from_secs(45);
/// How long to wait before trying BlueZ again.
const RETRY: Duration = Duration::from_secs(10);

/// What this thread is asked: to watch, looking for devices, while the Bluetooth tab is open, and to
/// carry out the state's commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
    Watch(bool),
    /// Whether the screens are on ([`clamshell_state::Watch::Status`]).
    Screens(bool),
    Do(Command),
}

impl Request {
    fn action(&self) -> Action {
        match self {
            Request::Watch(_) | Request::Screens(_) => Action::Watch,
            Request::Do(command) => command.action(),
        }
    }
}

#[derive(Debug)]
enum Error {
    Bus(dbus::Error),
    /// The connecting worker couldn't be started, or has ended.
    Worker(io::Error),
    NoAdapter,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Bus(e) => write!(f, "{e}"),
            Error::Worker(e) => write!(f, "the connecting worker: {e}"),
            Error::NoAdapter => write!(f, "no adapter"),
        }
    }
}

impl From<dbus::Error> for Error {
    fn from(e: dbus::Error) -> Self {
        Error::Bus(e)
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Worker(e)
    }
}

lost_on!(Error: dbus::Error, io::Error);

/// What went wrong doing `action`, for the screen.
fn failure(action: Action, e: &Error) -> Problem {
    // BlueZ's errors look like "org.bluez.Error.AuthenticationFailed: ...".
    let reason = match e {
        Error::Bus(dbus::Error::Method { name, message }) if message.is_empty() => name.trim_start_matches("org.bluez.Error.").to_owned(),
        Error::Bus(dbus::Error::Method { message, .. }) => message.clone(),
        other => other.to_string(),
    };
    Problem { action, reason: Reason::Bus(reason) }
}

/// How long to wait between readings: every second while watching, every few seconds with the screens
/// on, and with them off not at all.
fn read_every(watching: bool, screens: bool) -> Option<Duration> {
    if watching { Some(READ_WATCHING) } else { screens.then_some(READ_IDLE) }
}

/// What this thread keeps between reads and across reconnecting. It is shared with the connecting worker.
#[derive(Default)]
struct BtState {
    watching: bool,
    /// The screens are off, so nothing is read unless watching.
    screens_off: bool,
    busy: Option<String>,
    error: Option<Problem>,
    /// The code the device being paired wants typed on it (see [`bluez::agent`]).
    code: Option<clamshell_state::radios::bluetooth::PairingCode>,
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<BtState>>);

impl Shared {
    fn lock(&self) -> MutexGuard<'_, BtState> {
        crate::os::lock(&self.0)
    }
}

pub(crate) fn spawn(sink: impl Sink) -> io::Result<Worker<Request>> {
    let mut thread = BtThread { sink, shared: Shared::default() };
    Worker::spawn(clamshell_state::Thread::Bluetooth.name(), move |commands| worker::supervise(&mut thread, commands, RETRY))
}

struct BtThread<S> {
    sink: S,
    shared: Shared,
}

/// A connection to BlueZ, and the worker that connects devices.
struct Session {
    bus: Bus,
    connecting: Worker<String>,
}

impl Session {
    fn adapter(&mut self) -> Result<Path<'static>, Error> {
        adapter_path(&mut self.bus)
    }

    /// Starts or stops looking for devices. It is fine if it is already doing so.
    fn discover(&mut self, on: bool) {
        let method = if on { "StartDiscovery" } else { "StopDiscovery" };
        match self.adapter() {
            Ok(adapter) => {
                if let Err(e) = self.bus.call::<()>(SERVICE, &adapter, ADAPTER, method, ()) {
                    log::debug!("bluetooth: {method}: {e}");
                }
            }
            Err(e) => log::debug!("bluetooth: {method}: {e}"),
        }
    }
}

/// A connection to the system bus, with calls limited to [`CALL_LIMIT`].
fn system() -> dbus::Result<Bus> {
    Ok(Bus::system()?.with_timeout(CALL_LIMIT))
}

/// Every object BlueZ has.
fn managed_objects(bus: &mut Bus) -> dbus::Result<ManagedObjects> {
    let (objects,): (ManagedObjects,) = bus.call(SERVICE, "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", ())?;
    Ok(objects)
}

/// The adapter's object path.
fn adapter_path(bus: &mut Bus) -> Result<Path<'static>, Error> {
    let all = managed_objects(bus)?;
    first_adapter(&all).map(|(path, _)| path.clone()).ok_or(Error::NoAdapter)
}

/// The adapter used. With several, such as a USB dongle besides the built-in one, it is always the one
/// with the lowest path (hci0 before hci1), since BlueZ lists them in no particular order.
fn first_adapter(objects: &ManagedObjects) -> Option<(&Path<'static>, Props<'_>)> {
    objects.iter().filter_map(|(path, ifaces)| ifaces.get(ADAPTER).map(|props| (path, Props(props)))).min_by(|a, b| (**a.0).cmp(&**b.0))
}

/// Connects the devices it is sent, one at a time, pairing and trusting a new device first. Meanwhile it
/// shows which device in `busy`, and what went wrong in `error`. It has a connection of its own, which
/// serves the pairing agent.
fn connecting_worker(shared: Shared) -> io::Result<Worker<String>> {
    Worker::spawn(clamshell_state::Thread::BluetoothConnect.name(), move |addresses: &Receiver<String>| {
        let mut bus: Option<Bus> = None;
        // Started again after a panic, the connection that was under way has ended.
        shared.lock().busy = None;
        for address in addresses {
            shared.lock().busy = Some(address.clone());
            let connected = match bus.take().map_or_else(system, Ok) {
                Ok(mut b) => {
                    let codes = shared.clone();
                    b.serve(Box::new(move |call| bluez::agent(call, &mut |code| codes.lock().code = code)));
                    let connected = connect(&mut b, &address);
                    bus = Some(b);
                    connected
                }
                Err(e) => Err(e.into()),
            };
            if let Err(e) = connected {
                log::warn!("bluetooth: connecting {address}: {e}");
                if let Error::Bus(e) = &e
                    && e.is_bus_failure()
                {
                    bus = None;
                }
                shared.lock().error = Some(failure(Action::Connect, &e));
            }
            (shared.lock().busy, shared.lock().code) = (None, None);
        }
    })
}

fn connect(bus: &mut Bus, address: &str) -> Result<(), Error> {
    let adapter = adapter_path(bus)?;
    let device = device_path(&adapter, address);
    if !bus.get::<bool>(SERVICE, &device, DEVICE, "Paired")? {
        pair(bus, &device)?;
        bus.set(SERVICE, &device, DEVICE, "Trusted", true)?;
    }
    bus.call::<()>(SERVICE, &device, DEVICE, "Connect", ())?;
    log::info!("bluetooth: connected {address}");
    Ok(())
}

/// Pairs, with our agent registered for the time it takes. The connection serves the agent, and BlueZ
/// asks it while the pairing call waits.
fn pair(bus: &mut Bus, device: &str) -> dbus::Result<()> {
    let agent = Path::from(AGENT_PATH);
    // A screen to show a code on, and (by its yes) a way to confirm one: so a keyboard that wants a code
    // typed on it can be paired, and a device without either still pairs without one.
    bus.call::<()>(SERVICE, "/org/bluez", AGENT_MANAGER, "RegisterAgent", (agent.clone(), "DisplayYesNo"))?;
    let paired = bus.call::<()>(SERVICE, device, DEVICE, "Pair", ());
    if let Err(e) = bus.call::<()>(SERVICE, "/org/bluez", AGENT_MANAGER, "UnregisterAgent", (agent,)) {
        log::warn!("bluetooth: unregistering the pairing agent: {e}");
    }
    paired
}

/// Whether object `path` is under adapter `adapter`'s path (`/org/bluez/hci1/dev_…` under
/// `/org/bluez/hci1`, but not under `/org/bluez/hci10`'s).
fn of_adapter(path: &str, adapter: &str) -> bool {
    path.strip_prefix(adapter).is_some_and(|rest| rest.starts_with('/'))
}

/// The first adapter and its devices; devices without a name are left out unless paired.
fn read(objects: &ManagedObjects, state: &BtState) -> Bluetooth {
    let adapter = first_adapter(objects);
    let Some((adapter_path, adapter)) = adapter else {
        return Bluetooth { error: state.error.clone(), ..Bluetooth::default() };
    };
    let mut devices: Vec<Device> = objects
        .iter()
        .filter(|(path, _)| of_adapter(path, adapter_path))
        .filter_map(|(_, ifaces)| ifaces.get(DEVICE).map(Props))
        .filter_map(|props| {
            let name = props.str("Name");
            let paired = props.flag("Paired");
            if name.is_none() && !paired {
                return None;
            }
            Some(Device {
                address: props.str("Address")?,
                name: name.or_else(|| props.str("Alias")).unwrap_or_default(),
                kind: Kind::from_icon(&props.str("Icon").unwrap_or_default()),
                paired,
                connected: props.flag("Connected"),
            })
        })
        .collect();
    bluetooth::sort(&mut devices);
    Bluetooth { present: true, on: adapter.flag("Powered"), devices, busy: state.busy.clone(), error: state.error.clone(), code: state.code.clone() }
}

impl<S: Sink> BtThread<S> {
    fn send(&self, bt: Bluetooth) -> Result<(), Closed> {
        self.sink.send(Event::Reading(Reading::Bluetooth(bt)))
    }

    /// Carries out a request. Every request except connecting and watching needs the adapter and fails
    /// without one. Connecting is done by the worker, which finds the adapter itself.
    fn apply(&self, s: &mut Session, request: &Request) -> Result<(), Error> {
        match request {
            Request::Do(Command::Connect(address)) => {
                s.connecting.try_send(address.clone()).map_err(|_| io::Error::other("it has ended"))?;
            }
            // Without an adapter (a desktop without Bluetooth) there is nothing to look with, which is no
            // problem: watching is noted all the same, so that it ends.
            Request::Watch(on) => {
                self.shared.lock().watching = *on;
                s.discover(*on);
            }
            Request::Screens(on) => self.shared.lock().screens_off = !*on,
            Request::Do(Command::Power(on)) => {
                let adapter = s.adapter()?;
                s.bus.set(SERVICE, &adapter, ADAPTER, "Powered", *on)?;
            }
            Request::Do(Command::Disconnect(address)) => {
                let device = device_path(&s.adapter()?, address);
                s.bus.call::<()>(SERVICE, &device, DEVICE, "Disconnect", ())?;
            }
            Request::Do(Command::Forget(address)) => {
                let adapter = s.adapter()?;
                let device = Path::from(device_path(&adapter, address));
                s.bus.call::<()>(SERVICE, &adapter, ADAPTER, "RemoveDevice", (device,))?;
                log::info!("bluetooth: forgot {address}");
            }
        }
        Ok(())
    }
}

impl<S: Sink> Service for BtThread<S> {
    type Command = Request;
    type Session = Session;
    type Error = Error;
    const THREAD: clamshell_state::Thread = clamshell_state::Thread::Bluetooth;

    fn connect(&mut self) -> Result<Session, Error> {
        let mut bus = system()?;
        // Check that BlueZ is there.
        managed_objects(&mut bus)?;
        let connecting = connecting_worker(self.shared.clone())?;
        Ok(Session { bus, connecting })
    }

    /// Reads every few seconds, or every second while watching, and carries out requests until BlueZ
    /// fails or goes away.
    fn run_while_up(&mut self, mut s: Session, commands: &Receiver<Request>) -> Result<(), Ended<Error>> {
        let mut last = Changed::default();
        // After a reconnect, discovery resumes if it was on.
        if self.shared.lock().watching {
            s.discover(true);
        }
        loop {
            let bt = read(&managed_objects(&mut s.bus)?, &self.shared.lock());
            if let Some(bt) = last.offer(bt) {
                self.send(bt)?;
            }
            let every = {
                let shared = self.shared.lock();
                read_every(shared.watching, !shared.screens_off)
            };
            match worker::next(commands, every) {
                // Not an attempt at anything: an error shown stays.
                Next::Command(Request::Screens(on)) => self.shared.lock().screens_off = !on,
                Next::Command(request) => {
                    // A new attempt clears the previous error.
                    self.shared.lock().error = None;
                    match self.apply(&mut s, &request) {
                        Ok(()) => {}
                        // Without its worker, connecting can't go on.
                        Err(e @ Error::Worker(_)) => return Err(Ended::Lost(e)),
                        Err(e) => {
                            log::warn!("bluetooth: {request:?}: {e}");
                            self.shared.lock().error = Some(failure(request.action(), &e));
                        }
                    }
                }
                Next::Elapsed => {}
                Next::Disconnected => return Ok(()),
            }
        }
    }

    /// Watching is remembered. Anything else can't be done, and an error says so.
    fn command_while_down(&mut self, request: Request) -> Result<(), Closed> {
        if let Request::Watch(on) = request {
            self.shared.lock().watching = on;
            return Ok(());
        }
        if let Request::Screens(on) = request {
            self.shared.lock().screens_off = !on;
            return Ok(());
        }
        let error = Problem { action: request.action(), reason: Reason::Unavailable };
        self.shared.lock().error = Some(error.clone());
        self.send(Bluetooth { error: Some(error), ..Bluetooth::default() })
    }

    fn unavailable(&mut self, _: &Error) -> Result<(), Closed> {
        let error = self.shared.lock().error.clone();
        self.send(Bluetooth { error, ..Bluetooth::default() })
    }

    /// Without BlueZ on the bus, because the machine has no Bluetooth, there is nothing to warn about.
    fn expected(e: &Error) -> bool {
        matches!(e, Error::Bus(e) if e.is_absent())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Watching reads every second, the screens on every few seconds, and the screens off not at all.
    #[test]
    fn nothing_is_read_while_the_screens_are_off() {
        assert_eq!(read_every(true, true), Some(READ_WATCHING));
        assert_eq!(read_every(false, true), Some(READ_IDLE));
        assert_eq!(read_every(false, false), None);
        assert_eq!(read_every(true, false), Some(READ_WATCHING), "the tab can't be watched with them off, but would be read");
    }

    /// BlueZ's objects as its object manager gives them, read in-process: the first adapter's devices,
    /// named ones and paired ones, sorted; another adapter's left out.
    #[test]
    fn bluezs_objects_read_as_the_tab_shows_them() {
        use ::dbus::arg::{PropMap, RefArg, Variant};
        use std::collections::HashMap;
        let props = |pairs: &[(&str, Box<dyn RefArg>)]| -> PropMap { pairs.iter().map(|(k, v)| ((*k).to_owned(), Variant(v.box_clone()))).collect() };
        let iface = |name: &str, map: PropMap| -> HashMap<String, PropMap> { HashMap::from([(name.to_owned(), map)]) };
        let device = |address: &str, name: Option<&str>, paired: bool, connected: bool| {
            let mut pairs: Vec<(&str, Box<dyn RefArg>)> =
                vec![("Address", Box::new(address.to_owned())), ("Paired", Box::new(paired)), ("Connected", Box::new(connected))];
            if let Some(name) = name {
                pairs.push(("Name", Box::new(name.to_owned())));
            }
            iface(bluez::DEVICE, props(&pairs))
        };
        let path = |p: &str| ::dbus::Path::new(p.to_owned()).unwrap();
        let objects: bluez::ManagedObjects = HashMap::from([
            (path("/org/bluez/hci0"), iface(bluez::ADAPTER, props(&[("Powered", Box::new(true))]))),
            (path("/org/bluez/hci0/dev_A"), device("A", Some("Buds"), true, true)),
            (path("/org/bluez/hci0/dev_B"), device("B", None, false, false)),
            (path("/org/bluez/hci0/dev_C"), device("C", None, true, false)),
            (path("/org/bluez/hci01/dev_D"), device("D", Some("Elsewhere"), false, false)),
        ]);
        let bt = read(&objects, &BtState::default());
        assert!(bt.present && bt.on);
        let mut addresses: Vec<&str> = bt.devices.iter().map(|d| d.address.as_str()).collect();
        addresses.sort_unstable();
        assert_eq!(addresses, ["A", "C"], "an unnamed one only if paired; another adapter's never");
        assert!(bt.devices.iter().any(|d| d.address == "A" && d.connected && d.name == "Buds"));
        assert!(!read(&HashMap::new(), &BtState::default()).present, "no adapter");
    }

    #[test]
    fn a_device_is_its_adapters_alone() {
        assert!(of_adapter("/org/bluez/hci1/dev_00_11", "/org/bluez/hci1"));
        assert!(!of_adapter("/org/bluez/hci10/dev_00_11", "/org/bluez/hci1"), "another adapter's");
        assert!(!of_adapter("/org/bluez/hci1", "/org/bluez/hci1"), "the adapter itself");
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Watching reads every second, the screens on every few seconds, and the screens off not at all.
    #[test]
    fn nothing_is_read_while_the_screens_are_off() {
        assert_eq!(read_every(true, true), Some(READ_WATCHING));
        assert_eq!(read_every(false, true), Some(READ_IDLE));
        assert_eq!(read_every(false, false), None);
        assert_eq!(read_every(true, false), Some(READ_WATCHING), "the tab can't be watched with them off, but would be read");
    }

    /// With BlueZ running, as on a desktop, its view reads without error. Nothing is changed. Run it by
    /// hand with `--ignored --nocapture`.
    #[test]
    #[ignore = "needs BlueZ"]
    #[allow(clippy::unwrap_used)]
    fn reads_bluez() {
        let objects = managed_objects(&mut Bus::system().unwrap()).unwrap();
        let bt = read(&objects, &BtState::default());
        println!("{bt:#?}");
        assert_eq!(bt.present, objects.values().any(|i| i.contains_key(ADAPTER)));
    }
}
