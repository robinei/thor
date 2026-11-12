//! Real cursor requests retain hotspots and cannot hide the pointer on the Library.

use super::*;
use smithay::{
    backend::input::{InputTime, TouchSlot},
    input::pointer::{CursorIcon, CursorImageStatus, CursorImageSurfaceData, MotionEvent},
    reexports::wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1},
    utils::SERIAL_COUNTER,
    wayland::compositor::with_states,
};
use wayland_client::protocol::wl_pointer;

delegate_noop!(Client: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(Client: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);

#[test]
fn cursor_requests_keep_hotspots_ignore_old_serials_and_release_on_home() {
    let (mut display, mut server) = ServerBuilder::new().started();
    let client = spawn_client(&mut display, ClientState::default(), move |globals, mut queue, steps| {
        let qh = queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 1..=6, ()).unwrap();
        let shell: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ()).unwrap();
        let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).unwrap();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).unwrap();
        let pointer: wl_pointer::WlPointer = seat.get_pointer(&qh, ());
        let manager: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1 = globals.bind(&qh, 1..=2, ()).unwrap();
        let shape = manager.get_pointer(&pointer, &qh, ());
        let surface = compositor.create_surface(&qh, ());
        let xdg = shell.get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        top.set_app_id("cursor-test".into());
        surface.commit();
        let mut client = Client::default();
        queue.roundtrip(&mut client).unwrap();
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&vec![0xff; 960 * 540 * 4]).unwrap();
        let pool = shm.create_pool(file.as_fd(), 960 * 540 * 4, &qh, ());
        let buffer = pool.create_buffer(0, 960, 540, 960 * 4, wl_shm::Format::Abgr8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).unwrap();
        steps.step(0);
        queue.roundtrip(&mut client).unwrap();
        let serial = client.cursor_enter;
        assert_ne!(serial, 0);
        shape.set_shape(serial, wp_cursor_shape_device_v1::Shape::Text);
        queue.roundtrip(&mut client).unwrap();
        steps.step(1);
        pointer.set_cursor(serial, None, 0, 0);
        queue.roundtrip(&mut client).unwrap();
        steps.step(2);
        let cursor = compositor.create_surface(&qh, ());
        let image = pool.create_buffer(0, 16, 24, 64, wl_shm::Format::Abgr8888, &qh, ());
        pointer.set_cursor(serial, Some(&cursor), 3, 7);
        cursor.attach(Some(&image), 0, 0);
        cursor.commit();
        queue.roundtrip(&mut client).unwrap();
        steps.step(3);
        pointer.set_cursor(serial.wrapping_sub(1), None, 0, 0);
        queue.roundtrip(&mut client).unwrap();
        steps.step(4);
        cursor.destroy();
        queue.roundtrip(&mut client).unwrap();
        steps.step(5);
    });
    let checked = client.serve(&mut display, &mut server, Server::frame, |_, server, phase| match phase {
        0 => {
            let root = server.windows[0].window.toplevel().unwrap().wl_surface().clone();
            server.pointer.location = (200.0, 200.0).into();
            let pointer = server.seat.get_pointer().unwrap();
            pointer.motion(
                server,
                Some((root, (0.0, 0.0).into())),
                &MotionEvent { location: (200.0, 200.0).into(), serial: SERIAL_COUNTER.next_serial(), time: InputTime::now() },
            );
            pointer.frame(server);
        }
        1 => assert_eq!(server.effective_cursor(), CursorImageStatus::Named(CursorIcon::Text)),
        2 => {
            assert_eq!(server.effective_cursor(), CursorImageStatus::Hidden);
            // The client's own hiding over its window holds while the second screen points.
            server.core.handle(Event::ChooseTab(clamshell_state::Tab::Touchpad));
            server.place();
            assert!(server.cursor_shown(Instant::now()));
            assert!(!server.scene.shown().iter().any(|s| matches!(s, crate::scene::Shown::Cursor { .. })), "hidden by the client");
            server.core.handle(Event::ChooseTab(clamshell_state::Tab::Dock));
        }
        3 | 4 => {
            let CursorImageStatus::Surface(surface) = server.effective_cursor() else {
                panic!("expected the client's cursor surface");
            };
            let hotspot = with_states(&surface, |states| states.data_map.get::<CursorImageSurfaceData>().unwrap().lock().unwrap().hotspot);
            assert_eq!(hotspot, (3, 7).into());
            if phase == 3 {
                let now = Instant::now();
                server.pointer.cursor_activity.motion(now);
                server.touch_down(TouchSlot::from(Some(0)), (200.0, 200.0).into(), InputTime::now());
                assert!(!server.pointer.cursor_activity.visible(now), "touch immediately hides a visible cursor");
                server.pointer.cursor_activity.motion(now);
                server.touch_motion(TouchSlot::from(Some(0)), (210.0, 200.0).into(), InputTime::now());
                assert!(!server.pointer.cursor_activity.visible(now));
                server.pointer.cursor_activity.motion(now);
                server.touch_up(TouchSlot::from(Some(0)), InputTime::now());
                server.touch_frame();
                assert!(!server.pointer.cursor_activity.visible(now));
            }
            if phase == 4 {
                server.core.handle(Event::Home);
                server.frame();
                assert_eq!(server.effective_cursor(), CursorImageStatus::default_named());
                assert!(server.core.state().session().top_window().is_none());
            }
        }
        5 => assert_eq!(server.effective_cursor(), CursorImageStatus::default_named()),
        _ => panic!("unexpected phase"),
    });
    assert_eq!(checked, 6);
}

/// Touches hide the cursor, except while the second screen points: a finger on the touchpad moves the
/// pointer, and lifting it leaves the cursor where it can be seen until pointing ends.
#[test]
fn the_cursor_stays_shown_while_the_second_screen_points_whatever_the_touches() {
    use crate::scene::Shown;
    let (_, mut server) = ServerBuilder::new().relative_motion().started();
    let cursor = |server: &mut Server| {
        server.place();
        server.scene.shown().iter().any(|s| matches!(s, Shown::Cursor { .. }))
    };
    let below = (1200.0, 300.0).into();
    let touch = |server: &mut Server| {
        server.touch_down(TouchSlot::from(Some(0)), below, InputTime::now());
        server.touch_frame();
        server.touch_up(TouchSlot::from(Some(0)), InputTime::now());
        server.touch_frame();
    };
    server.pointer_relative((10.0, 10.0).into(), (10.0, 10.0).into(), InputTime::now());
    assert!(cursor(&mut server), "moved: shown");
    touch(&mut server);
    assert!(!cursor(&mut server), "a touch hides it");
    server.core.handle(Event::ChooseTab(clamshell_state::Tab::Touchpad));
    assert!(cursor(&mut server), "the touchpad tab shows it");
    touch(&mut server);
    assert!(cursor(&mut server), "a finger on the touchpad lifted: still shown");
    server.core.handle(Event::ChooseTab(clamshell_state::Tab::Dock));
    assert!(!cursor(&mut server), "the touchpad tab left: hidden");
}
