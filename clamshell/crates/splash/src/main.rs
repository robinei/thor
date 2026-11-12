//! clamshell-splash, the boot splash: the logo, grey on black, in the middle of the top screen, from the
//! display driver's start until ClamShell's first frame. The other screens stay off.
//!
//!   `clamshell-splash`            the splash (clamshell-splash.service, early in boot)
//!   `clamshell-splash --release`  asks the splash to let the screens go (clamshell.service, before it starts)
//!
//! The splash waits for the DRM card with the top screen's connector (the device profile's), sets its
//! mode with a dumb buffer showing the logo and holds DRM master, so that nothing else (the console, as
//! the login on tty1 clears it) takes the screen. ClamShell can't take master while another holds it, so
//! before it starts it asks for the screens through [`SOCKET`]: the splash drops master and answers.
//! Its buffer stays on the screen, the device still open, until ClamShell's first frame replaces it; then
//! it exits. Closing the device earlier would take the buffer off the screen (black), or, with nothing else
//! open, give the screen back to the console.
//!
//! Without a request within [`RELEASE_WAIT`] (the session is off, or fails before it starts), or without
//! ClamShell's frame within [`HANDOVER_WAIT`] of it, the splash says so and exits: the console comes back,
//! with whatever it says.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clamshell_device::{DeviceProfile, Rotation};
use drm::buffer::{Buffer, DrmFourcc};
use drm::control::{Device as ControlDevice, Mode, ModeTypeFlags, connector, crtc, framebuffer};

include!(concat!(env!("OUT_DIR"), "/logo.rs"));
/// The logo's coverage, one byte a pixel, upright (build.rs).
static LOGO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/logo.alpha"));

/// The logo's colour: ClamShell's grey for normal text.
const GREY: [u8; 3] = [0xa4, 0xa4, 0xae];
/// Where ClamShell's unit asks for the screens (the service's runtime directory).
const SOCKET: &str = "/run/clamshell-splash/release";
/// How long the display driver may take to appear.
const CARD_WAIT: Duration = Duration::from_secs(30);
/// How long the splash holds the screen without being asked for it.
const RELEASE_WAIT: Duration = Duration::from_secs(60);
/// How long, once asked, it waits for ClamShell's first frame.
const HANDOVER_WAIT: Duration = Duration::from_secs(60);
/// How often it looks for the card, and for the frame.
const LOOK: Duration = Duration::from_millis(50);

/// The open DRM device.
struct Card(File);
impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl drm::Device for Card {}
impl ControlDevice for Card {}

fn main() {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        None => splash(),
        Some("--release") => release(),
        Some(other) => Err(format!("unknown argument {other:?}; usage: clamshell-splash [--release]")),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

/// Asks the splash for the screens and waits for its answer. No splash (it has ended, or never ran) is
/// no failure: the screens are free.
fn release() -> Result<(), String> {
    let mut stream = match UnixStream::connect(SOCKET) {
        Ok(stream) => stream,
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused) => return Ok(()),
        Err(e) => return Err(format!("{SOCKET}: {e}")),
    };
    stream.set_read_timeout(Some(Duration::from_secs(2))).map_err(|e| format!("{SOCKET}: {e}"))?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).map_err(|e| format!("{SOCKET}: no answer: {e}"))?;
    if answer.trim() != "released" {
        return Err(format!("{SOCKET}: the splash didn't let the screens go ({:?})", answer.trim()));
    }
    Ok(())
}

