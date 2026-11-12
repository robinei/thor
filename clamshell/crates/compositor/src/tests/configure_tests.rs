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
