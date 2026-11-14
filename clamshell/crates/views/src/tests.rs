use super::*;
use clamshell_state::profiles::picker::{Kind, ProfileId};
use clamshell_state::{Event, Id, Init, Reading, State, Status, Tab};
use clamshell_ui::gfx::images::Images;
use clamshell_ui::gfx::record::Recording;
use clamshell_ui::gfx::{Canvas, DrawCache};
use clamshell_ui::toolkit::{Scratch, Target};

/// Draws the second screen for `state` at `w` x `h`. Returns what can be tapped in it and what the
/// frame reports.
fn draw_bottom(state: &State, (w, h): (u32, u32), cache: &mut DrawCache) -> (Vec<Target>, clamshell_ui::toolkit::FrameOut) {
    let mut rec = Recording::default();
    let mut targets = Vec::new();
    let mut canvas = Canvas::new(&mut rec, (w, h), 1.0, cache);
    let (mut images, mut scratch) = (Images::synchronous(), Scratch::default());
    let mut f = Frame::new(&mut canvas, state, &mut images, &mut scratch, &mut targets);
    bottom(&mut f, Rect::new(0.0, 0.0, w as f32, h as f32));
    let out = f.finish();
    (targets, out)
}

/// The main screen drawn for `state`, at the device's size.
fn draw_top(state: &State) -> Recording {
    let mut cache = DrawCache::load();
    let mut rec = Recording::default();
    let mut targets = Vec::new();
    let mut canvas = Canvas::new(&mut rec, (1920, 1080), 1.0, &mut cache);
    let (mut images, mut scratch) = (Images::synchronous(), Scratch::default());
    let mut f = Frame::new(&mut canvas, state, &mut images, &mut scratch, &mut targets);
    top(&mut f, Rect::new(0.0, 0.0, 1920.0, 1080.0));
    f.finish();
    rec
}

/// The text drawn on the main screen for `state`, at the device's size.
fn top_text(state: &State) -> String {
    String::from_utf8_lossy(draw_top(state).all_text()).into_owned()
}

/// The Library is empty for a moment at start, while the library is read: it doesn't say that nothing was
/// found until the library has been read.
#[test]
fn an_unread_library_isnt_said_to_be_empty() {
    let unread = State::new(Init { library: None, ..Init::default() });
    assert!(!top_text(&unread).contains("No games"), "{}", top_text(&unread));
    let empty = State::new(Init { library: Some(clamshell_library::Library::default()), ..Init::default() });
    assert!(top_text(&empty).contains("No games or apps found"), "{}", top_text(&empty));
}

/// A tab with nothing in it, such as Games before any are copied in, says where its files go; a tab with
/// entries doesn't.
#[test]
fn an_empty_tab_says_where_its_files_go() {
    let mut library = clamshell_library::demo::library();
    let hint = "Nothing here yet: its files go in the folders in ~/Roms";
    library.collections.insert(0, clamshell_library::Collection { hint: hint.into(), ..clamshell_library::Collection::new("Empty", Vec::new()) });
    let mut state = State::new(Init { library: Some(library), ..Init::default() });
    assert!(top_text(&state).contains(hint), "{}", top_text(&state));
    state.apply(clamshell_state::LibraryViewEvent::CollectionStep(1).into(), &mut Vec::new());
    assert!(!top_text(&state).contains("Nothing here yet"), "{}", top_text(&state));
}

/// The current tab shows either the focus ring, while the pad's focus is on it (as an empty Library tab
/// has it), or the amber line under it, never both.
#[test]
fn a_focused_tab_has_the_ring_in_place_of_the_line() {
    use clamshell_state::{LibraryViewId, PointerEvent};
    use clamshell_ui::gfx::record::Op;
    let mut library = clamshell_library::demo::library();
    library.collections.insert(0, clamshell_library::Collection { hint: "Nothing here yet".into(), ..clamshell_library::Collection::new("Empty", Vec::new()) });
    let mut state = State::new(Init { library: Some(library), ..Init::default() });
    let tab = Id::LibraryView(LibraryViewId::Collection(0));
    assert_eq!(state.library_view().focus(), Some(tab.clone()));
    let tabs_h = (1080.0 * library_view::TABS_H) as i32;
    let amber = clamshell_ui::gfx::record::Rgba8::from(clamshell_ui::toolkit::style::Tone::Accent.color());
    // The rings and the amber lines over the tabs.
    let marks = |state: &State| {
        let cmds = draw_top(state).cmds().to_vec();
        let in_tabs = |c: &&clamshell_ui::gfx::record::Cmd| c.bounds.y0 < tabs_h;
        let rings = cmds.iter().filter(in_tabs).filter(|c| matches!(c.op, Op::Outline { .. })).count();
        let lines = cmds.iter().filter(in_tabs).filter(|c| matches!(c.op, Op::Fill { color, .. } | Op::HLine { color, .. } if color == amber)).count();
        (rings, lines)
    };
    state.apply(PointerEvent::Focus(tab.clone()).into(), &mut Vec::new());
    assert!(state.pointer().focused(&tab));
    assert_eq!(marks(&state), (1, 0), "focused: the ring alone");
    state.apply(PointerEvent::HideFocus.into(), &mut Vec::new());
    assert_eq!(marks(&state), (0, 1), "not focused: the line alone");
}

fn demo() -> State {
    let mut state = State::new(Init { library: Some(clamshell_library::demo::library()), ..Init::default() });
    state.apply(Event::tick(1_700_000_000), &mut Vec::new());
    state.apply(
        Event::Reading(Reading::Status(Status {
            battery: Some(50),
            volume: Some(50),
            brightness: Some(50),
            wifi: Some(clamshell_state::radios::wifi::Link { ssid: "home".into(), strength: 50 }),
            ..Status::default()
        })),
        &mut Vec::new(),
    );
    state
}

