//! Configures and their acknowledgements as real clients send them.

use super::*;
use clamshell_state::session::below::{WindowRule, WindowRules};

/// The demo game `zelda-lttp` running, with a rule that sends its window titled "map" to the bottom
/// screen, and a client of its unit.
fn running_with_map_rule() -> (Display<Server>, Server, ClientState) {
    let rule = WindowRule { owner: "zelda-lttp".into(), app_id: "game".into(), title: Some("map".into()) };
    let state = State::new(Init { library: Some(clamshell_library::demo::library()), window_rules: WindowRules::from_list(vec![rule]), ..Init::default() });
    let unit = clamshell_state::LaunchUnit { key: clamshell_library::key_of("zelda-lttp"), secs: 1, n: 1 };
    let service = unit.service();
    let (display, mut server) = ServerBuilder::new().state(state).started();
    server.core.handle(Event::Units(vec![unit]));
    let game = ClientState { process: Some(Process { unit: Some(service), pids: vec![100], game: None }), ..ClientState::default() };
    (display, server, game)
}

/// Opens a toplevel as SDL 3 does: its app id, the initial commit, then its title in the same dispatch.
/// Returns once its configures came, unacknowledged (`ignore_configures`).
fn open_as_sdl(
    globals: &GlobalList,
    queue: &mut EventQueue<Client>,
    client: &mut Client,
    title: &str,
) -> (wl_surface::WlSurface, xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel) {
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 1..=6, ()).unwrap();
    let shell: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ()).unwrap();
    let surface = compositor.create_surface(&qh, ());
    let xdg = shell.get_xdg_surface(&surface, &qh, ());
    let top = xdg.get_toplevel(&qh, ());
    top.set_app_id("game".into());
    surface.commit();
    top.set_parent(None);
    top.set_title(title.into());
    queue.roundtrip(client).unwrap();
    (surface, xdg, top)
}

/// Shows a buffer of the size last configured.
fn show(globals: &GlobalList, queue: &mut EventQueue<Client>, client: &mut Client, surface: &wl_surface::WlSurface) {
    let size = *client.sizes.last().unwrap();
    let buffer = shm_buffer(globals, &queue.handle(), size);
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, size.0, size.1);
    surface.commit();
    queue.roundtrip(client).unwrap();
}

/// dethrace (SDL 2 over SDL 3) opens its game window and, right after, its map window, whose title a rule
/// sends to the bottom screen. The title comes after the map's initial commit, in the same dispatch, so the
/// map's first configure waits for it and is its only one: the bottom screen's size. (A configure for the
/// top screen followed by one for the bottom was acked newest first by SDL, which waits on the compositor
/// while it handles a configure, an older serial after a newer one, and its client was disconnected.)
#[test]
fn a_window_a_rule_sends_down_by_the_title_after_its_initial_commit_is_configured_once() {
    let (mut display, mut server, game) = running_with_map_rule();
    let client = spawn_client(&mut display, game, |globals, mut queue, steps| {
        let mut client = Client { ignore_configures: true, ..Client::default() };
        let (game, _, _game) = open_as_sdl(&globals, &mut queue, &mut client, "game");
        for (xdg, serial) in std::mem::take(&mut client.unacked) {
            xdg.ack_configure(serial);
        }
        show(&globals, &mut queue, &mut client, &game);
        let (map, map_xdg, _map) = open_as_sdl(&globals, &mut queue, &mut client, "map");
        let configured = client.unacked.iter().filter(|(xdg, _)| *xdg == map_xdg).count();
        // As SDL acks them when it waits on the compositor in a configure's handler: the latest first, then
        // the one it was handling.
        for (xdg, serial) in std::mem::take(&mut client.unacked).into_iter().rev() {
            xdg.ack_configure(serial);
        }
        queue.roundtrip(&mut client).unwrap();
        show(&globals, &mut queue, &mut client, &map);
        steps.step((configured, *client.sizes.last().unwrap()));
    });
    let peer = client.peer.clone();
    let checked = client.serve(&mut display, &mut server, Server::frame, |_, server, (configured, size)| {
        assert!(peer.get_data::<ClientState>().is_some(), "the client is still connected");
        assert_eq!(configured, 1, "the map's first configure is its only one");
        let windows = server.core.state().session().windows();
        let map = windows.iter().find(|w| w.title == "map").unwrap().id;
        assert_eq!(server.core.state().session().place(map), Some(WindowPlace::Bottom));
        let bottom = server.area(true).size;
        assert_eq!(size, (bottom.w, bottom.h));
        assert!(server.windows.iter().all(|w| w.mapped));
    });
    assert_eq!(checked, 1);
}

