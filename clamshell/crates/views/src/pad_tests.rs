//! What the pad does on ClamShell's screens as their views draw them: B, Y, X and Start, the folders in a
//! pick, and where the focus starts (see clamshell-ui's `input::focus` and `toolkit::PadOut`).

use clamshell_state::settings::Setting;
use clamshell_state::{Event, Id, Init, LibraryViewId, PadInput, PointerEvent, SettingsId, State, Tab};
use clamshell_ui::Screen;
use clamshell_ui::input::focus::{back, default_focus, navigate, shortcut, shoulder, trigger};
use clamshell_ui::input::nav::Dir;
use clamshell_ui::screens::Screens;

fn state() -> State {
    State::new(Init { library: Some(clamshell_library::demo::library()), ..Init::default() })
}

fn entry(s: &State, i: usize) -> Id {
    Id::LibraryView(LibraryViewId::Entry(s.library_view().entry_at(i).map(|g| g.id.clone()).unwrap_or_else(|| "?".into())))
}

fn focus(s: &mut State, id: Id) {
    s.apply(PointerEvent::Focus(id).into(), &mut Vec::new());
}

/// Both screens drawn for `s`, as the views draw them.
fn frames(s: &State) -> clamshell_ui::PadView {
    clamshell_ui::PadFrames::new(crate::VIEWS, (1280, 720), (1280, 720)).record(s)
}

#[test]
fn b_on_library_views_actions_goes_back_to_the_entry() {
    // (On the actions, their badges are faded: Y, X and Start do nothing.)
    let mut s = state();
    focus(&mut s, Id::LibraryView(LibraryViewId::Launch));
    let g = entry(&s, s.library_view().cursor().index);
    assert_eq!(back(&s, &frames(&s)), Some(PointerEvent::Focus(g).into()));
    assert_eq!(shortcut(&s, &frames(&s), PadInput::Y), None, "the badges faded: nothing");
}

#[test]
fn y_x_and_start_act_on_library_view_only_while_the_pad_is_there() {
    let mut s = state();
    let g = entry(&s, 0);
    focus(&mut s, g);
    let favourite = Id::LibraryView(LibraryViewId::Favourite);
    assert_eq!(shortcut(&s, &frames(&s), PadInput::Y), Some(PointerEvent::Activate(favourite).into()));
    focus(&mut s, Id::Tab(Tab::Sysinfo));
    assert_eq!(shortcut(&s, &frames(&s), PadInput::Y), None, "the second screen: not the Library's");
    assert_eq!(shortcut(&s, &frames(&s), PadInput::X), None);
    // Typing with the pad: X is Backspace.
    s.apply(PointerEvent::Activate(Id::Tab(Tab::Keyboard)).into(), &mut Vec::new());
    focus(&mut s, Id::Tab(Tab::Keyboard));
    let backspace = clamshell_state::bottom::keyboard::find(clamshell_state::bottom::keyboard::Key::Named(clamshell_state::bottom::keyboard::Named::Backspace));
    let d = frames(&s);
    assert_eq!(shortcut(&s, &d, PadInput::X), backspace.map(|b| PointerEvent::Activate(Id::Key(b)).into()));
    assert_eq!(shortcut(&s, &d, PadInput::Y), None);
}

/// B goes back on the screen the pad is on, as it shows: a keymap's screen left open on the settings
/// tab isn't gone back in from another tab.
#[test]
fn b_goes_back_only_in_what_is_shown() {
    use clamshell_state::profiles::picker::{Kind, ProfileId};
    let mut s = state();
    s.apply(PointerEvent::Activate(Id::Tab(Tab::Settings)).into(), &mut Vec::new());
    s.apply(PointerEvent::LongPress(Id::Settings(SettingsId::Tile(Setting::Keymap))).into(), &mut Vec::new());
    focus(&mut s, Id::Tab(Tab::Settings));
    let keymap_back = PointerEvent::Activate(Id::Profile(Kind::Keymap, ProfileId::Back)).into();
    assert_eq!(back(&s, &frames(&s)), Some(keymap_back), "the keymaps' screen shown");
    s.apply(PointerEvent::Activate(Id::Tab(Tab::Dock)).into(), &mut Vec::new());
    focus(&mut s, Id::Tab(Tab::Dock));
    assert_eq!(back(&s, &frames(&s)), None, "the dock shown: nothing to go back from");
}

/// Picking, B cancels, Left goes out of the open folder and Right opens the selected one.
#[test]
fn picking_b_cancels_and_left_and_right_go_through_folders() {
    let mut s = state();
    let files = s.library_view().library().collections.iter().position(|c| c.name == "Files").unwrap_or(0);
    s.apply(PointerEvent::Activate(Id::LibraryView(LibraryViewId::Collection(files as u16))).into(), &mut Vec::new());
    s.apply(PointerEvent::Activate(Id::LibraryView(LibraryViewId::Launch)).into(), &mut Vec::new());
    assert!(s.library_view().group().is_some(), "in Home");
    s.apply(
        Event::Portal(clamshell_state::PortalEvent::Asked(clamshell_state::FileRequest {
            id: 1,
            title: String::new(),
            asks: clamshell_state::Asks::Open { folder: true },
            patterns: Vec::new(),
            asker: Vec::new(),
            folder: Some("/home/thor".into()),
        })),
        &mut Vec::new(),
    );
    assert!(s.library_view().pick().is_some());
    let g = entry(&s, s.library_view().cursor().index);
    focus(&mut s, g);
    let d = frames(&s);
    assert_eq!(back(&s, &d), Some(PointerEvent::Activate(Id::LibraryView(LibraryViewId::CancelPick)).into()));
    let memory = Screens::default();
    assert_eq!(navigate(&s, &d, &memory, Dir::Left).next(), Some(PointerEvent::Activate(Id::LibraryView(LibraryViewId::Up)).into()));
}