/// Whether two targets may overlap because one is drawn over the other on purpose: a list's area
/// under its rows, a stick's click on its cap, and the mouse's wheel on its buttons.
fn stacked(a: &Id, b: &Id) -> bool {
    // A list's area lies under its rows.
    if matches!(a, Id::List(_)) || matches!(b, Id::List(_)) {
        return true;
    }
    use clamshell_state::KeymapId::Input as K;
    use clamshell_state::keymap::{Button, Input, Side};
    // A stick's click sits on its cap.
    let click = |a: &Id, b: &Id| {
        matches!(
            (a, b),
            (Id::Keymap(K(Input::Stick(Side::Left))), Id::Keymap(K(Input::Button(Button::LS))))
                | (Id::Keymap(K(Input::Stick(Side::Right))), Id::Keymap(K(Input::Button(Button::RS))))
        )
    };
    // The mouse's wheel and its turns sit on its buttons.
    use clamshell_state::Target;
    use clamshell_state::keymap::{MouseButton, Output};
    let button = |id: &Id| matches!(id, Id::Keymap(clamshell_state::KeymapId::Target(Target::To(Output::Mouse(MouseButton::Left | MouseButton::Right)))));
    let wheel =
        |id: &Id| matches!(id, Id::Keymap(clamshell_state::KeymapId::Target(Target::To(Output::Mouse(MouseButton::Middle)) | Target::To(Output::Wheel(_)))));
    click(a, b) || (button(a) && wheel(b)) || (wheel(a) && button(b)) || click(b, a)
}

fn overlap(a: Rect, b: Rect) -> bool {
    let apart = a.x + a.w <= b.x + 0.5 || b.x + b.w <= a.x + 0.5 || a.y + a.h <= b.y + 0.5 || b.y + b.h <= a.y + 0.5;
    !apart
}

/// The keymap screens one after another, as a user goes through them, at the desktop's window size,
/// the Thor's screen and a narrow one. Targets stay within the area and none overlap except on purpose.
#[test]
fn the_keymap_screens_lay_out() {
    use clamshell_state::keymap::{Button, Input, Keymaps, Layer, Output, Param, Side};
    use clamshell_state::settings::Setting;
    use clamshell_state::{KeymapId, ListId, PointerEvent, SettingsId, Target};
    let tap = |id| Event::Pointer(PointerEvent::Activate(id));
    let km = |id| tap(Id::Keymap(id));
    let pick = |input| vec![km(KeymapId::Input(input))];
    let slide = |param, lift: bool| {
        let control = clamshell_state::Control::Param(param);
        let mut v =
            vec![Event::Slide(clamshell_state::Slide::Start { control, x: 100.0, width: 300.0 }), Event::Slide(clamshell_state::Slide::To { x: 160.0 })];
        if lift {
            v.push(Event::Slide(clamshell_state::Slide::End));
        }
        v
    };
    let screens: Vec<(&str, Vec<Event>)> = vec![
        ("picker", vec![tap(Id::Tab(Tab::Settings)), PointerEvent::LongPress(Id::Settings(SettingsId::Tile(Setting::Keymap))).into()]),
        ("menu", vec![Event::Pointer(PointerEvent::LongPress(ListId::Keymaps.row(2)))]),
        ("name", vec![tap(Id::Profile(clamshell_state::profiles::picker::Kind::Keymap, clamshell_state::profiles::picker::ProfileId::Rename))]),
        (
            "delete",
            vec![
                tap(Id::Editor(clamshell_state::EditorId::Cancel)),
                tap(Id::Profile(Kind::Keymap, ProfileId::Back)),
                tap(ListId::Keymaps.row(2)),
                PointerEvent::LongPress(Id::Settings(SettingsId::Tile(Setting::Keymap))).into(),
                Event::Pointer(PointerEvent::LongPress(ListId::Keymaps.row(2))),
                tap(Id::Profile(clamshell_state::profiles::picker::Kind::Keymap, clamshell_state::profiles::picker::ProfileId::Delete)),
            ],
        ),
        ("edit", vec![tap(Id::Profile(Kind::Keymap, ProfileId::Back)), tap(Id::Row { list: ListId::Keymaps, i: 2, part: clamshell_state::RowPart::Edit })]),
        ("edit, a button selected", vec![km(KeymapId::Input(Input::Button(Button::A)))]),
        ("the mouse", vec![km(KeymapId::Target(Target::MouseParts))]),
        (
            "capture",
            [vec![tap(Id::Profile(Kind::Keymap, ProfileId::Back))], pick(Input::Trigger(Side::Left)), vec![km(KeymapId::Target(Target::Key))]].concat(),
        ),
        (
            "edit, the gyro's panel",
            [vec![tap(Id::Profile(Kind::Keymap, ProfileId::Back))], pick(Input::Gyro), vec![km(KeymapId::Target(Target::To(Output::Pointer)))]].concat(),
        ),
        ("the gyro's hold", vec![km(KeymapId::Holds)]),
        (
            "edit, a stick's panel",
            [vec![tap(Id::Profile(Kind::Keymap, ProfileId::Back))], pick(Input::Stick(Side::Right)), vec![km(KeymapId::Target(Target::To(Output::Pointer)))]]
                .concat(),
        ),
        ("edit, a slider up", slide(Param::Speed, false)),
        ("edit, another layer", [slide(Param::Speed, true), vec![km(KeymapId::Layer(Layer(1))), km(KeymapId::Input(Input::Trigger(Side::Right)))]].concat()),
        ("edit, clearing", vec![km(KeymapId::Clear)]),
        (
            "edit, picking a control",
            [
                vec![tap(Id::Profile(Kind::Keymap, ProfileId::Back)), km(KeymapId::Layer(Layer::BASE))],
                pick(Input::Button(Button::B)),
                vec![km(KeymapId::Target(Target::Pick))],
            ]
            .concat(),
        ),
    ];
    let mut cache = DrawCache::load();
    for (w, h) in [(620u32, 540u32), (1240, 1080), (300, 540)] {
        // The Nintendo layout with a layer added.
        let mut keymaps = Keymaps::initial();
        keymaps.get_mut(1).and_then(|k| k.add_layer("aim"));
        let mut state = State::new(Init { library: Some(clamshell_library::demo::library()), keymaps, ..Init::default() });
        for (name, events) in &screens {
            for e in events {
                state.apply(e.clone(), &mut Vec::new());
            }
            assert!(state.keymapping().screen().is_some() || state.bottom().editor().is_some(), "{name}: a keymap screen");
            let (targets, out) = draw_bottom(&state, (w, h), &mut cache);
            let body = out.content.expect("the area below the bar");
            let case = format!("{name} at {w}x{h}");
            assert!(targets.iter().any(|t| matches!(t.id, Id::Keymap(_) | Id::Profile(..) | Id::Row { .. } | Id::Editor(_))), "{case}: its buttons");
            if name.starts_with("edit") {
                // The panel, its buttons and rows lie between the label columns, and the label
                // columns are clear of the clusters.
                let l = keymaps::edit_layout(body);
                for t in targets.iter().filter(|t| {
                    matches!(t.id, Id::Control(clamshell_state::Control::Param(_)) | Id::Keymap(KeymapId::Target(_) | KeymapId::Toggle(_) | KeymapId::Holds))
                }) {
                    assert!(
                        t.rect.x >= l.strip.x - 0.5 && t.rect.right() <= l.strip.right() + 0.5,
                        "{case}: {:?} at {:?} is outside the panel's strip {:?}",
                        t.id,
                        t.rect,
                        l.strip
                    );
                }
                assert!(l.strip.w > 0.0, "{case}: no room for the panel");
                if w >= 620 {
                    assert!(l.strip.w >= w as f32 * 0.2, "{case}: the panel is {} wide", l.strip.w);
                }
            }
            if *name == "edit" {
                // Every input the Thor has can be touched, and on its screen there is room for a
                // finger. The Thor has no back buttons.
                for input in Input::all().filter(|i| !matches!(i, Input::Button(b) if b.is_back())) {
                    let id = Id::Keymap(KeymapId::Input(input));
                    let biggest = targets.iter().filter(|t| t.id == id).map(|t| t.rect.w.min(t.rect.h)).fold(0.0, f32::max);
                    assert!(biggest > 0.0, "{case}: {input:?} has no target");
                    assert!(w != 1240 || biggest >= 60.0, "{case}: {input:?}'s target is {biggest} across");
                }
            }
            for (i, a) in targets.iter().enumerate() {
                assert!(a.rect.w > 0.0 && a.rect.h > 0.0, "{case}: {:?} has no size", a.id);
                if a.rect.y + a.rect.h > body.y + 0.5 {
                    let inside =
                        a.rect.x >= body.x - 0.5 && a.rect.y >= body.y - 0.5 && a.rect.right() <= body.right() + 0.5 && a.rect.bottom() <= body.bottom() + 0.5;
                    assert!(inside, "{case}: {:?} at {:?} is outside {body:?}", a.id, a.rect);
                }
                for b in targets.iter().skip(i + 1) {
                    assert!(!overlap(a.rect, b.rect) || stacked(&a.id, &b.id), "{case}: {:?} and {:?} overlap", a.id, b.id);
                }
            }
        }
    }
}

