//! A window at a UI scale: configured in its own size, its surfaces told the scale, shown at it, and input
//! given in its own coordinates; a change of the scale reaches it at once.

use super::*;
use clamshell_state::settings::{Setting, Settings};
use clamshell_state::{Id, PointerEvent, SettingsId};
use smithay::backend::input::InputTime;
use smithay::reexports::wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1};
use smithay::reexports::wayland_protocols::wp::viewporter::client::wp_viewporter;
use wayland_client::protocol::wl_subcompositor;

delegate_noop!(Client: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);

/// A surface's preferred fractional scale, recorded with the surface's name.
impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, &'static str> for Client {
    fn event(
        state: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface: &&'static str,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.scaled.push((surface, scale));
        }
    }
}

/// What the client did, for the server to check.
#[derive(Debug, PartialEq)]
enum Step {
    /// Showed its window at 1.5, with a popup and a subsurface.
    Shown,
    /// Drew it again for the scale it was told after the server changed it.
    Redrawn,
}

/// The last scale the surface named `name` was told, in 120ths.
fn last(client: &Client, name: &str) -> Option<u32> {
    client.scaled.iter().rev().find(|(surface, _)| *surface == name).map(|(_, scale)| *scale)
}

/// A client with fractional scaling, at a UI scale of 1.5 for All, on the preview's 960×540 top screen:
/// configured to 640×360 and told 1.5 (and 2 as the whole scale), it draws 960×540 into a 640×360
/// viewport, which fills the screen one to one; a touch and the pointer at the screen's middle land at its
/// own middle. Its popup and subsurface are told its scale. The setting stepped to 1.75 reaches it at
/// once: its surfaces are told 1.75, and it is configured to 548×308, which it draws as 959×539.
#[test]
fn a_window_at_a_ui_scale_is_configured_by_it_shown_at_it_and_follows_a_change() {
    let mut settings = Settings::default();
    settings.set(None, Setting::UiScale, Some(150));
    let state = State::new(clamshell_state::Init { settings, ..clamshell_state::Init::default() });
    let (mut display, mut server) = ServerBuilder::new().state(state).started();
    let client = spawn_client(&mut display, launched(), |globals, mut queue, steps| {
        let qh = queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 6..=6, ()).unwrap();
        let shell: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ()).unwrap();
        let fractional: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 = globals.bind(&qh, 1..=1, ()).unwrap();
        let viewporter: wp_viewporter::WpViewporter = globals.bind(&qh, 1..=1, ()).unwrap();
        let subcompositor: wl_subcompositor::WlSubcompositor = globals.bind(&qh, 1..=1, ()).unwrap();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).unwrap();
        let _touch = seat.get_touch(&qh, ());
        let _pointer = seat.get_pointer(&qh, ());
        let mut client = Client::default();
        // The window, its scale asked for before its role.
        let surface = compositor.create_surface(&qh, ());
        let _scale = fractional.get_fractional_scale(&surface, &qh, "window");
        let viewport = viewporter.get_viewport(&surface, &qh, ());
        let xdg = shell.get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        top.set_app_id("scaled".into());
        surface.commit();
        queue.roundtrip(&mut client).unwrap();
        assert_eq!(client.sizes.last(), Some(&(640, 360)), "the screen over the scale");
        assert_eq!(last(&client, "window"), Some(180), "told 1.5 before its first configure");
        assert_eq!(client.buffer_scales.last(), Some(&2), "and 2 as the whole scale");
        let buffer = shm_buffer(&globals, &qh, (960, 540));
        viewport.set_destination(640, 360);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, 960, 540);
        surface.commit();
        queue.roundtrip(&mut client).unwrap();
        // A subsurface and a popup.
        let child = compositor.create_surface(&qh, ());
        let _child_scale = fractional.get_fractional_scale(&child, &qh, "subsurface");
        let subsurface = subcompositor.get_subsurface(&child, &surface, &qh, ());
        subsurface.set_position(10, 10);
        subsurface.set_desync();
        let small = shm_buffer(&globals, &qh, (30, 30));
        let child_viewport = viewporter.get_viewport(&child, &qh, ());
        child_viewport.set_destination(20, 20);
        child.attach(Some(&small), 0, 0);
        child.commit();
        let menu = compositor.create_surface(&qh, ());
        let _menu_scale = fractional.get_fractional_scale(&menu, &qh, "popup");
        let menu_xdg = shell.get_xdg_surface(&menu, &qh, ());
        let positioner = shell.create_positioner(&qh, ());
        positioner.set_size(100, 80);
        positioner.set_anchor_rect(100, 100, 1, 1);
        let _popup = menu_xdg.get_popup(Some(&xdg), &positioner, &qh, ());
        menu.commit();
        queue.roundtrip(&mut client).unwrap();
        let menu_buffer = shm_buffer(&globals, &qh, (150, 120));
        let menu_viewport = viewporter.get_viewport(&menu, &qh, ());
        menu_viewport.set_destination(100, 80);
        menu.attach(Some(&menu_buffer), 0, 0);
        menu.commit();
        surface.commit();
        queue.roundtrip(&mut client).unwrap();
        assert_eq!((last(&client, "subsurface"), last(&client, "popup")), (Some(180), Some(180)), "its surfaces told its scale");
        steps.step(Step::Shown);
        queue.roundtrip(&mut client).unwrap();
        assert_eq!(client.touches.first(), Some(&TouchRecord::Down(0, surface.id().protocol_id(), (320.0, 180.0))), "a touch at its middle");
        assert_eq!(client.pointer_at, Some((320.0, 180.0)), "the pointer at its middle");
        assert_eq!(client.sizes.last(), Some(&(548, 308)), "960/1.75 by 540/1.75, rounded down");
        assert_eq!(
            [last(&client, "window"), last(&client, "subsurface"), last(&client, "popup")],
            [Some(210); 3],
            "all its surfaces told the new scale, once each"
        );
        assert_eq!(client.scaled.iter().filter(|(_, scale)| *scale == 210).count(), 3);
        let buffer = shm_buffer(&globals, &qh, (959, 539));
        viewport.set_destination(548, 308);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, 959, 539);
        surface.commit();
        queue.roundtrip(&mut client).unwrap();
        steps.step(Step::Redrawn);
    });
    let checked = client.serve(&mut display, &mut server, Server::frame, |display, server, step| {
        let id = server.windows[0].id;
        let geometry = server.geometry(id).unwrap();
        match step {
            Step::Shown => {
                assert_eq!((geometry.native.size, geometry.scale, geometry.origin), ((640, 360).into(), (1.5, 1.5).into(), (0.0, 0.0).into()));
                assert!(geometry.one_to_one((960, 540).into(), (640, 360).into()));
                assert_eq!(server.hit((480.0, 270.0).into()).unwrap().location, (320.0, 180.0).into());
                let time = InputTime::from_millis(10);
                server.touch_down(Some(0).into(), (480.0, 270.0).into(), time);
                server.touch_up(Some(0).into(), time);
                server.touch_frame();
                server.pointer_absolute((480.0, 270.0).into(), time);
                // The UI scale's tile, for All (the window is no entry's): 1.5 to 1.75.
                server.core.handle(PointerEvent::Activate(Id::Settings(SettingsId::Tile(Setting::UiScale))).into());
                server.frame();
                display.flush_clients().unwrap();
            }
            Step::Redrawn => {
                assert_eq!(geometry.native.size, (548, 308).into());
                assert_eq!(geometry.scale, (959.0 / 548.0, 539.0 / 308.0).into(), "its buffer's pixels one to one");
                assert!(geometry.one_to_one((959, 539).into(), (548, 308).into()));
            }
        }
    });
    assert_eq!(checked, 2);
}