/// The Device view's focus starts on its first row.
#[test]
fn the_device_views_focus_starts_on_its_first_row() {
    let account = clamshell_state::setup::account::Account::NoHelper;
    let mut s = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    s.apply(Event::Entry("builtin:device".into(), clamshell_state::EntryAct::Play), &mut Vec::new());
    assert_eq!(s.top(), clamshell_state::Top::App { app: clamshell_state::BuiltinApp::Device, view: 0 });
    assert_eq!(default_focus(&frames(&s), Screen::Top), Some(Id::Device(clamshell_state::DeviceId::Wifi)));
}

/// When the main screen shows another view, the focus starts where that view says: the Device
/// view's first row, the Library's selection, the edit mode's row.
#[test]
#[allow(clippy::expect_used)]
fn the_focus_starts_where_the_view_shown_says() {
    use clamshell_state::library_view::edit::EditId;
    use clamshell_state::{DeviceId, EntryAct, Init};
    let account = clamshell_state::setup::account::Account::NoHelper;
    let state = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    let mut core = clamshell_ui::Core::new(state, crate::VIEWS, || {}).expect("a core");
    for screen in Screen::BOTH {
        core.resize(screen, (1280, 720), 1);
    }
    let device = || Event::Entry("builtin:device".into(), EntryAct::Play);
    core.handle(device());
    assert_eq!(core.state().pointer().focus(), Some(&Id::Device(DeviceId::Wifi)));
    core.handle(Event::Home);
    let selection = core.state().library_view().selected().cloned().map(|id| Id::LibraryView(clamshell_state::LibraryViewId::Entry(id)));
    assert_eq!(core.state().pointer().focus(), selection.as_ref());
    core.handle(device());
    core.handle(PointerEvent::Activate(Id::Device(DeviceId::EditLibrary)).into());
    let row = core.state().library_view().edit().map(|e| Id::from(EditId::Row(e.cursor() as u16)));
    assert_eq!(core.state().pointer().focus(), row.as_ref());
}

/// In the Library's list, up and down step through the games, counted from the focused one; left and right
/// switch tabs; past the last game, down goes on by direction to the second screen. A shoulder moves a
/// page and a trigger to the end.
#[test]
fn the_librarys_list_takes_the_pads_moves() {
    use clamshell_state::LibraryViewEvent;
    let mut s = state();
    let memory = Screens::default();
    let g = entry(&s, 0);
    focus(&mut s, g);
    let d = frames(&s);
    assert_eq!(navigate(&s, &d, &memory, Dir::Down).next(), Some(LibraryViewEvent::ListStep(1).into()));
    assert_eq!(navigate(&s, &d, &memory, Dir::Right).next(), Some(LibraryViewEvent::CollectionStep(1).into()));
    let page = s.library_view().rows() as i32;
    assert_eq!(clamshell_ui::input::focus::shoulder(&s, &d, -1).collect::<Vec<_>>(), vec![LibraryViewEvent::ListStep(-page).into()], "a page");
    let len = s.library_view().list().len() as i32;
    assert_eq!(clamshell_ui::input::focus::trigger(&s, &d, 1), Some(LibraryViewEvent::ListStep(len).into()), "the last entry");
    // The focus came up from the second screen onto entry 1, while entry 0 is selected.
    let g = entry(&s, 1);
    focus(&mut s, g);
    let d = frames(&s);
    assert_eq!(navigate(&s, &d, &memory, Dir::Down).next(), Some(LibraryViewEvent::ListStep(2).into()), "to entry 2");
    assert_eq!(navigate(&s, &d, &memory, Dir::Up).next(), Some(LibraryViewEvent::ListStep(0).into()), "to entry 0");
    // The last game: down goes on to the second screen.
    s.apply(LibraryViewEvent::ListStep(len).into(), &mut Vec::new());
    let last = entry(&s, len as usize - 1);
    focus(&mut s, last);
    let d = frames(&s);
    let below = navigate(&s, &d, &memory, Dir::Down).next();
    assert!(matches!(&below, Some(Event::Pointer(PointerEvent::Focus(id))) if !matches!(id, Id::LibraryView(_))), "{below:?}");
}

/// While a dock tile is moved, the mode the dock draws takes the pad's buttons: Back ends the move as B
/// does, and on a desktop so does Enter, rather than pressing what is focused underneath.
#[test]
fn a_dock_tiles_move_takes_back_and_enter() {
    use clamshell_state::DockId;
    let account = clamshell_state::setup::account::Account::NoHelper;
    let state = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    let mut core = clamshell_ui::Core::new(state, crate::VIEWS, || {}).expect("a core");
    for screen in Screen::BOTH {
        core.resize(screen, (1280, 720), 1);
    }
    let start_moving = |core: &mut clamshell_ui::Core| {
        core.handle(PointerEvent::Activate(Id::Tab(Tab::Dock)).into());
        core.handle(PointerEvent::LongPress(Id::Dock(DockId::Entry(0))).into());
        core.handle(PointerEvent::Activate(Id::Dock(DockId::Move)).into());
        assert!(core.state().dock().moving().is_some());
    };
    start_moving(&mut core);
    core.handle(Event::Pad(PadInput::Back));
    assert!(core.state().dock().moving().is_none(), "Back: done");
    start_moving(&mut core);
    core.key(xkeysym::Keysym::Return, true);
    core.key(xkeysym::Keysym::Return, false);
    assert!(core.state().dock().moving().is_none(), "Enter: done");
}