/// Lists longer than fit (networks, devices, apps playing and backlights) at the desktop's window
/// size, the Thor's screen and a narrow one, at the top and scrolled part way. Rows are cut to the
/// list's area, every target stays within the area below the bar, and none overlap except on purpose.
#[test]
fn long_lists_scroll_within_their_area() {
    use clamshell_state::levels::{Audio, Stream};
    use clamshell_state::radios::bluetooth::{Bluetooth, Device, Kind};
    use clamshell_state::radios::wifi::{Network, Wifi};
    use clamshell_state::{ListEvent, ListId};
    let mut cache = DrawCache::load();
    let readings = [
        Reading::Wifi(Wifi {
            present: true,
            on: true,
            networks: (0..30).map(|i| Network { ssid: format!("net {i}"), ..Network::default() }).collect(),
            ..Wifi::default()
        }),
        Reading::Bluetooth(Bluetooth {
            present: true,
            on: true,
            devices: (0..30).map(|i| Device { address: format!("{i}"), name: format!("dev {i}"), kind: Kind::Other, paired: true, connected: false }).collect(),
            ..Bluetooth::default()
        }),
        Reading::Audio(Audio {
            outputs: vec![],
            streams: (0..30).map(|i| Stream { id: i, app: format!("app {i}"), title: String::new(), volume: 50, muted: false }).collect(),
            seen: 0,
        }),
        Reading::Backlights((0..30).map(|i| format!("panel {i}")).collect()),
    ];
    for (tab, list) in [(Tab::Wifi, ListId::Wifi), (Tab::Bluetooth, ListId::Bluetooth), (Tab::Volume, ListId::Streams), (Tab::Brightness, ListId::Backlights)] {
        for (w, h) in [(620u32, 540u32), (1240, 1080), (300, 540)] {
            for scrolled in [0.0, 2.5] {
                let mut state = demo();
                for r in &readings {
                    state.apply(Event::Reading(r.clone()), &mut Vec::new());
                }
                state.apply(Event::Pointer(clamshell_state::PointerEvent::Activate(Id::Tab(tab))), &mut Vec::new());
                let (_, out) = draw_bottom(&state, (w, h), &mut cache);
                let visible = out.lists[list.index()].expect("the list reports its rows");
                state.apply(ListEvent::Visible(list, visible).into(), &mut Vec::new());
                state.apply(ListEvent::Scroll(list, scrolled).into(), &mut Vec::new());
                let (targets, out) = draw_bottom(&state, (w, h), &mut cache);
                let body = out.content.expect("the area below the bar");
                let case = format!("{tab:?} at {w}x{h} scrolled {scrolled}");
                let area = targets.iter().find(|t| t.id == Id::List(list)).map(|t| t.rect).expect("the list's area");
                assert!(visible > 1.0 && (visible - area.h / targets.iter().find_map(|t| t.list).map_or(1.0, |l| l.row_h)).abs() < 1e-3, "{case}: {visible}");
                let rows: Vec<&Target> = targets.iter().filter(|t| state.lists().of(&t.id).is_some_and(|(l, _)| l == list)).collect();
                assert!(!rows.is_empty(), "{case}: rows drawn");
                let first = rows.iter().filter_map(|t| state.lists().of(&t.id)).map(|(_, i)| i).min();
                assert_eq!(first, Some(scrolled as usize), "{case}: the first row shown");
                for (i, a) in targets.iter().enumerate() {
                    assert!(a.rect.w > 0.0 && a.rect.h > 0.0, "{case}: {:?} has no size", a.id);
                    if a.list.is_some() {
                        assert!(a.rect.y >= area.y - 0.01 && a.rect.bottom() <= area.bottom() + 0.01, "{case}: {:?} outside its list", a.id);
                    }
                    let in_bar = a.rect.y + a.rect.h <= body.y + 0.5;
                    if !in_bar {
                        assert!(a.rect.y >= body.y - 0.5 && a.rect.bottom() <= body.bottom() + 0.5, "{case}: {:?} at {:?} is outside", a.id, a.rect);
                    }
                    for b in targets.iter().skip(i + 1) {
                        assert!(!overlap(a.rect, b.rect) || stacked(&a.id, &b.id), "{case}: {:?} and {:?} overlap", a.id, b.id);
                    }
                }
            }
        }
    }
}