fn splash() -> Result<(), String> {
    let (profile, unread) = DeviceProfile::detect(Path::new("/"), std::env::var("CLAMSHELL_DEVICE").ok().as_deref())?;
    for line in unread {
        eprintln!("device profile: {line}");
    }
    let name = profile.top.connector;
    let path = wait_for_card(name)?;
    let card = Card(File::options().read(true).write(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?);
    drm::Device::acquire_master_lock(&card).map_err(|e| format!("{}: not master: {e}", path.display()))?;
    let (connector, crtc, mode) = choose(&card, name)?;
    let (width, height) = mode.size();
    let mut buffer = card.create_dumb_buffer((u32::from(width), u32::from(height)), DrmFourcc::Xrgb8888, 32).map_err(|e| format!("a buffer: {e}"))?;
    let pitch = buffer.pitch() as usize;
    {
        let mut map = card.map_dumb_buffer(&mut buffer).map_err(|e| format!("mapping the buffer: {e}"))?;
        draw(&mut map, pitch, (usize::from(width), usize::from(height)), profile.top.rotation);
    }
    let fb = card.add_framebuffer(&buffer, 24, 32).map_err(|e| format!("a framebuffer: {e}"))?;
    card.set_crtc(crtc, Some(fb), (0, 0), &[connector], Some(mode)).map_err(|e| format!("{name}: setting the mode: {e}"))?;
    eprintln!("the logo on {name} ({width}x{height})");

    let listener = listen()?;
    if !asked(&listener)? {
        return Err(format!("not asked for the screens within {} s: the console back", RELEASE_WAIT.as_secs()));
    }
    let (mut stream, _) = listener.accept().map_err(|e| format!("{SOCKET}: {e}"))?;
    drop(listener);
    drm::Device::release_master_lock(&card).map_err(|e| format!("dropping master: {e}"))?;
    if let Err(e) = stream.write_all(b"released\n") {
        eprintln!("{SOCKET}: answering: {e}");
    }
    drop(stream);
    wait_for_frame(&card, crtc, fb)
}

/// The device file of the DRM card with connector `name`, once its driver is up. Read from sysfs, so no
/// other card (the firmware's framebuffer, simpledrm) is opened, which could make it redraw.
fn wait_for_card(name: &str) -> Result<PathBuf, String> {
    let start = Instant::now();
    let suffix = format!("-{name}");
    loop {
        let found = std::fs::read_dir("/sys/class/drm")
            .map_err(|e| format!("/sys/class/drm: {e}"))?
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .find_map(|entry| entry.strip_suffix(&suffix).filter(|card| card.starts_with("card")).map(str::to_owned));
        if let Some(card) = found {
            return Ok(Path::new("/dev/dri").join(card));
        }
        if start.elapsed() > CARD_WAIT {
            return Err(format!("no card with {name} within {} s", CARD_WAIT.as_secs()));
        }
        std::thread::sleep(LOOK);
    }
}

/// The connector named `name`, the CRTC it is on (else the first it can use) and its mode (the CRTC's,
/// else the preferred): what ClamShell chooses too, keeping the CRTC and mode it finds, so that its first
/// frame needs no modeset.
fn choose(card: &Card, name: &str) -> Result<(connector::Handle, crtc::Handle, Mode), String> {
    let resources = card.resource_handles().map_err(|e| format!("the card's resources: {e}"))?;
    let info = resources
        .connectors()
        .iter()
        .filter_map(|&handle| card.get_connector(handle, false).ok())
        .find(|info| format!("{}-{}", info.interface().as_str(), info.interface_id()) == name)
        .ok_or_else(|| format!("no connector {name}"))?;
    if info.state() != connector::State::Connected {
        return Err(format!("{name} is not connected"));
    }
    let current = info.current_encoder().and_then(|e| card.get_encoder(e).ok()?.crtc());
    let crtc = match current {
        Some(crtc) => crtc,
        None => info
            .encoders()
            .iter()
            .filter_map(|&e| card.get_encoder(e).ok())
            .flat_map(|e| resources.filter_crtcs(e.possible_crtcs()))
            .next()
            .ok_or_else(|| format!("no CRTC for {name}"))?,
    };
    let mode = current
        .and_then(|c| card.get_crtc(c).ok()?.mode())
        .or_else(|| info.modes().iter().find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED)).copied())
        .or_else(|| info.modes().first().copied())
        .ok_or_else(|| format!("{name} has no modes"))?;
    Ok((info.handle(), crtc, mode))
}

/// The socket ClamShell's unit asks on, which anyone may connect to (the session's user does).
fn listen() -> Result<UnixListener, String> {
    match std::fs::remove_file(SOCKET) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{SOCKET}: {e}")),
    }
    let listener = UnixListener::bind(SOCKET).map_err(|e| format!("{SOCKET}: {e}"))?;
    std::fs::set_permissions(SOCKET, std::fs::Permissions::from_mode(0o666)).map_err(|e| format!("{SOCKET}: {e}"))?;
    Ok(listener)
}

/// Whether someone asks for the screens within [`RELEASE_WAIT`].
fn asked(listener: &UnixListener) -> Result<bool, String> {
    let timeout = rustix::event::Timespec { tv_sec: RELEASE_WAIT.as_secs() as i64, tv_nsec: 0 };
    let start = Instant::now();
    loop {
        let mut fds = [rustix::event::PollFd::new(listener, rustix::event::PollFlags::IN)];
        match rustix::event::poll(&mut fds, Some(&timeout)) {
            Ok(0) => return Ok(false),
            Ok(_) => return Ok(true),
            // (A signal: wait out the rest.)
            Err(rustix::io::Errno::INTR) if start.elapsed() < RELEASE_WAIT => {}
            Err(rustix::io::Errno::INTR) => return Ok(false),
            Err(e) => return Err(format!("{SOCKET}: {e}")),
        }
    }
}