/// A held on a drawn key repeats it, and on a modifier long-presses it, as the keyboard declares.
#[test]
fn a_held_on_a_key_repeats_and_on_a_modifier_long_presses() {
    use clamshell_state::bottom::keyboard::{self, Key, Modifier};
    use clamshell_ui::input::focus::{PadPress, press};
    use clamshell_ui::input::{Action, Input, Source, Timer};
    let mut s = state();
    s.apply(PointerEvent::Activate(Id::Tab(Tab::Keyboard)).into(), &mut Vec::new());
    for (key, repeats) in [(Key::Char('a'), true), (Key::Mod(Modifier::Shift), false)] {
        let id = Id::Key(keyboard::find(key).expect("on the keyboard"));
        focus(&mut s, id.clone());
        let pressed = press(&s, &frames(&s), &Screens::default());
        assert!(matches!(pressed, Some(PadPress::Press(..))), "{key:?}: {pressed:?}");
        let Some(PadPress::Press(pressed, hold)) = pressed else { continue };
        let mut input = Input::default();
        let now = std::time::Instant::now();
        let mut held = Vec::new();
        input.press(Source::PadA, pressed, hold, now, &mut held);
        held.clear();
        input.timer(Source::PadA, Timer::Hold, &s, now, &mut held);
        let expected = if repeats { PointerEvent::Activate(id) } else { PointerEvent::LongPress(id) };
        assert!(held.contains(&Action::Emit(expected.into())), "{key:?}: {held:?}");
    }
}

/// On the Device view's Controllers section, the pad's left and right step the focused row's value: the
/// count of players, then a controller's player within it.
#[test]
fn left_and_right_step_the_players_and_a_controllers_player() {
    use clamshell_state::DeviceId;
    use clamshell_state::device_view::controllers::ControllerEvent;
    let account = clamshell_state::setup::account::Account::NoHelper;
    let mut s = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    s.apply(Event::Entry("builtin:device".into(), clamshell_state::EntryAct::Play), &mut Vec::new());
    s.apply(Event::Controller(ControllerEvent::Connected { key: "pad".into(), name: "pad".into() }), &mut Vec::new());
    let memory = Screens::default();
    s.apply(PointerEvent::Focus(Id::Device(DeviceId::Players)).into(), &mut Vec::new());
    let d = frames(&s);
    assert_eq!(navigate(&s, &d, &memory, Dir::Right).next(), Some(Event::Controller(ControllerEvent::StepCount(1))));
    assert_eq!(navigate(&s, &d, &memory, Dir::Left).next(), Some(Event::Controller(ControllerEvent::StepCount(-1))));
    s.apply(PointerEvent::Focus(Id::Device(DeviceId::Controller(0))).into(), &mut Vec::new());
    let d = frames(&s);
    assert_eq!(navigate(&s, &d, &memory, Dir::Right).next(), Some(Event::Controller(ControllerEvent::Step(0, 1))));
    assert!(
        matches!(navigate(&s, &d, &memory, Dir::Up).next(), Some(Event::Pointer(PointerEvent::Focus(Id::Device(DeviceId::Players))))),
        "up goes by direction"
    );
}

fn settings_core() -> clamshell_ui::Core {
    let account = clamshell_state::setup::account::Account::NoHelper;
    let state = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    let mut core = clamshell_ui::Core::new(state, crate::VIEWS, || {}).expect("a core");
    for screen in Screen::BOTH {
        core.resize(screen, (1280, 720), 1);
    }
    core.handle(Event::tick(1_760_000_000));
    core.handle(PointerEvent::Activate(Id::Tab(Tab::Settings)).into());
    core.handle(PointerEvent::Focus(Id::Settings(SettingsId::Tile(Setting::FpsCap))).into());
    for layer in [
        clamshell_ui::Layer::Screen(Screen::Top),
        clamshell_ui::Layer::Screen(Screen::Bottom),
        clamshell_ui::Layer::Overlay(Screen::Top),
        clamshell_ui::Layer::Overlay(Screen::Bottom),
    ] {
        core.record(layer, false);
    }
    core.frames_done();
    core
}

#[test]
fn enter_refreshes_targets_when_a_menu_opens_before_the_next_frame() {
    for keyboard in [true, false] {
        let mut core = settings_core();
        core.handle(PointerEvent::LongPress(Id::Settings(SettingsId::Tile(Setting::FpsCap))).into());
        // No intervening frame: the recorded FPS tile is now hidden by its menu.
        if keyboard {
            core.key(xkeysym::Keysym::Return, true);
            core.key(xkeysym::Keysym::Return, false);
        } else {
            core.handle(Event::Pad(PadInput::A(true)));
            core.handle(Event::Pad(PadInput::A(false)));
        }
        assert_eq!(core.state().panel().tile_value(Setting::FpsCap), 0);
        assert!(core.state().pointer().pressed().is_none());
    }
    let mut core = settings_core();
    core.key(xkeysym::Keysym::Return, true);
    core.key(xkeysym::Keysym::Return, false);
    assert_eq!(core.state().panel().tile_value(Setting::FpsCap), 30, "ordinary Enter still activates its target");
    assert!(core.state().pointer().pressed().is_none());
}

#[test]
fn enter_releases_its_original_press_when_a_mode_appears() {
    use clamshell_state::DockId;
    let mut core = settings_core();
    core.key(xkeysym::Keysym::Return, true);
    assert!(core.state().pointer().pressed().is_some());
    core.handle(PointerEvent::Activate(Id::Tab(Tab::Dock)).into());
    core.handle(PointerEvent::LongPress(Id::Dock(DockId::Entry(0))).into());
    core.handle(PointerEvent::Activate(Id::Dock(DockId::Move)).into());
    assert!(core.state().dock().moving().is_some());
    // The release ends Enter's press even though a mode now takes A. It must not release PadA.
    core.key(xkeysym::Keysym::Return, false);
    assert!(core.state().pointer().pressed().is_none());
    assert!(core.state().dock().moving().is_some());
    core.key(xkeysym::Keysym::Return, true);
    assert!(core.state().dock().moving().is_none(), "a fresh mode takes the next Enter");
    core.key(xkeysym::Keysym::Return, false);
    assert!(core.state().pointer().pressed().is_none(), "a mode disappearing leaves no held press");
}