/// Every tab at the desktop's window size, the Thor's screen and a window dragged narrow, both empty
/// and with readings. Targets have a size, stay on the screen (a tab's within its area below the
/// bar), and don't overlap unless stacked on purpose. The bar shows all its buttons.
#[test]
fn every_tab_lays_out() {
    let mut cache = DrawCache::load();
    for with_data in [false, true] {
        for tab in Tab::ALL {
            for (w, h) in [(620u32, 540u32), (1240, 1080), (300, 540)] {
                let mut state = if with_data { demo() } else { State::new(Init::default()) };
                state.apply(Event::Pointer(clamshell_state::PointerEvent::Activate(Id::Tab(tab))), &mut Vec::new());
                let (targets, out) = draw_bottom(&state, (w, h), &mut cache);
                let screen = Rect::new(0.0, 0.0, w as f32, h as f32);
                let body = out.content.expect("the area below the bar");
                let case = format!("{tab:?} at {w}x{h}{}", if with_data { ", with data" } else { "" });
                let bar = targets.iter().filter(|t| t.rect.y + t.rect.h <= body.y + 0.5).count();
                assert!(bar >= 11, "{case}: {bar} bar targets");
                for (i, a) in targets.iter().enumerate() {
                    assert!(a.rect.w > 0.0 && a.rect.h > 0.0, "{case}: {:?} has no size", a.id);
                    let inside = |r: Rect, area: Rect| {
                        r.x >= area.x - 0.5 && r.y >= area.y - 0.5 && r.right() <= area.right() + 0.5 && r.bottom() <= area.bottom() + 0.5
                    };
                    let in_bar = a.rect.y + a.rect.h <= body.y + 0.5;
                    assert!(inside(a.rect, if in_bar { screen } else { body }), "{case}: {:?} at {:?} is outside", a.id, a.rect);
                    for b in targets.iter().skip(i + 1) {
                        assert!(!overlap(a.rect, b.rect) || stacked(&a.id, &b.id), "{case}: {:?} and {:?} overlap", a.id, b.id);
                    }
                }
            }
        }
    }
}

/// Pressing down from a tab's icon in the bar reaches what is right below it in the tab, including a
/// control at the header's end (Wi-Fi's switch, the volume's slider), rather than the first list row.
#[test]
fn down_from_the_bar_reaches_the_tabs_first_line() {
    use clamshell_state::levels::{Audio, Level, Stream};
    use clamshell_state::radios::wifi::{Network, Wifi};
    use clamshell_state::{ListId, WifiId};
    use clamshell_ui::input::nav::{Dir, NavTarget, step};
    let mut cache = DrawCache::load();
    let (w, h) = (1240u32, 1080u32);
    for (tab, first, second) in [
        (Tab::Wifi, Id::Wifi(WifiId::Power), ListId::Wifi.row(0)),
        (Tab::Volume, Id::Level(Level::Volume), Id::Row { list: ListId::Streams, i: 0, part: clamshell_state::nav::lists::RowPart::Level }),
    ] {
        let mut state = demo();
        let networks = (0..4).map(|i| Network { ssid: format!("net {i}"), ..Network::default() }).collect();
        state.apply(Event::Reading(Reading::Wifi(Wifi { present: true, on: true, networks, ..Wifi::default() })), &mut Vec::new());
        let streams = (0..3).map(|i| Stream { id: i, app: format!("app {i}"), title: String::new(), volume: 50, muted: false }).collect();
        state.apply(Event::Reading(Reading::Audio(Audio { outputs: vec![], streams, seen: 0 })), &mut Vec::new());
        state.apply(Event::Pointer(clamshell_state::PointerEvent::Activate(Id::Tab(tab))), &mut Vec::new());
        let (targets, _) = draw_bottom(&state, (w, h), &mut cache);
        let all: Vec<NavTarget> = targets
            .iter()
            .filter(|t| !matches!(t.id, Id::List(_)))
            .map(|t| NavTarget {
                screen: clamshell_ui::screens::Screen::Bottom,
                rect: Rect::new(t.rect.x / w as f32, 1.0 + t.rect.y / h as f32, t.rect.w / w as f32, t.rect.h / h as f32),
                id: t.id.clone(),
            })
            .collect();
        let down = step(all.iter().cloned(), Some(&(tabs::view(tab).button)(&state).id), Dir::Down);
        assert_eq!(down.as_ref(), Some(&first), "{tab:?}");
        assert_eq!(step(all.iter().cloned(), down.as_ref(), Dir::Down).as_ref(), Some(&second), "{tab:?}: then the list");
    }
}