/// Waits until the splash's framebuffer is no longer on `crtc`: ClamShell's first frame is up.
fn wait_for_frame(card: &Card, crtc: crtc::Handle, fb: framebuffer::Handle) -> Result<(), String> {
    let start = Instant::now();
    loop {
        match card.get_crtc(crtc) {
            Ok(info) if info.framebuffer() != Some(fb) => {
                eprintln!("ClamShell's frame on the screen after {} ms", start.elapsed().as_millis());
                return Ok(());
            }
            Ok(_) => {}
            Err(e) => return Err(format!("reading the CRTC: {e}: the screen let go")),
        }
        if start.elapsed() > HANDOVER_WAIT {
            return Err(format!("no frame of ClamShell's within {} s of its asking: the screen let go", HANDOVER_WAIT.as_secs()));
        }
        std::thread::sleep(LOOK);
    }
}

/// Draws the logo, coloured, in the middle of a black XRGB8888 buffer of `size` (the mode's, the panel's
/// own orientation) whose rows are `pitch` bytes. It is turned as ClamShell turns the screen: a quarter
/// clockwise, a pixel (x, y) of the upright picture landing in column h - 1 - y, row x, h being the
/// upright picture's height (the panel's width).
fn draw(buffer: &mut [u8], pitch: usize, size: (usize, usize), rotation: Rotation) {
    buffer.fill(0);
    let (width, height) = match rotation {
        Rotation::Normal => size,
        Rotation::Clockwise90 => (size.1, size.0),
    };
    let left = width.saturating_sub(LOGO_WIDTH) / 2;
    let top = height.saturating_sub(LOGO_HEIGHT) / 2;
    for (index, &alpha) in LOGO.iter().enumerate() {
        if alpha == 0 {
            continue;
        }
        let (x, y) = (left + index % LOGO_WIDTH, top + index / LOGO_WIDTH);
        if x >= width || y >= height {
            continue;
        }
        let (column, row) = match rotation {
            Rotation::Normal => (x, y),
            Rotation::Clockwise90 => (height - 1 - y, x),
        };
        let at = row * pitch + column * 4;
        if let Some(pixel) = buffer.get_mut(at..at + 4) {
            let [r, g, b] = GREY.map(|c| (u16::from(c) * u16::from(alpha) / 255) as u8);
            pixel.copy_from_slice(&[b, g, r, 0]);
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// The logo's pixel at (x, y) of its own, as drawn: blue, green, red.
    fn shown(buffer: &[u8], pitch: usize, at: (usize, usize)) -> [u8; 3] {
        let i = at.1 * pitch + at.0 * 4;
        [buffer[i], buffer[i + 1], buffer[i + 2]]
    }

    #[test]
    fn the_logo_upright_in_the_middle_turned_as_the_screen_is() {
        // A covered pixel of the logo, by its coverage.
        let index = LOGO.iter().position(|&a| a == 255).expect("a fully covered pixel");
        let (lx, ly) = (index % LOGO_WIDTH, index / LOGO_WIDTH);
        // The Thor's top panel: 1080 wide, 1920 high, shown a quarter clockwise as 1920 by 1080.
        let (w, h) = (1080, 1920);
        let pitch = w * 4 + 64;
        let mut buffer = vec![0xff; pitch * h];
        draw(&mut buffer, pitch, (w, h), Rotation::Clockwise90);
        let (x, y) = ((1920 - LOGO_WIDTH) / 2 + lx, (1080 - LOGO_HEIGHT) / 2 + ly);
        assert_eq!(shown(&buffer, pitch, (1080 - 1 - y, x)), [0xae, 0xa4, 0xa4], "the logo's grey, turned");
        assert_eq!(shown(&buffer, pitch, (0, 0)), [0, 0, 0], "black elsewhere");
        assert_eq!(shown(&buffer, pitch, (w - 1, h - 1)), [0, 0, 0], "to the last pixel");

        let mut upright = vec![0xff; pitch * h];
        draw(&mut upright, pitch, (w, h), Rotation::Normal);
        let (x, y) = ((1080 - LOGO_WIDTH) / 2 + lx, (1920 - LOGO_HEIGHT) / 2 + ly);
        assert_eq!(shown(&upright, pitch, (x, y)), [0xae, 0xa4, 0xa4], "unturned on an upright panel");
    }
}