/// Select moving the pad from a game to the second screen brings the focus there, whether it comes from
/// the pad (as the pad thread sends it, while the core is handling events) or a desktop's Tab key.
#[test]
fn select_from_a_game_brings_the_focus_to_the_second_screen() {
    for via_key in [true, false] {
        let account = clamshell_state::setup::account::Account::NoHelper;
        let state = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
        let mut core = clamshell_ui::Core::new(state, crate::VIEWS, || {}).expect("a core");
        for screen in Screen::BOTH {
            core.resize(screen, (1280, 720), 1);
        }
        core.handle(Event::tick(1_760_000_000));
        let launch = clamshell_state::LaunchUnit { key: clamshell_library::key_of("zelda-lttp"), secs: 1, n: 0 };
        core.handle(Event::Units(vec![launch.clone()]));
        let window = clamshell_state::session::windows::WindowFacts { id: 1, app_id: "game".into(), unit: Some(launch.service()), ..Default::default() };
        core.handle(clamshell_state::WindowEvent::Opened(window).into());
        core.handle(clamshell_state::WindowEvent::Activate(1).into());
        for layer in [clamshell_ui::Layer::Screen(Screen::Top), clamshell_ui::Layer::Screen(Screen::Bottom)] {
            core.record(layer, false);
        }
        core.frames_done();
        assert_eq!(core.state().pad().route(), clamshell_state::PadRoute::Game);
        let on_top = core.state().pointer().focus().cloned();
        assert!(matches!(on_top, Some(Id::LibraryView(_))), "the focus is left on the Library: {on_top:?}");
        let switch = |core: &mut clamshell_ui::Core| match via_key {
            true => core.key(xkeysym::Keysym::Tab, true),
            false => core.handle(Event::Pad(PadInput::Switch)),
        };
        switch(&mut core);
        assert_eq!(core.state().pad().route(), clamshell_state::PadRoute::Ui, "via_key {via_key}");
        assert_eq!(core.state().pointer().focus(), Some(&Id::Tab(core.state().bottom().tab())), "via_key {via_key}: the focus on the second screen");
        // Moved and switched away and back, it comes back where it was.
        core.handle(PointerEvent::Focus(Id::Tab(Tab::Wifi)).into());
        switch(&mut core);
        assert_eq!(core.state().pad().route(), clamshell_state::PadRoute::Game);
        core.handle(PointerEvent::Focus(on_top.clone().expect("a focus")).into());
        switch(&mut core);
        assert_eq!(core.state().pointer().focus(), Some(&Id::Tab(Tab::Wifi)), "via_key {via_key}: where it was");
    }
}

/// The edit form's options are a scrolled list: with more folders than fit, the pad goes down through
/// all of them and the list follows, so the last can be chosen.
#[test]
fn every_option_of_a_long_choice_list_is_reached() {
    use clamshell_state::ListId;
    use clamshell_state::library_view::edit::EditId;
    let mut library = clamshell_library::demo::library();
    let mut config = clamshell_library::demo::config();
    for i in 0..30 {
        let place = clamshell_library::config::Place { id: format!("p{i}"), name: format!("Folder {i}"), within: Some("games".into()), ..Default::default() };
        config.places.push(place);
    }
    library.config = Some(std::sync::Arc::new(config));
    let state = State::new(Init { library: Some(library), ..Init::default() });
    let mut core = clamshell_ui::Core::new(state, crate::VIEWS, || {}).expect("a core");
    core.resize(Screen::Top, (1920, 1080), 1);
    core.resize(Screen::Bottom, (1240, 1080), 1);
    let tap = |core: &mut clamshell_ui::Core, id: Id| core.handle(PointerEvent::Activate(id).into());
    let edit = |id: EditId| Id::LibraryView(LibraryViewId::Edit(id));
    let tools = core.state().library_view().library().collections.iter().position(|c| c.name == "Tools").unwrap_or(0);
    tap(&mut core, Id::LibraryView(LibraryViewId::Collection(tools as u16)));
    for _ in 0..2 {
        tap(&mut core, Id::LibraryView(LibraryViewId::Entry("builtin:device".into())));
    }
    for id in [Id::Device(clamshell_state::DeviceId::EditLibrary), edit(EditId::Sources), edit(EditId::Open), edit(EditId::Field(3))] {
        tap(&mut core, id);
    }
    let len = core.state().lists().len(ListId::EditChoices);
    assert_eq!(len, 40, "the ten places of the demo and thirty more");
    let draw = |core: &mut clamshell_ui::Core| {
        core.record(clamshell_ui::Layer::Screen(Screen::Top), false);
        core.frames_done();
    };
    draw(&mut core);
    core.handle(PointerEvent::Focus(edit(EditId::Choice(0))).into());
    for _ in 1..len {
        draw(&mut core);
        core.handle(Event::Pad(PadInput::Down));
    }
    assert_eq!(core.state().pointer().focus(), Some(&edit(EditId::Choice(len as u16 - 1))));
    assert!(core.state().lists().scroll(ListId::EditChoices).offset() > 0.0, "the list scrolled");
    core.handle(Event::Pad(PadInput::A(true)));
    core.handle(Event::Pad(PadInput::A(false)));
    let form = core.state().library_view().edit().and_then(|e| e.form()).expect("the form");
    assert_eq!(form.item.as_ref().value(&clamshell_library::demo::config(), clamshell_state::library_view::form::Field::Place).to_string(), "p29");
}