/// A press keys its list item from the frame it landed on, so a list that re-sorts between the frame
/// and the press acts on the item that was drawn there.
#[test]
fn a_tap_acts_on_the_item_drawn_under_it() {
    use clamshell_state::radios::bluetooth::{Bluetooth, Command, Device, Kind};
    use clamshell_state::{Effect, ListId, Tab};
    use clamshell_ui::input::{End, Input, Source};
    let device = |name: &str, connected| Device { address: format!("00:{name}"), name: name.into(), kind: Kind::Other, paired: true, connected };
    let bt = |devices| Event::Reading(Reading::Bluetooth(Bluetooth { present: true, on: true, devices, ..Bluetooth::default() }));
    let mut state = demo();
    state.apply(bt(vec![device("buds", false), device("pad", false)]), &mut Vec::new());
    state.apply(Event::Pointer(clamshell_state::PointerEvent::Activate(Id::Tab(Tab::Bluetooth))), &mut Vec::new());
    let (targets, _) = draw_bottom(&state, (1240, 1080), &mut DrawCache::load());
    let first = targets.iter().rev().find(|t| t.id == ListId::Bluetooth.row(0)).expect("the first device");
    // The pad connects and sorts first before the finger comes down where the buds were drawn.
    state.apply(bt(vec![device("pad", true), device("buds", false)]), &mut Vec::new());
    let (mut input, now) = (Input::default(), std::time::Instant::now());
    let mut actions = Vec::new();
    input.touch(Source::Touch(1), Some(first), true, (first.rect.x + 1.0, first.rect.y + 1.0), now, &mut actions);
    input.up(Source::Touch(1), End::Release, &state, now, &mut actions);
    let mut effects = Vec::new();
    for action in actions {
        if let clamshell_ui::input::Action::Emit(e) = action {
            state.apply(e, &mut effects);
        }
    }
    assert!(effects.contains(&Effect::Bluetooth(Command::Connect("00:buds".into()))), "{effects:?}");
    assert!(!effects.iter().any(|e| matches!(e, Effect::Bluetooth(Command::Disconnect(_)))), "{effects:?}");
}

/// A finger may point only below the bar: the bar's targets are outside the point area, and the dark
/// screen has none.
#[test]
fn fingers_point_only_below_the_bar() {
    use clamshell_state::settings::Setting;
    use clamshell_state::{LaunchUnit, SettingsId};
    let mut cache = DrawCache::load();
    let mut state = demo();
    let (targets, out) = draw_bottom(&state, (1240, 1080), &mut cache);
    let area = out.point_area.expect("the area below the bar");
    let bar: Vec<&Target> = targets.iter().filter(|t| matches!(t.id, Id::Tab(_) | Id::Control(_) | Id::PadMouse)).collect();
    assert!(!bar.is_empty());
    for t in bar {
        let (x, y) = (t.rect.x + t.rect.w / 2.0, t.rect.y + t.rect.h / 2.0);
        assert!(!area.contains(x, y), "{:?} at {:?} is in {area:?}", t.id, t.rect);
    }
    state.apply(Event::Units(vec![LaunchUnit { key: clamshell_library::key_of("zelda-lttp"), secs: 1, n: 0 }]), &mut Vec::new());
    // The second screen's setting stepped from On in game to Dark in game.
    state.apply(clamshell_state::PointerEvent::Activate(Id::Settings(SettingsId::Tile(Setting::BottomScreen))).into(), &mut Vec::new());
    assert!(state.bottom_dark());
    let (_, out) = draw_bottom(&state, (1240, 1080), &mut cache);
    assert_eq!(out.point_area, None, "dark: nowhere");
}

/// A notice too long for the second screen is cut to it, keeping its start (the file a library problem
/// is about), rather than running off both edges.
#[test]
fn a_long_notice_is_cut_to_the_screen() {
    let mut state = demo();
    let mut library = clamshell_library::demo::library();
    library.problems.push(clamshell_library::Problem::new(
        "/home/thor/.config/clamshell/library.json: line 12: unknown field `pictures_from`, expected one of `id`, `dir`".into(),
    ));
    state.apply(Event::Library(Box::new(library)), &mut Vec::new());
    let (w, h) = (1240, 1080);
    let mut cache = DrawCache::load();
    let mut rec = Recording::default();
    let mut targets = Vec::new();
    let mut canvas = Canvas::new(&mut rec, (w, h), 1.0, &mut cache);
    let (mut images, mut scratch) = (Images::synchronous(), Scratch::default());
    let mut f = Frame::new(&mut canvas, &state, &mut images, &mut scratch, &mut targets);
    bottom(&mut f, Rect::new(0.0, 0.0, w as f32, h as f32));
    f.finish();
    let ink = rec.ink();
    assert!(ink.x0 >= 0 && ink.x1 <= w as i32, "drawn from {} to {} of {w}", ink.x0, ink.x1);
    let text = String::from_utf8_lossy(rec.all_text()).into_owned();
    assert!(text.contains("/home/thor/.config/clamshell/library.json: line 12") && text.contains('…'), "{text}");
}