/// An app is configured maximized at the screen's size, so that it keeps its own bars (a browser's tabs
/// and address bar); asking for fullscreen (a browser's F11, a video player) it is configured fullscreen
/// at the same size, and asking no longer, maximized again. Asking to be maximized or not is answered with
/// the configure it has.
#[test]
fn an_app_is_maximized_and_fullscreen_when_it_asks() {
    use xdg_toplevel::State as S;
    let (mut display, mut server) = ServerBuilder::new().started();
    let client = spawn_client(&mut display, launched(), |globals, mut queue, steps| {
        let mut client = Client::default();
        let window = open_toplevel(&globals, &mut queue, &mut client, "browser", None);
        let mut ask = |client: &mut Client, request: &dyn Fn(&xdg_toplevel::XdgToplevel)| {
            let before = client.states.len();
            request(&window.top);
            // The request is answered at the server's turn, after the roundtrip's own answer.
            while client.states.len() == before {
                queue.roundtrip(client).unwrap();
            }
            (*client.sizes.last().unwrap(), client.states.last().unwrap().clone())
        };
        let opened = (*client.sizes.last().unwrap(), client.states.last().unwrap().clone());
        let fullscreen = ask(&mut client, &|top| top.set_fullscreen(None));
        let back = ask(&mut client, &|top| top.unset_fullscreen());
        let unmaximized = ask(&mut client, &|top| top.unset_maximized());
        steps.step([opened, fullscreen, back, unmaximized]);
    });
    let checked = client.serve(&mut display, &mut server, Server::frame, |_, server, configures| {
        let area = server.area(false).size;
        let size = (area.w, area.h);
        let [opened, fullscreen, back, unmaximized] = configures;
        assert_eq!(opened, (size, vec![S::Maximized, S::Activated]));
        assert_eq!(fullscreen, (size, vec![S::Fullscreen, S::Activated]));
        assert_eq!(back, (size, vec![S::Maximized, S::Activated]));
        assert_eq!(unmaximized, back, "still maximized");
    });
    assert_eq!(checked, 1);
}

/// A window that asks for fullscreen before its first configure (mpv, a game) is first configured so.
#[test]
fn a_window_asking_for_fullscreen_before_its_first_configure_is_configured_so() {
    let (mut display, mut server) = ServerBuilder::new().started();
    let client = spawn_client(&mut display, launched(), |globals, mut queue, steps| {
        let qh = queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 1..=6, ()).unwrap();
        let shell: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ()).unwrap();
        let surface = compositor.create_surface(&qh, ());
        let xdg = shell.get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        top.set_app_id("player".into());
        top.set_fullscreen(None);
        surface.commit();
        let mut client = Client::default();
        while client.states.is_empty() {
            queue.roundtrip(&mut client).unwrap();
        }
        steps.step(client.states.clone());
    });
    let checked = client.serve(&mut display, &mut server, Server::frame, |_, _, states| {
        assert_eq!(states, vec![vec![xdg_toplevel::State::Fullscreen, xdg_toplevel::State::Activated]], "one configure, fullscreen");
    });
    assert_eq!(checked, 1);
}