/// A game's surfaces are told 1 whatever its UI scale says, from before its window is known, and its window
/// is configured to the screen's size as before.
#[test]
fn a_games_window_is_at_one_whatever_its_ui_scale() {
    let mut settings = Settings::default();
    settings.set(None, Setting::UiScale, Some(200));
    let state = State::new(clamshell_state::Init { library: Some(clamshell_library::demo::library()), settings, ..clamshell_state::Init::default() });
    let unit = clamshell_state::LaunchUnit { key: clamshell_library::key_of("zelda-lttp"), secs: 1, n: 1 };
    let game = ClientState { process: Some(Process { unit: Some(unit.service()), pids: vec![100], game: None }), ..ClientState::default() };
    let (mut display, mut server) = ServerBuilder::new().state(state).started();
    server.core.handle(Event::Units(vec![unit]));
    let client = spawn_client(&mut display, game, |globals, mut queue, steps| {
        let qh = queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 6..=6, ()).unwrap();
        let fractional: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 = globals.bind(&qh, 1..=1, ()).unwrap();
        let mut client = Client::default();
        let probe = compositor.create_surface(&qh, ());
        let _scale = fractional.get_fractional_scale(&probe, &qh, "probe");
        queue.roundtrip(&mut client).unwrap();
        assert_eq!(last(&client, "probe"), Some(120), "a game's surface told 1 from the start");
        let window = open_toplevel(&globals, &mut queue, &mut client, "zelda", None);
        assert_eq!(client.sizes.last(), Some(&(960, 540)));
        assert!(client.buffer_scales.iter().all(|scale| *scale == 1));
        steps.step(());
        drop(window);
    });
    let checked = client.serve(&mut display, &mut server, Server::frame, |_, server, ()| {
        assert_eq!(server.windows[0].shown.ui_scale, 1.0);
    });
    assert_eq!(checked, 1);
}