/// Notifications over the second screen are reached by the pad: down from the bar goes to the newest,
/// not to what they cover, and A acts on it as a tap does.
#[test]
fn the_pad_reaches_notifications_and_not_what_they_cover() {
    use clamshell_state::notifications::{Notification, NotificationEvent, NotificationId, Urgency};
    let account = clamshell_state::setup::account::Account::NoHelper;
    let state = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    let mut core = clamshell_ui::Core::new(state, crate::VIEWS, || {}).expect("a core");
    core.resize(Screen::Top, (1920, 1080), 1);
    core.resize(Screen::Bottom, (1240, 1080), 1);
    core.handle(Event::tick(1_760_000_000));
    core.handle(PointerEvent::Activate(Id::Tab(Tab::Settings)).into());
    for id in 1..=2 {
        let n = Notification {
            id: NotificationId::Bus(id),
            app: "mail".into(),
            summary: format!("note {id}"),
            body: "a line".into(),
            urgency: Urgency::Normal,
            action: None,
            timeout_ms: 0,
        };
        core.handle(NotificationEvent::Notified(Box::new(n)).into());
    }
    let draw = |core: &mut clamshell_ui::Core| {
        for layer in [clamshell_ui::Layer::Screen(Screen::Top), clamshell_ui::Layer::Screen(Screen::Bottom), clamshell_ui::Layer::Overlay(Screen::Bottom)] {
            core.record(layer, false);
        }
        core.frames_done();
    };
    draw(&mut core);
    core.handle(PointerEvent::Focus(Id::Tab(Tab::Settings)).into());
    core.handle(Event::Pad(PadInput::Down));
    let newest = Id::Notification { id: NotificationId::Bus(2), close: false };
    assert_eq!(core.state().pointer().focus(), Some(&newest), "down from the bar: the newest notification");
    draw(&mut core);
    core.handle(Event::Pad(PadInput::Right));
    assert_eq!(core.state().pointer().focus(), Some(&Id::Notification { id: NotificationId::Bus(2), close: true }), "its close mark");
    draw(&mut core);
    core.handle(Event::Pad(PadInput::A(true)));
    core.handle(Event::Pad(PadInput::A(false)));
    assert_eq!(core.state().notifications().len(), 1, "closed");
    assert!(core.state().notifications().iter().all(|n| n.id == NotificationId::Bus(1)));
    // Down from the last notification goes to the screen's first target below them.
    draw(&mut core);
    core.handle(PointerEvent::Focus(Id::Notification { id: NotificationId::Bus(1), close: false }).into());
    core.handle(Event::Pad(PadInput::Down));
    let below = core.state().pointer().focus().cloned();
    assert!(matches!(below, Some(Id::Settings(SettingsId::Tile(_)))), "a tile, not the scope tabs the notification covers: {below:?}");
}

/// The Device view at the Thor's size: its rows end inside the screen, clear of its edge, and the two
/// columns keep a gap between them.
#[test]
fn the_device_view_fits_the_screen() {
    use clamshell_state::DeviceId;
    let account = clamshell_state::setup::account::Account::NoHelper;
    let mut s = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    s.apply(Event::Entry("builtin:device".into(), clamshell_state::EntryAct::Play), &mut Vec::new());
    let (w, h) = (1920.0, 1080.0);
    let drawn = clamshell_ui::PadFrames::new(crate::VIEWS, (1920, 1080), (1240, 1080)).record(&s).drawn(Screen::Top);
    let rect = |id: DeviceId| drawn.iter().find(|t| t.id == Id::Device(id)).map(|t| t.rect).expect("drawn");
    for t in &drawn {
        let [x, y, tw, th] = t.rect;
        assert!(x >= 0.0 && y >= 0.0 && x + tw <= w && y + th <= h, "{:?} within the screen: {:?}", t.id, t.rect);
    }
    let close = rect(DeviceId::Close);
    assert!(close[1] + close[3] <= h - 20.0, "Close clear of the screen's edge: {close:?}");
    let (left, players) = (rect(DeviceId::Zone), rect(DeviceId::Players));
    assert!(left[0] + left[2] + 10.0 <= players[0], "a gutter between the columns: {left:?}, {players:?}");
}

/// Off the device, the Device view's password and remote login rows are still there to tap and focus,
/// dimmed, as the time tab's "Set automatically" is.
#[test]
fn unavailable_rows_are_still_focusable() {
    use clamshell_state::{DeviceId, TimeId};
    let account = clamshell_state::setup::account::Account::NoHelper;
    let mut s = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    s.apply(Event::Entry("builtin:device".into(), clamshell_state::EntryAct::Play), &mut Vec::new());
    let focusable = |s: &State| clamshell_ui::PadFrames::new(crate::VIEWS, (1920, 1080), (1240, 1080)).record(s).focusable(s);
    for id in [DeviceId::Password, DeviceId::Ssh] {
        assert!(focusable(&s).iter().any(|t| t.id == Id::Device(id)), "{id:?} focusable");
    }
    s.apply(clamshell_state::PointerEvent::Activate(Id::Tab(Tab::Time)).into(), &mut Vec::new());
    assert!(focusable(&s).iter().any(|t| t.id == Id::Time(TimeId::Ntp)), "Set automatically focusable");
}