/// A keymap's edit screen says who uses it: "{name}, not used" for one nobody uses, not "used by not
/// used".
#[test]
fn an_unused_keymaps_line_says_it_is_not_used() {
    use clamshell_state::settings::Setting;
    use clamshell_state::{ListId, PointerEvent, SettingsId};
    let keymaps = clamshell_state::keymap::Keymaps::initial();
    let mut state = State::new(Init { library: Some(clamshell_library::demo::library()), keymaps, ..Init::default() });
    for event in [
        Event::Pointer(PointerEvent::Activate(Id::Tab(Tab::Settings))),
        PointerEvent::LongPress(Id::Settings(SettingsId::Tile(Setting::Keymap))).into(),
        Event::Pointer(PointerEvent::Activate(Id::Row { list: ListId::Keymaps, i: 2, part: clamshell_state::RowPart::Edit })),
    ] {
        state.apply(event, &mut Vec::new());
    }
    let mut cache = DrawCache::load();
    let mut rec = Recording::default();
    let mut targets = Vec::new();
    let mut canvas = Canvas::new(&mut rec, (1240, 1080), 1.0, &mut cache);
    let (mut images, mut scratch) = (Images::synchronous(), Scratch::default());
    let mut f = Frame::new(&mut canvas, &state, &mut images, &mut scratch, &mut targets);
    bottom(&mut f, Rect::new(0.0, 0.0, 1240.0, 1080.0));
    f.finish();
    let text = String::from_utf8_lossy(rec.all_text()).into_owned();
    assert!(text.contains(", not used") && !text.contains("used by not"), "{text}");
}

/// The keymap's, the curve's and the lights' editors draw their parameters with one slider row: each row
/// slides its control at once, as nothing else is tapped on it, along the screen's width.
#[test]
fn the_editors_parameters_are_one_slider_row() {
    use clamshell_state::settings::Setting;
    use clamshell_state::{Control, ListId, PointerEvent, RowPart, SettingsId};
    use clamshell_ui::toolkit::Drag;
    let ff6 = || Event::Pointer(PointerEvent::Activate(Id::LibraryView(clamshell_state::LibraryViewId::Entry("ff6".into()))));
    let editors = [(Setting::Keymap, ListId::Keymaps), (Setting::Curve, ListId::Curves), (Setting::Lights, ListId::Lights)];
    for (setting, list) in editors {
        let keymaps = clamshell_state::keymap::Keymaps::initial();
        let curves = clamshell_state::curve::Curves::initial();
        let lights = clamshell_state::lights::LightSets::initial();
        let mut state = State::new(Init { library: Some(clamshell_library::demo::library()), keymaps, curves, lights, ..Init::default() });
        for event in [
            ff6(),
            ff6(),
            Event::Pointer(PointerEvent::Activate(Id::Tab(Tab::Settings))),
            PointerEvent::LongPress(Id::Settings(SettingsId::Tile(setting))).into(),
            Event::Pointer(PointerEvent::Activate(Id::Row { list, i: 2, part: RowPart::Edit })),
        ] {
            state.apply(event, &mut Vec::new());
        }
        if setting == Setting::Keymap {
            // A stick's panel has sliders.
            let stick = clamshell_state::keymap::Input::Stick(clamshell_state::keymap::Side::Left);
            state.apply(Event::Pointer(PointerEvent::Activate(Id::Keymap(clamshell_state::KeymapId::Input(stick)))), &mut Vec::new());
        }
        let (targets, _) = draw_bottom(&state, (1240, 1080), &mut DrawCache::load());
        let rows: Vec<_> =
            targets.iter().filter(|t| matches!(t.id, Id::Control(Control::Param(_) | Control::Curve(_) | Control::Light(_) | Control::Setting(_)))).collect();
        assert!(!rows.is_empty(), "{setting:?}: parameter rows drawn");
        for t in rows {
            assert!(
                matches!(t.drag, Some(Drag::Slide { at_once: true, track, .. }) if track.w == 1240.0),
                "{setting:?}: {:?} slides at once along the screen: {:?}",
                t.id,
                t.drag
            );
        }
    }
}

/// Sysinfo's Power tile says the battery from the battery's reading, whether or not the power is read.
#[test]
fn the_power_tile_says_the_battery_without_a_power_reading() {
    let text = |status: Status| {
        let mut state = State::new(Init { library: Some(clamshell_library::demo::library()), ..Init::default() });
        state.apply(Event::tick(1_700_000_000), &mut Vec::new());
        state.apply(clamshell_state::PointerEvent::Activate(Id::Tab(clamshell_state::Tab::Sysinfo)).into(), &mut Vec::new());
        state.apply(Event::Reading(Reading::Status(status)), &mut Vec::new());
        let mut cache = DrawCache::load();
        let mut rec = Recording::default();
        let mut targets = Vec::new();
        let mut canvas = Canvas::new(&mut rec, (1240, 1080), 1.0, &mut cache);
        let (mut images, mut scratch) = (Images::synchronous(), Scratch::default());
        let mut f = Frame::new(&mut canvas, &state, &mut images, &mut scratch, &mut targets);
        bottom(&mut f, Rect::new(0.0, 0.0, 1240.0, 1080.0));
        f.finish();
        String::from_utf8_lossy(rec.all_text()).into_owned()
    };
    let charging = text(Status { battery: Some(50), charging: true, ..Status::default() });
    assert!(charging.contains("50% · charging") && !charging.contains("no battery"), "{charging}");
    let draining = text(Status { battery: Some(50), ..Status::default() });
    assert!(draining.contains("50%") && !draining.contains("no battery"), "{draining}");
    let none = text(Status::default());
    assert!(none.contains("no battery"), "{none}");
}

/// A finger on the second screen at `at`, as the compositor presses it: on the topmost target there, or
/// on nothing. Returns whether moving it by `by` points.
fn points_after(targets: &[Target], at: (f32, f32), by: (f32, f32)) -> bool {
    use clamshell_ui::input::{Action, Input, Source};
    let found = targets.iter().rev().find(|t| t.rect.contains(at.0, at.1));
    let (mut input, mut out, now) = (Input::default(), Vec::new(), std::time::Instant::now());
    input.touch(Source::Touch(1), found, true, at, now, &mut out);
    out.clear();
    input.moved(Source::Touch(1), (at.0 + by.0, at.1 + by.1), now, &mut out);
    out.iter().any(|a| matches!(a, Action::Point(..)))
}

