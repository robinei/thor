//! An app with fractional scaling, for `tests/ui-scale.py`: a toplevel that draws a 1-pixel checker of
//! red and green at the scale it is told (wp_fractional_scale_v1), into a viewport of the size it is
//! configured to, so that any resampling on the way to the screen shows as mixed colours. It prints what
//! it was told and drew (`drawn W H scale S buffer BW BH`, S in 120ths), the whole scale it was told
//! (`buffer-scale N`), and where the pointer is on it (`pointer X Y`), each on a line of its own.

use smithay::reexports::wayland_protocols::{
    wp::{
        fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1},
        viewporter::client::{wp_viewport, wp_viewporter},
    },
    xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};
use std::{io::Write, os::fd::AsFd};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface},
};

/// The checker's two colours, as Argb8888 in memory (blue, green, red, alpha).
const RED: [u8; 4] = [0x30, 0x30, 0xc0, 0xff];
const GREEN: [u8; 4] = [0x30, 0xc0, 0x30, 0xff];

#[derive(Default)]
struct Client {
    /// The size last configured, 0 for the client's choice.
    size: (i32, i32),
    /// The preferred scale, in 120ths.
    scale: u32,
    /// Whether a configure or a scale came since the last drawing.
    dirty: bool,
    configured: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Client {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Client {
    fn event(_: &mut Self, base: &xdg_wm_base::XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for Client {
    fn event(state: &mut Self, surface: &xdg_surface::XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            state.configured = true;
            state.dirty = true;
        }
    }
}
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Client {
    fn event(state: &mut Self, _: &xdg_toplevel::XdgToplevel, event: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = event {
            state.size = (width, height);
        }
    }
}
impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for Client {
    fn event(
        state: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.scale = scale;
            state.dirty = true;
        }
    }
}
impl Dispatch<wl_surface::WlSurface, ()> for Client {
    fn event(_: &mut Self, _: &wl_surface::WlSurface, event: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_surface::Event::PreferredBufferScale { factor } = event {
            say(format_args!("buffer-scale {factor}"));
        }
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for Client {
    fn event(_: &mut Self, _: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_pointer::Event::Enter { surface_x, surface_y, .. } | wl_pointer::Event::Motion { surface_x, surface_y, .. } = event {
            say(format_args!("pointer {surface_x} {surface_y}"));
        }
    }
}
delegate_noop!(Client: ignore wl_compositor::WlCompositor);
delegate_noop!(Client: ignore wl_shm::WlShm);
delegate_noop!(Client: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Client: ignore wl_buffer::WlBuffer);
delegate_noop!(Client: ignore wl_seat::WlSeat);
delegate_noop!(Client: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(Client: ignore wp_viewporter::WpViewporter);
delegate_noop!(Client: ignore wp_viewport::WpViewport);

/// Prints a line at once, for the test reading it.
fn say(line: std::fmt::Arguments) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Client>(&connection)?;
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=6, ())?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ())?;
    let base: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ())?;
    let fractional: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 = globals.bind(&qh, 1..=1, ())?;
    let viewporter: wp_viewporter::WpViewporter = globals.bind(&qh, 1..=1, ())?;
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
    let _pointer = seat.get_pointer(&qh, ());
    let surface = compositor.create_surface(&qh, ());
    let _scale = fractional.get_fractional_scale(&surface, &qh, ());
    let viewport = viewporter.get_viewport(&surface, &qh, ());
    let xdg = base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_app_id("fractional-client".into());
    toplevel.set_title("fractional-client".into());
    surface.commit();
    let mut client = Client { scale: 120, ..Client::default() };
    loop {
        queue.blocking_dispatch(&mut client)?;
        if !(client.configured && std::mem::take(&mut client.dirty)) {
            continue;
        }
        let (w, h) = match client.size {
            (w, h) if w > 0 && h > 0 => (w, h),
            _ => (400, 300),
        };
        // The buffer's size as the protocol has it: the surface's at the scale, rounded.
        let scaled = |v: i32| (f64::from(v) * f64::from(client.scale) / 120.0).round() as i32;
        let (bw, bh) = (scaled(w), scaled(h));
        let mut pixels = Vec::with_capacity((bw * bh * 4) as usize);
        for y in 0..bh {
            for x in 0..bw {
                pixels.extend_from_slice(if (x + y) % 2 == 0 { &RED } else { &GREEN });
            }
        }
        let mut file = tempfile::tempfile()?;
        file.write_all(&pixels)?;
        let pool = shm.create_pool(file.as_fd(), bw * bh * 4, &qh, ());
        let buffer = pool.create_buffer(0, bw, bh, bw * 4, wl_shm::Format::Argb8888, &qh, ());
        pool.destroy();
        viewport.set_destination(w, h);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, bw, bh);
        surface.commit();
        say(format_args!("drawn {w} {h} scale {} buffer {bw} {bh}", client.scale));
    }
}