/// When the Library's tabs don't all fit, ‹ and › are there to tap: each is the nearest tab hidden that
/// way, which a tap opens and brings into view.
#[test]
fn the_tabs_hidden_past_an_end_are_tapped_through_their_marker() {
    use clamshell_state::library_view::edit::EditId;
    let account = clamshell_state::setup::account::Account::NoHelper;
    let mut s = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    s.apply(Event::Entry("builtin:device".into(), clamshell_state::EntryAct::Play), &mut Vec::new());
    s.apply(PointerEvent::Activate(Id::Device(clamshell_state::DeviceId::EditLibrary)).into(), &mut Vec::new());
    let tabs = |s: &State| {
        let drawn = clamshell_ui::PadFrames::new(crate::VIEWS, (1920, 1080), (1240, 1080)).record(s).drawn(Screen::Top);
        drawn
            .into_iter()
            .filter_map(|t| match t.id {
                Id::LibraryView(LibraryViewId::Edit(EditId::Tab(i))) => Some((i, t.rect)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // The markers are as narrow as their mark; the tabs are wider.
    let marker = |shown: &[(u16, [f32; 4])], i: u16| shown.iter().any(|(at, r)| *at == i && r[2] < 60.0);
    let shown = tabs(&s);
    let hidden = shown.iter().map(|(i, _)| *i).max().expect("tabs drawn");
    assert!(marker(&shown, hidden), "› is the first tab hidden after: {shown:?}");
    assert_eq!(s.library_view().edit().map(|e| e.tab()), Some(0));
    s.apply(PointerEvent::Activate(Id::LibraryView(LibraryViewId::Edit(EditId::Tab(hidden)))).into(), &mut Vec::new());
    assert_eq!(s.library_view().edit().map(|e| e.tab()), Some(usize::from(hidden)), "the hidden tab opened");
    let shown = tabs(&s);
    assert!(shown.iter().any(|(i, r)| *i == hidden && r[2] >= 60.0), "and shown as a tab: {shown:?}");
    assert!(marker(&shown, 0), "‹ is the tab hidden before: {shown:?}");
}

/// On the brightness tab the pad reaches the Screens off button below the idle times, and its A turns
/// both screens off. A finger that then comes down on the brightness row wakes them and sets nothing,
/// and one that comes down on nothing and moves wakes them without pointing.
#[test]
fn the_screens_off_button_is_pressed_with_a_and_the_waking_touch_sets_nothing() {
    use clamshell_state::idle::{IdleEvent, Stage};
    use clamshell_state::{Control, Level, LevelEvent};
    use clamshell_ui::input::{End, Source};
    let state = State::new(Init { library: Some(clamshell_library::demo::library()), ..Init::default() });
    let mut core = clamshell_ui::Core::new(state, crate::VIEWS, || {}).expect("a core");
    for screen in Screen::BOTH {
        core.resize(screen, (1280, 720), 1);
    }
    core.handle(Event::tick(1_760_000_000));
    core.handle(Event::Idle(IdleEvent::Watching(true)));
    core.handle(LevelEvent::Set(Level::Brightness, 60).into());
    core.handle(PointerEvent::Activate(Id::Tab(Tab::Brightness)).into());
    let draw = |core: &mut clamshell_ui::Core| {
        for layer in [clamshell_ui::Layer::Screen(Screen::Top), clamshell_ui::Layer::Screen(Screen::Bottom)] {
            core.record(layer, false);
        }
        core.frames_done();
        while core.next_effect().is_some() {}
    };
    draw(&mut core);
    core.handle(PointerEvent::Focus(Id::Control(Control::Setting(Setting::ScreenOff))).into());
    core.handle(Event::Pad(PadInput::Down));
    assert_eq!(core.state().pointer().focus(), Some(&Id::ScreensOff), "below the screens-off time");
    core.handle(Event::Pad(PadInput::A(true)));
    core.handle(Event::Pad(PadInput::A(false)));
    assert_eq!(core.state().idle().stage(), Stage::Off);
    assert!(core.state().bottom_off(), "both screens");
    draw(&mut core);
    let level = frames(core.state()).drawn(Screen::Bottom).iter().find(|t| t.id == Id::Level(Level::Brightness)).map(|t| t.rect).expect("the brightness row");
    let finger = Source::Touch(1);
    let at = (f64::from(level[0] + level[2] * 0.1), f64::from(level[1] + level[3] / 2.0));
    core.handle(Event::tick(1_760_000_030));
    core.press(finger, Screen::Bottom, at, 30_000);
    let now = core.at(30_100);
    core.up(finger, End::Release, now);
    assert_eq!(core.state().idle().stage(), Stage::Awake, "woken");
    assert_eq!(core.state().levels().level(Level::Brightness), Some(60), "the touch set nothing");

    // Off again, a finger that wakes them on nothing below the bar and moves doesn't point, so the tab
    // isn't faded; the same move once they are on points.
    core.handle(Event::tick(1_760_000_040));
    core.handle(Event::Pad(PadInput::A(true)));
    core.handle(Event::Pad(PadInput::A(false)));
    assert_eq!(core.state().idle().stage(), Stage::Off);
    draw(&mut core);
    let targets = frames(core.state()).drawn(Screen::Bottom);
    let on = |x: f32, y: f32, r: &[f32; 4]| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3];
    let (x, y) = (0..24)
        .flat_map(|i| (0..12).map(move |j| (40.0 + 50.0 * i as f32, 300.0 + 30.0 * j as f32)))
        .find(|&(x, y)| !targets.iter().any(|t| on(x, y, &t.rect) || on(x + 100.0, y, &t.rect)))
        .expect("nothing under the finger");
    let swipe = |core: &mut clamshell_ui::Core, time: u32| {
        core.press(finger, Screen::Bottom, (f64::from(x), f64::from(y)), time);
        core.moved(finger, (f64::from(x + 100.0), f64::from(y)), time + 50);
        let moved = core.at(time + 50);
        core.run(moved);
        let pointing = core.state().bottom().pointing();
        let now = core.at(time + 100);
        core.up(finger, End::Release, now);
        pointing
    };
    core.handle(Event::tick(1_760_000_050));
    assert!(!swipe(&mut core, 50_000), "the waking finger doesn't point");
    assert_eq!(core.state().idle().stage(), Stage::Awake, "woken");
    core.handle(Event::tick(1_760_000_053));
    assert!(swipe(&mut core, 53_000), "once on, the same finger points");
}

/// On Help the focus starts on Close, the shoulders page through its lines and the triggers go to their
/// ends, down goes on to the second screen, and B closes it.
#[test]
fn on_help_the_pad_scrolls_and_b_closes() {
    use clamshell_state::{BuiltinApp, EntryAct, ListEvent, ListId};
    let mut s =
        State::new(Init { library: Some(clamshell_library::demo::library()), account: clamshell_state::setup::account::Account::NoHelper, ..Init::default() });
    s.apply(Event::Entry(BuiltinApp::Help.id().into(), EntryAct::Play), &mut Vec::new());
    let d = frames(&s);
    assert_eq!(default_focus(&d, Screen::Top), Some(Id::CloseHelp));
    focus(&mut s, Id::CloseHelp);
    // (As the frame reports how many lines show.)
    s.apply(ListEvent::Visible(ListId::Help, 12.5).into(), &mut Vec::new());
    let d = frames(&s);
    let page = 12.0;
    assert!(shoulder(&s, &d, 1).eq([ListEvent::Scroll(ListId::Help, page).into()]));
    assert_eq!(trigger(&s, &d, -1), Some(ListEvent::Scroll(ListId::Help, -(clamshell_state::help::rows() as f32)).into()));
    let up = navigate(&s, &d, &Screens::default(), Dir::Up).next();
    assert!(matches!(up, None | Some(Event::Pointer(PointerEvent::Focus(Id::CloseHelp)))), "nothing above: {up:?}");
    assert!(
        matches!(navigate(&s, &d, &Screens::default(), Dir::Down).next(), Some(Event::Pointer(PointerEvent::Focus(id))) if !id.on_top()),
        "on to the second screen"
    );
    assert_eq!(back(&s, &d), Some(PointerEvent::Activate(Id::CloseHelp).into()));
}

/// Left and right switch the Library's tab in one press each, from a tab with entries and from one with
/// nothing in it alike, as tabs with nothing in them are on a fresh library (Favourites, Films): the
/// focus on an empty tab is on the tab, from which they switch tabs too, not a stop of its own.
#[test]
#[allow(clippy::expect_used)]
fn left_and_right_switch_tabs_in_one_press_each() {
    let mut library = clamshell_library::demo::library();
    let empty = |name: &str| clamshell_library::Collection { hint: "Nothing here yet".into(), ..clamshell_library::Collection::new(name, Vec::new()) };
    library.collections.insert(1, empty("Films"));
    library.collections.insert(2, empty("Music"));
    let account = clamshell_state::setup::account::Account::NoHelper;
    let state = State::new(Init { library: Some(library), account, ..Init::default() });
    let mut core = clamshell_ui::Core::new(state, crate::VIEWS, || {}).expect("a core");
    for screen in Screen::BOTH {
        core.resize(screen, (1280, 720), 1);
    }
    let names = |core: &clamshell_ui::Core| -> Vec<String> { core.state().library_view().library().collections.iter().map(|c| c.name.clone()).collect() };
    let n = names(&core).len();
    let empty_at = |core: &clamshell_ui::Core| core.state().library_view().collection().is_some_and(|c| c.entries.is_empty());
    for (dir, step) in [(PadInput::Right, 1), (PadInput::Left, -1)] {
        // From the first tab, which has entries, then from an empty one.
        for start in [0, 1] {
            // The tab tapped, the pad's focus on where the Library has it (the tap hid the ring).
            core.handle(PointerEvent::Activate(Id::LibraryView(LibraryViewId::Collection(start as u16))).into());
            core.handle(PointerEvent::Focus(core.state().library_view().focus().expect("a tab")).into());
            assert_eq!(empty_at(&core), start == 1, "{:?}", names(&core));
            let mut at = start as i64;
            for press in 0..2 * n {
                core.handle(Event::Pad(dir));
                at = (at + step).rem_euclid(n as i64);
                let current = core.state().library_view().current();
                assert_eq!(current as i64, at, "{dir:?} from tab {start}, press {press}: {:?}", names(&core));
                // The focus is on the tab's selection, or on the tab itself when it has none.
                let selected = core.state().library_view().selected().cloned().map(|g| Id::LibraryView(LibraryViewId::Entry(g)));
                let on = selected.unwrap_or(Id::LibraryView(LibraryViewId::Collection(current as u16)));
                assert_eq!(core.state().pointer().focus(), Some(&on), "{dir:?} from tab {start}, press {press}");
            }
        }
    }
}

/// The settings' level tabs: the pad comes into the row on the current tab, even from below another,
/// and left and right open the tab beside, the focus with them, so the focused tab is always the current
/// one. Past the row's ends the focus stays.
#[test]
fn the_pad_opens_the_level_tab_it_moves_to() {
    use clamshell_state::SettingsLevel;
    let account = clamshell_state::setup::account::Account::NoHelper;
    let mut s = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    s.apply(PointerEvent::Activate(Id::Tab(Tab::Settings)).into(), &mut Vec::new());
    let scopes = |s: &State| {
        let mut drawn: Vec<_> = frames(s).drawn(Screen::Bottom).into_iter().filter(|t| matches!(t.id, Id::Settings(SettingsId::Scope(_)))).collect();
        drawn.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        drawn.into_iter().map(|t| t.id).collect::<Vec<_>>()
    };
    let tabs = scopes(&s);
    assert!(tabs.len() >= 2, "the selection has levels of its own: {tabs:?}");
    let apply = |s: &mut State, events: Vec<Event>| {
        for e in events {
            s.apply(e, &mut Vec::new());
        }
    };
    let shown = |s: &State| Id::Settings(SettingsId::Scope(s.panel().level_shown()));
    s.apply(PointerEvent::Activate(tabs[0].clone()).into(), &mut Vec::new());
    assert_eq!(shown(&s), Id::Settings(SettingsId::Scope(SettingsLevel::Global)));
    focus(&mut s, tabs[0].clone());
    let memory = Screens::default();
    for (i, tab) in tabs.iter().enumerate().skip(1) {
        let events: Vec<_> = navigate(&s, &frames(&s), &memory, Dir::Right).collect();
        assert_eq!(events, vec![PointerEvent::Focus(tab.clone()).into(), PointerEvent::Activate(tab.clone()).into()], "right to tab {i}");
        apply(&mut s, events);
        assert_eq!((shown(&s), s.pointer().focus()), (tab.clone(), Some(tab)), "tab {i} opened, focused");
    }
    let last = tabs.last().cloned();
    let events: Vec<_> = navigate(&s, &frames(&s), &memory, Dir::Right).collect();
    assert!(events.iter().all(|e| !matches!(e, Event::Pointer(PointerEvent::Activate(_)))), "past the end nothing opens: {events:?}");
    // From the grid's first tile, below All, up comes to the current tab, the last, and opens nothing.
    let tile = frames(&s)
        .drawn(Screen::Bottom)
        .into_iter()
        .filter(|t| matches!(t.id, Id::Settings(SettingsId::Tile(_))))
        .min_by(|a, b| (a.rect[1], a.rect[0]).partial_cmp(&(b.rect[1], b.rect[0])).expect("numbers"))
        .expect("a tile");
    focus(&mut s, tile.id);
    let events: Vec<_> = navigate(&s, &frames(&s), &memory, Dir::Up).collect();
    assert_eq!(events, vec![PointerEvent::Focus(last.clone().expect("a tab")).into()]);
    // Left from it opens the one before.
    apply(&mut s, events);
    let events: Vec<_> = navigate(&s, &frames(&s), &memory, Dir::Left).collect();
    apply(&mut s, events);
    assert_eq!(Some(shown(&s)), tabs.iter().rev().nth(1).cloned());
}

/// In the Library's edit mode, left and right on the places' tabs open the tab beside; from the last
/// place tab the focus goes on to + and then to Sources, which it opens. While a source's form is open
/// the pad stays off the tabs, since another tab would close the form unsaved.
#[test]
fn the_pad_opens_the_edit_modes_tabs_it_moves_to_but_not_from_a_form() {
    use clamshell_state::library_view::edit::{EditId, Panel};
    let account = clamshell_state::setup::account::Account::NoHelper;
    let mut s = State::new(Init { library: Some(clamshell_library::demo::library()), account, ..Init::default() });
    s.apply(Event::Entry("builtin:device".into(), clamshell_state::EntryAct::Play), &mut Vec::new());
    s.apply(PointerEvent::Activate(Id::Device(clamshell_state::DeviceId::EditLibrary)).into(), &mut Vec::new());
    let memory = Screens::default();
    let edit = |id: EditId| Id::LibraryView(LibraryViewId::Edit(id));
    let apply = |s: &mut State, events: Vec<Event>| {
        for e in events {
            s.apply(e, &mut Vec::new());
        }
    };
    let wide = |s: &State| clamshell_ui::PadFrames::new(crate::VIEWS, (1920, 1080), (1240, 1080)).record(s);
    focus(&mut s, edit(EditId::Tab(0)));
    let events: Vec<_> = navigate(&s, &wide(&s), &memory, Dir::Right).collect();
    assert_eq!(events, vec![PointerEvent::Focus(edit(EditId::Tab(1))).into(), PointerEvent::Activate(edit(EditId::Tab(1))).into()]);
    apply(&mut s, events);
    assert_eq!(s.library_view().edit().map(|e| e.tab()), Some(1));
    // Right along the row, through the hidden tabs, to + and on to Sources.
    let mut seen = Vec::new();
    for _ in 0..20 {
        let events: Vec<_> = navigate(&s, &wide(&s), &memory, Dir::Right).collect();
        apply(&mut s, events);
        let at = s.pointer().focus().cloned().expect("a focus");
        seen.push(at.clone());
        if at == edit(EditId::Sources) {
            break;
        }
    }
    assert!(seen.contains(&edit(EditId::NewTab)), "+ on the way: {seen:?}");
    assert_eq!(seen.last(), Some(&edit(EditId::Sources)), "{seen:?}");
    assert_eq!(s.library_view().edit().map(|e| e.panel()), Some(Panel::Sources), "Sources opened as the focus came to it");
    // A source's form open: no tab is reached by the pad.
    s.apply(PointerEvent::Activate(edit(EditId::Row(0))).into(), &mut Vec::new());
    s.apply(PointerEvent::Activate(edit(EditId::Row(0))).into(), &mut Vec::new());
    assert!(s.library_view().edit().is_some_and(|e| e.form().is_some()), "a form open");
    let reached = wide(&s).focusable(&s);
    let tabs: Vec<_> = reached
        .iter()
        .filter(|t| matches!(t.id, Id::LibraryView(LibraryViewId::Edit(EditId::Tab(_) | EditId::Sources | EditId::Runners | EditId::NewTab))))
        .collect();
    assert!(tabs.is_empty(), "{tabs:?}");
}