/// ClamShell draws no decorations, and a client asking is told the server's, so that it draws none.
#[test]
fn a_client_is_told_server_side_decorations() {
    use smithay::reexports::wayland_protocols::xdg::decoration::zv1::client::{zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1::Mode};
    let (mut display, mut server) = ServerBuilder::new().started();
    let client = spawn_client(&mut display, launched(), |globals, mut queue, steps| {
        let qh = queue.handle();
        let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 1..=6, ()).unwrap();
        let shell: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ()).unwrap();
        let decorations: zxdg_decoration_manager_v1::ZxdgDecorationManagerV1 = globals.bind(&qh, 1..=1, ()).unwrap();
        let surface = compositor.create_surface(&qh, ());
        let xdg = shell.get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        let decoration = decorations.get_toplevel_decoration(&top, &qh, ());
        top.set_app_id("terminal".into());
        surface.commit();
        let mut client = Client::default();
        while client.states.is_empty() {
            queue.roundtrip(&mut client).unwrap();
        }
        let first = client.decorations.clone();
        decoration.set_mode(Mode::ClientSide);
        let configures = client.states.len();
        while client.states.len() == configures {
            queue.roundtrip(&mut client).unwrap();
        }
        steps.step((first, client.decorations.clone()));
    });
    let checked = client.serve(&mut display, &mut server, Server::frame, |_, _, (first, after)| {
        assert_eq!(first, vec![Mode::ServerSide], "with the first configure");
        assert_eq!(after, vec![Mode::ServerSide], "a request for its own is answered with a configure, unchanged");
    });
    assert_eq!(checked, 1);
}

/// A window enters the output of its screen once it shows a buffer, not before, and leaves it when it
/// takes its buffer away. mpv chooses an output itself while it has none (the first listed, the bottom
/// screen) and ignores an enter that comes before; one sent at its initial commit left it on the bottom
/// screen's refresh rate while its window was on the top screen.
#[test]
fn a_window_enters_its_output_once_mapped() {
    use wayland_client::protocol::wl_output;
    #[derive(Debug)]
    enum Step {
        Configured(Vec<(u32, bool)>),
        Mapped(Vec<(u32, bool)>),
        Unmapped(Vec<(u32, bool)>),
    }
    let (mut display, mut server) = ServerBuilder::new().started();
    let client = spawn_client(&mut display, launched(), |globals, mut queue, steps| {
        let qh = queue.handle();
        let mut client = Client::default();
        let _outputs = globals.contents().with_list(|list| {
            list.iter()
                .filter(|g| g.interface == "wl_output")
                .map(|g| globals.registry().bind::<wl_output::WlOutput, _, _>(g.name, 4, &qh, ()))
                .collect::<Vec<_>>()
        });
        let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 1..=6, ()).unwrap();
        let shell: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ()).unwrap();
        let surface = compositor.create_surface(&qh, ());
        let xdg = shell.get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        top.set_app_id("mpv".into());
        surface.commit();
        while client.sizes.is_empty() {
            queue.roundtrip(&mut client).unwrap();
        }
        // (Anything the configure's turn sent has come by the next roundtrip's end.)
        queue.roundtrip(&mut client).unwrap();
        steps.step(Step::Configured(std::mem::take(&mut client.surface_outputs)));
        let size = *client.sizes.last().unwrap();
        let buffer = shm_buffer(&globals, &qh, size);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, size.0, size.1);
        surface.commit();
        while client.surface_outputs.is_empty() {
            queue.roundtrip(&mut client).unwrap();
        }
        queue.roundtrip(&mut client).unwrap();
        steps.step(Step::Mapped(std::mem::take(&mut client.surface_outputs)));
        surface.attach(None, 0, 0);
        surface.commit();
        while client.surface_outputs.is_empty() {
            queue.roundtrip(&mut client).unwrap();
        }
        steps.step(Step::Unmapped(std::mem::take(&mut client.surface_outputs)));
    });
    let peer = client.peer.clone();
    let top_output = |server: &Server, id: u32| {
        let output: smithay::reexports::wayland_server::protocol::wl_output::WlOutput = peer.object_from_protocol_id(&server.dh, id).unwrap();
        server.screens.outputs[0].owns(&output)
    };
    let checked = client.serve(&mut display, &mut server, Server::frame, |_, server, step| match step {
        Step::Configured(events) => assert_eq!(events, [], "no output is entered before a buffer"),
        Step::Mapped(events) => {
            let [(id, true)] = events[..] else { panic!("one enter once mapped, got {events:?}") };
            assert!(top_output(server, id), "the top screen's output is entered");
        }
        Step::Unmapped(events) => {
            let [(id, false)] = events[..] else { panic!("one leave once unmapped, got {events:?}") };
            assert!(top_output(server, id), "the top screen's output is left");
        }
    });
    assert_eq!(checked, 3);
}