/// The Volume tab with no apps playing, a few and more than fit. The space below the last row is
/// nothing, where a finger points as soon as it moves, up and down too. A list whose rows fit takes no
/// up and down motion, so a finger moving up or down on its row points; only one that scrolls drags.
#[test]
fn below_a_lists_last_row_a_finger_points_at_once() {
    use clamshell_state::levels::{Audio, Stream};
    use clamshell_state::{ListId, PointerEvent};
    use clamshell_ui::input::press::{BLANK_POINT_START, POINT_START};
    let mut cache = DrawCache::load();
    for apps in [0, 2, 30] {
        let mut state = demo();
        let streams = (0..apps).map(|i| Stream { id: i, app: format!("app {i}"), title: String::new(), volume: 50, muted: false }).collect();
        state.apply(Event::Reading(Reading::Audio(Audio { outputs: vec![], streams, seen: 0 })), &mut Vec::new());
        state.apply(Event::Pointer(PointerEvent::Activate(Id::Tab(Tab::Volume))), &mut Vec::new());
        let (targets, out) = draw_bottom(&state, (620, 540), &mut cache);
        let body = out.content.expect("the area below the bar");
        let scrolls = apps == 30;
        assert_eq!(targets.iter().any(|t| t.id == Id::List(ListId::Streams)), scrolls, "{apps} apps: the list's area is a target only while it scrolls");
        let rows: Vec<&Target> = targets.iter().filter(|t| state.lists().of(&t.id).is_some_and(|(l, _)| l == ListId::Streams)).collect();
        assert_eq!(rows.is_empty(), apps == 0, "{apps} apps");
        let last = targets.iter().filter(|t| t.rect.y >= body.y).map(|t| t.rect.bottom()).fold(body.y, f32::max);
        if !scrolls {
            let below = ((body.x + body.right()) / 2.0, (last + body.bottom()) / 2.0);
            assert!(last + 2.0 * BLANK_POINT_START < body.bottom(), "{apps} apps: room below the rows");
            for by in [(0.0, -BLANK_POINT_START), (0.0, BLANK_POINT_START), (BLANK_POINT_START, 0.0)] {
                assert!(points_after(&targets, below, by), "{apps} apps: below the rows, moved by {by:?}");
            }
        }
        // A finger on an app's mute button, moved up.
        if let Some(mute) = rows.iter().find(|t| state.lists().of(&t.id).is_some_and(|(_, i)| i == 1)) {
            let at = (mute.rect.x + mute.rect.w / 2.0, mute.rect.y + mute.rect.h / 2.0);
            assert_eq!(points_after(&targets, at, (0.0, -POINT_START)), !scrolls, "{apps} apps: a row moved up points unless the list scrolls");
        }
    }
}

/// On every tab, only a list that scrolls marks its targets as its own, which take up and down motion.
#[test]
fn only_a_list_that_scrolls_takes_up_and_down() {
    let mut cache = DrawCache::load();
    for tab in Tab::ALL {
        let mut state = demo();
        state.apply(Event::Pointer(clamshell_state::PointerEvent::Activate(Id::Tab(tab))), &mut Vec::new());
        let (targets, out) = draw_bottom(&state, (620, 540), &mut cache);
        for t in targets.iter().filter_map(|t| t.list.map(|l| (t, l))) {
            let (target, list) = t;
            let visible = out.lists[list.list.index()].expect("the list reports its rows");
            assert!(state.lists().len(list.list) as f32 > visible, "{tab:?}: {:?} is in {:?}, which doesn't scroll", target.id, list.list);
        }
    }
}

/// Help shows every row of the tables the pad's input goes by (Home's combinations and the buttons on
/// ClamShell's screens) named by their inputs, and every line of its texts whole, at the device's size,
/// scrolled through from its first line to its last.
#[test]
fn help_shows_every_control_and_every_line_whole() {
    use clamshell_state::controls::{HOME_CHORDS, PAD};
    use clamshell_state::{EntryAct, ListEvent, ListId};
    let mut state =
        State::new(Init { library: Some(clamshell_library::demo::library()), account: clamshell_state::setup::account::Account::NoHelper, ..Init::default() });
    state.apply(Event::Entry(clamshell_state::BuiltinApp::Help.id().into(), EntryAct::Play), &mut Vec::new());
    assert!(matches!(state.top(), clamshell_state::Top::App { app: clamshell_state::BuiltinApp::Help, .. }), "{:?}", state.top());
    let mut cache = DrawCache::load();
    let mut draw = |state: &State| {
        let mut rec = Recording::default();
        let mut targets = Vec::new();
        let mut canvas = Canvas::new(&mut rec, (1920, 1080), 1.0, &mut cache);
        let (mut images, mut scratch) = (Images::synchronous(), Scratch::default());
        let mut f = Frame::new(&mut canvas, state, &mut images, &mut scratch, &mut targets);
        top(&mut f, Rect::new(0.0, 0.0, 1920.0, 1080.0));
        let out = f.finish();
        (String::from_utf8_lossy(rec.all_text()).into_owned(), out)
    };
    let (mut text, out) = draw(&state);
    let visible = out.lists[ListId::Help.index()].expect("Help reports its lines");
    state.apply(ListEvent::Visible(ListId::Help, visible).into(), &mut Vec::new());
    let rows = clamshell_state::help::rows();
    assert!(visible < rows as f32, "it scrolls: {visible} of {rows}");
    for _ in 0..rows {
        state.apply(ListEvent::Scroll(ListId::Help, visible.floor()).into(), &mut Vec::new());
        text.push_str(&draw(&state).0);
    }
    assert!(!text.contains('…'), "a line is cut: {text}");
    let label = |row: &dyn Fn(&mut String) -> std::fmt::Result| {
        let mut s = String::new();
        row(&mut s).map(|()| s).unwrap_or_default()
    };
    for row in &HOME_CHORDS {
        let name = format!("Home + {}", label(&|s: &mut String| row.label(s)));
        assert!(text.contains(&name), "{name}");
        assert!(row.says.split('\n').all(|line| text.contains(line)), "{}", row.says);
    }
    for row in &PAD {
        let name = label(&|s: &mut String| row.label(s));
        assert!(text.contains(&name), "{name}");
        assert!(row.says.split('\n').all(|line| text.contains(line)), "{}", row.says);
    }
    let power = (clamshell_state::help::POWER_BUTTON, clamshell_state::power_key::SAYS);
    let texts = clamshell_state::bottom::touch::TOUCH.iter().chain(clamshell_state::help::GOOD_TO_KNOW.iter()).chain(std::iter::once(&power));
    for (name, says) in texts {
        assert!(text.contains(name) && says.split('\n').all(|line| text.contains(line)), "{name}: {says}");
    }
}

/// The bottom screen is dimmed by its backlight, never drawn dimmed: no dim over it when it is dimmed
/// alone, or with the main screen.
#[test]
fn the_bottom_screen_is_never_drawn_dimmed() {
    use clamshell_state::idle::IdleEvent;
    use clamshell_ui::gfx::record::Op;
    let dim: clamshell_ui::gfx::record::Rgba8 = clamshell_ui::gfx::Rgb(0).alpha(clamshell_ui::DIM).into();
    let drawn_dim = |state: &State| {
        let mut cache = DrawCache::load();
        let mut rec = Recording::default();
        let mut targets = Vec::new();
        let mut canvas = Canvas::new(&mut rec, (1240, 1080), 1.0, &mut cache);
        let (mut images, mut scratch) = (Images::synchronous(), Scratch::default());
        let mut f = Frame::new(&mut canvas, state, &mut images, &mut scratch, &mut targets);
        bottom(&mut f, Rect::new(0.0, 0.0, 1240.0, 1080.0));
        f.finish();
        rec.cmds().iter().any(|c| matches!(c.op, Op::Fill { color, .. } if color == dim))
    };
    let mut state = demo();
    state.apply(Event::Idle(IdleEvent::Watching(true)), &mut Vec::new());
    state.apply(Event::tick(1_700_000_000 + 60), &mut Vec::new());
    assert!(state.bottom_dimmed() && !drawn_dim(&state), "put down");
    state.apply(Event::Idle(IdleEvent::DeviceInput), &mut Vec::new());
    assert!(state.bottom_dimmed() && !drawn_dim(&state), "the pad in use");
}

/// A level row takes a finger anywhere over its height along its track, up to its top and bottom
/// edges, and the finger sets the level and never points; rows that follow each other leave no gap
/// between them. On the brightness tab (the level and each screen's backlight) and the volume tab (the
/// output and each app).
#[test]
fn a_level_row_takes_a_finger_over_its_whole_height() {
    use clamshell_state::levels::{Audio, Stream};
    use clamshell_ui::input::press::POINT_START;
    use clamshell_ui::input::{Action, Input, Source};
    use clamshell_ui::toolkit::Drag;
    let mut cache = DrawCache::load();
    for (tab, levels) in [(Tab::Brightness, 3), (Tab::Volume, 3)] {
        let mut state = demo();
        state.apply(Event::Reading(Reading::Backlights(vec!["top".into(), "bottom".into()])), &mut Vec::new());
        let streams = (0..2).map(|i| Stream { id: i, app: format!("app {i}"), title: String::new(), volume: 50, muted: false }).collect();
        state.apply(Event::Reading(Reading::Audio(Audio { outputs: vec![], streams, seen: 0 })), &mut Vec::new());
        state.apply(Event::Pointer(clamshell_state::PointerEvent::Activate(Id::Tab(tab))), &mut Vec::new());
        let (targets, _) = draw_bottom(&state, (620, 540), &mut cache);
        let rows: Vec<&Target> = targets.iter().filter(|t| matches!(t.drag, Some(Drag::Level(..)))).collect();
        assert_eq!(rows.len(), levels, "{tab:?}: its level rows");
        for row in &rows {
            let Some(Drag::Level(level, track)) = row.drag else { continue };
            let x = track.x0 + track.w / 4.0;
            for y in [row.rect.y + 0.5, row.rect.bottom() - 0.5] {
                let found = targets.iter().rev().find(|t| t.rect.contains(x, y));
                assert_eq!(found.map(|t| &t.id), Some(&row.id), "{tab:?} {level:?} at y {y}: the row's own target");
                let (mut input, mut out, now) = (Input::default(), Vec::new(), std::time::Instant::now());
                input.touch(Source::Touch(1), found, true, (x, y), now, &mut out);
                assert!(
                    out.contains(&Action::Emit(clamshell_state::LevelEvent::Set(level, track.value_at(x)).into())),
                    "{tab:?} {level:?} at y {y}: sets the level"
                );
                for dy in [-POINT_START, POINT_START] {
                    input.moved(Source::Touch(1), (x + POINT_START, y + dy), now, &mut out);
                }
                assert!(!out.iter().any(|a| matches!(a, Action::Point(..))), "{tab:?} {level:?} at y {y}: doesn't point");
            }
        }
        // Where one level row ends, the next begins.
        for pair in rows.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if b.rect.y - a.rect.bottom() < a.rect.h / 2.0 {
                assert!((b.rect.y - a.rect.bottom()).abs() < 0.01, "{tab:?}: no gap between {:?} and {:?}", a.id, b.id);
            }
        }
    }
}
