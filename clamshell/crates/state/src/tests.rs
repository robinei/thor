//! Tests of the state that span features: launches starting and ending, the library's problems, the
//! start and the tick.

use crate::Compositor;
use crate::settings::Setting;
use crate::testkit::*;
use crate::*;

/// Every order of `events`.
fn orders(events: &[Event]) -> Vec<Vec<Event>> {
    if events.len() <= 1 {
        return vec![events.to_vec()];
    }
    let mut all = Vec::new();
    for i in 0..events.len() {
        let mut rest = events.to_vec();
        let first = rest.remove(i);
        for mut order in orders(&rest) {
            order.insert(0, first.clone());
            all.push(order);
        }
    }
    all
}

/// The session's inputs, systemd's list and the compositor's windows, come from separate threads in any
/// order. They end in the same state, because the steps that settle each read what is there, not which
/// came last.
#[test]
fn a_launchs_start_and_end_come_to_the_same_in_any_order() {
    let shape = |s: &State| {
        let running: Vec<(String, bool)> =
            s.session().running_entries().iter().map(|r| (r.id.to_string(), r.origin == crate::session::running::Origin::Ours)).collect();
        let dock: Vec<String> = s.dock().items().iter().map(|i| i.id.to_string()).collect();
        (running, dock)
    };
    let mut shapes = Vec::new();
    let mut plays = Vec::new();
    let start_end = |s: &mut State| {
        s.applied(Event::tick(1000));
        let fx = tap(s, entry("zelda-lttp"));
        let fx: Vec<Effect> = fx.into_iter().chain(tap(s, entry("zelda-lttp"))).collect();
        fx.iter().find_map(|e| match e {
            Effect::Launch { unit, .. } => Some(unit.clone()),
            _ => None,
        })
    };
    // If there is no launch, the shapes below show it.
    let probe = start_end(&mut state()).unwrap_or(LaunchUnit { key: String::new(), secs: 0, n: 0 });
    let window = win_of(5, "zelda3", &probe);
    let starts = [Event::Units(vec![probe.clone()]), WindowEvent::Opened(window).into()];
    let ends = [Event::Units(vec![]), WindowEvent::Closed(5).into()];
    for start in orders(&starts) {
        for end in orders(&ends) {
            let mut s = state();
            start_end(&mut s);
            for e in start.clone() {
                s.applied(e);
            }
            let started = shape(&s);
            let mut recorded = 0;
            for e in end.clone() {
                recorded += s.applied(e).iter().filter(|e| matches!(e, Effect::RecordPlay { .. })).count();
            }
            s.applied(Event::tick(1001));
            shapes.push((started, shape(&s)));
            plays.push(recorded);
        }
    }
    assert!(shapes.windows(2).all(|w| w.first() == w.last()), "{shapes:#?}");
    let first = shapes.first().cloned().unwrap_or_default();
    assert_eq!(first.0.0, vec![("zelda-lttp".to_owned(), true)], "running as a launch of ours");
    assert!(first.1.0.is_empty(), "ended");
    assert!(plays.iter().all(|&n| n == 1), "one play recorded each time: {plays:?}");
}

#[test]
fn new_library_problems_are_said_once() {
    let mut s = state();
    let with = |problems: &[&str]| {
        let mut library = clamshell_library::demo::library();
        library.problems = problems.iter().map(|p| clamshell_library::Problem::new((*p).to_owned())).collect();
        Event::Library(Box::new(library))
    };
    s.applied(with(&["wpctl isn't installed: the volume can't be set", "x: no launch command"]));
    assert_eq!(notice(&s), Some(crate::bottom::notice::NoticeKind::Problems("wpctl isn't installed: the volume can't be set".into(), 2)));
    s.applied(Event::tick(10_000));
    s.applied(with(&["wpctl isn't installed: the volume can't be set", "x: no launch command"]));
    assert_eq!(notice(&s), None, "the same again: not said");
    // A runner's keymap that ClamShell has none of is a problem of the library's.
    let mut library = clamshell_library::demo::library();
    library.runner_keymaps = vec![("runner:snes".into(), "viewer".into()), ("runner:nes".into(), "typo".into())];
    s.applied(Event::Library(Box::new(library)));
    assert_eq!(s.library_view().library().problems, [clamshell_library::Problem::new("runner:nes: there is no keymap \"typo\"".into())]);
}

#[test]
fn a_launch_says_it_is_starting() {
    let mut s = state();
    launch(&mut s, "zelda-lttp");
    assert!(matches!(s.bottom().notice().map(|n| &n.what), Some(crate::bottom::notice::NoticeKind::Starting(t)) if t == "A Link to the Past"));
}

/// A tap on a stopped dock tile says it is starting as the Library's Play does, with the notice for a
/// moment, and the entry is starting, as its tile and the Library's details say, until its window comes.
#[test]
fn a_launch_from_the_dock_says_it_is_starting_until_its_window_comes() {
    let mut s = state();
    s.applied(Event::tick(1000));
    s.applied(Event::Entry("zelda-lttp".into(), EntryAct::TogglePin));
    let i = s.dock().items().iter().position(|item| &*item.id == "zelda-lttp").unwrap();
    tap(&mut s, Id::Dock(DockId::Entry(u16::try_from(i).unwrap())));
    assert!(matches!(notice(&s), Some(crate::bottom::notice::NoticeKind::Starting(t)) if t == "A Link to the Past"));
    assert_eq!(s.starting("zelda-lttp"), Some(crate::session::Starting { first: None }), "asked for");
    crate::testkit::start(&mut s, "zelda-lttp");
    s.applied(Event::tick(1060));
    assert_eq!(notice(&s), None, "the notice lasts a moment");
    assert!(s.starting("zelda-lttp").is_some(), "started, a minute on, no window yet");
    show_window(&mut s, "zelda-lttp", 7);
    assert_eq!(s.starting("zelda-lttp"), None, "its window came");
}

/// A launch that fails is no longer starting, and the notice says it didn't start.
#[test]
fn a_failed_launch_is_no_longer_starting() {
    let mut s = state();
    s.applied(Event::Entry("zelda-lttp".into(), EntryAct::Play));
    assert!(s.starting("zelda-lttp").is_some());
    launch_failed(&mut s, "zelda-lttp");
    assert_eq!(s.starting("zelda-lttp"), None);
    assert!(matches!(notice(&s), Some(crate::bottom::notice::NoticeKind::NotStarted(_))));
}

/// Open another, asked for from the dock's menu, says it is starting as Play does.
#[test]
fn open_another_says_it_is_starting() {
    let mut library = clamshell_library::demo::library();
    if let Some(g) = library.entries_mut().iter_mut().find(|g| &*g.id == "zelda-lttp") {
        g.another = true;
    }
    let mut s = state_with(library);
    launch(&mut s, "zelda-lttp");
    s.applied(Event::tick(10_000));
    assert_eq!(notice(&s), None);
    s.applied(Event::Entry("zelda-lttp".into(), EntryAct::OpenAnother));
    assert!(matches!(notice(&s), Some(crate::bottom::notice::NoticeKind::Starting(t)) if t == "A Link to the Past"), "{:?}", notice(&s));
}

#[test]
fn a_launch_that_ends_without_a_window_didnt_start() {
    let mut s = state();
    launch(&mut s, "zelda-lttp");
    crate::testkit::end(&mut s, "zelda-lttp");
    assert!(matches!(notice(&s), Some(crate::bottom::notice::NoticeKind::NotStarted(_))), "{:?}", notice(&s));
    // A launch that showed a window and then ended gets no notice.
    let mut s = state();
    let zelda = launch(&mut s, "zelda-lttp");
    s.observed(vec![win_of(5, "zelda3", &zelda)]);
    s.observed(vec![]);
    crate::testkit::end(&mut s, "zelda-lttp");
    assert!(!matches!(notice(&s), Some(crate::bottom::notice::NoticeKind::NotStarted(_))), "{:?}", notice(&s));
}

/// Steam's launch hook couldn't read a game's settings: the game runs as it is, and a notice by its
/// title says so, with the reason in the journal; the log says which entry.
#[test]
fn a_steam_game_started_without_its_settings_says_so() {
    let mut s = state();
    s.take_log().count();
    let fx = s.applied(Event::StartedWithoutSettings("ff6".into()));
    assert!(fx.is_empty(), "{fx:?}");
    assert_eq!(notice(&s), Some(crate::bottom::notice::NoticeKind::WithoutSettings("Final Fantasy VI".into())));
    assert!(s.take_log().any(|(level, line)| level == crate::LogLevel::Warn && line.starts_with("ff6: started by Steam without")));
    s.applied(Event::StartedWithoutSettings("steam:1".into()));
    assert_eq!(notice(&s), Some(crate::bottom::notice::NoticeKind::WithoutSettings("steam:1".into())), "not in the library: by its id");
}

#[test]
fn a_launch_that_didnt_start_says_so() {
    let mut s = state();
    tap(&mut s, entry("zelda-lttp"));
    tap(&mut s, entry("zelda-lttp"));
    crate::testkit::launch_failed(&mut s, "zelda-lttp");
    let notice = s.bottom().notice().map(|n| n.what.clone());
    assert!(matches!(&notice, Some(crate::bottom::notice::NoticeKind::NotStarted(t)) if t == "A Link to the Past"), "{notice:?}");
    assert!(s.session().running("zelda-lttp").is_none());
}

/// Another launch of an entry that runs (Open another) that fails says so too, though the entry runs on.
#[test]
fn a_second_launch_that_didnt_start_says_so() {
    let mut library = clamshell_library::demo::library();
    if let Some(g) = library.entries_mut().iter_mut().find(|g| &*g.id == "zelda-lttp") {
        g.another = true;
    }
    let mut s = state_with(library);
    crate::testkit::launch(&mut s, "zelda-lttp");
    s.applied(Event::Entry("zelda-lttp".into(), crate::EntryAct::OpenAnother));
    assert!(s.session().is_launching("zelda-lttp"));
    crate::testkit::launch_failed(&mut s, "zelda-lttp");
    let notice = s.bottom().notice().map(|n| n.what.clone());
    assert!(matches!(&notice, Some(crate::bottom::notice::NoticeKind::NotStarted(t)) if t == "A Link to the Past"), "{notice:?}");
    assert!(s.session().running("zelda-lttp").is_some(), "the first runs on");
}

#[test]
fn starts_with_first_game_selected_and_focused() {
    let s = state();
    assert_eq!(s.library_view().selected().map(|g| &**g), Some("zelda-lttp"));
    assert_eq!(s.pointer().focus(), Some(&entry("zelda-lttp")));
}

#[test]
fn starts_where_it_was_told() {
    let s = State::new(Init { start_tab: Some(Tab::Dock), pad_mouse: true, ..init() });
    assert_eq!((s.bottom().tab(), s.pad().mouse(), s.pad().route()), (Tab::Dock, PadMouse::ByUser, PadRoute::Mouse));
}

#[test]
fn while_metadata_is_fetched_library_views_view_goes_first() {
    let mut s = state();
    assert!(!s.applied(LibraryViewEvent::ListStep(1).into()).iter().any(|e| matches!(e, Effect::FetchFirst(_))), "not fetching");
    let fx = s.applied(Event::Fetching(true));
    assert_eq!(fx, vec![Effect::FetchFirst(vec!["metroid-zm".into(), "mk-ds".into()])], "the selected first, then the rows shown");
    assert!(!s.applied(Event::tick(5)).iter().any(|e| matches!(e, Effect::FetchFirst(_))), "the same view: not again");
    let fx = s.applied(LibraryViewEvent::ListStep(1).into());
    assert!(fx.contains(&Effect::FetchFirst(vec!["mk-ds".into(), "ff6".into()])), "{fx:?}");
    s.applied(Event::Fetching(false));
    assert!(!s.applied(LibraryViewEvent::ListStep(1).into()).iter().any(|e| matches!(e, Effect::FetchFirst(_))), "done");
}

/// Sync sends a game's settings as it is launched in front, then, as its window comes, the keymap, then
/// the pad's route. Nothing outside depends on the settings coming before the keymap; the keymap must
/// come before the route (see [`crate::sync::Sent::sync`]).
#[test]
fn a_game_coming_in_front_gets_its_settings_then_its_keymap_then_the_pad() {
    let mut s = started(Init { keymaps: crate::keymap::Keymaps::initial(), ..init() });
    s.settings_mut().set(Some(&"zelda-lttp".into()), Setting::Keymap, Some(1));
    s.applied(Event::tick(1000));
    let mut fx = tap(&mut s, entry("zelda-lttp"));
    fx.extend(tap(&mut s, entry("zelda-lttp")));
    fx.extend(start(&mut s, "zelda-lttp"));
    assert_eq!(s.pad().route(), PadRoute::Ui, "the launch has no window yet");
    fx.extend(show_window(&mut s, "zelda-lttp", 7));
    let sent: Vec<&str> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::Apply { .. } => Some("apply"),
            Effect::Keymap(_, k) if k.id == 1 => Some("keymap"),
            Effect::PadRoute(PadRoute::Game) => Some("route"),
            _ => None,
        })
        .collect();
    assert_eq!(sent, ["apply", "keymap", "route"], "{fx:?}");
}

/// When one event changes both the keymap in force and the pad's route, the keymap is sent first: the pad
/// thread then holds the game's keymap as it gets the pad, and presses what that keymap makes of the
/// buttons held rather than entering the game with the old keymap (see [`crate::sync::Sent::sync`]).
#[test]
fn a_keymap_and_route_changed_in_one_event_are_sent_keymap_first() {
    let mut s = started(Init { keymaps: crate::keymap::Keymaps::initial(), ..init() });
    s.settings_mut().set(Some(&"zelda-lttp".into()), Setting::Keymap, Some(1));
    s.applied(Event::tick(1000));
    let zelda = launch(&mut s, "zelda-lttp");
    s.observed(vec![win_of(7, "zelda3", &zelda)]);
    s.applied(WindowEvent::Activate(7).into());
    let ff6 = launch(&mut s, "ff6");
    s.observed(vec![win_of(7, "zelda3", &zelda), win_of(8, "ff6", &ff6)]);
    s.applied(WindowEvent::Activate(8).into());
    s.applied(Event::Home);
    assert_eq!((s.pad().route(), s.in_force().get(Setting::Keymap)), (PadRoute::Ui, 0), "the Library in front, ff6's keymap in force");
    let fx = s.applied(WindowEvent::Activate(7).into());
    let keymap = fx.iter().position(|e| matches!(e, Effect::Keymap(_, k) if k.id == 1));
    let route = fx.iter().position(|e| *e == Effect::PadRoute(PadRoute::Game));
    assert!(keymap.is_some() && route.is_some() && keymap < route, "{fx:?}");
}

/// Going to sleep in one event, the screens are turned off before the device is asked to sleep, so they
/// aren't left lit while it suspends, nor turned off after it wakes (see [`crate::sync::Sent::idle`]).
#[test]
fn the_screens_go_off_before_the_device_sleeps() {
    let mut s = State::new(Init { device_session: true, ..init() });
    crate::testkit::on_battery(&mut s, true);
    s.ui_up();
    s.applied(Event::tick(1000));
    s.applied(Event::Idle(crate::idle::IdleEvent::Watching(true)));
    let fx = s.applied(Event::tick(1900));
    let off = fx.iter().position(|e| matches!(e, Effect::Compositor(Compositor::Outputs { top: false, .. })));
    let sleep = fx.iter().position(|e| *e == Effect::Sleep);
    assert!(off.is_some() && sleep.is_some() && off < sleep, "{fx:?}");
    // The pad is told to slow the controllers between the two, so it doesn't write to a controller while
    // the system suspends.
    let pad_idle = fx.iter().position(|e| *e == Effect::PadIdle(true));
    assert!(off < pad_idle && pad_idle < sleep, "{fx:?}");
}

/// The events a rule queues are handled in the order queued, each with what it queues in turn before the
/// next: Launch queues Play, whose launch comes before the screenshot queued after Launch.
#[test]
fn queued_events_are_handled_in_order_with_what_they_queue_first() {
    let mut s = state();
    let fx =
        s.handle_as_queued(vec![PointerEvent::Activate(Id::LibraryView(LibraryViewId::Launch)).into(), Event::HardwareKey(crate::HardwareKey::Screenshot)]);
    let kinds: Vec<&str> = fx
        .iter()
        .map(|e| match e {
            Effect::Launch { .. } => "launch",
            Effect::Compositor(Compositor::Screenshot) => "screenshot",
            _ => "other",
        })
        .filter(|k| *k != "other")
        .collect();
    assert_eq!(kinds, ["launch", "screenshot"], "{fx:?}");
}

/// When a launch's first window comes as the window in front that closed comes back, both are shown in
/// that order, so the one that came back ends in front.
#[test]
fn a_launchs_first_window_is_shown_before_a_window_that_came_back() {
    let mut s = state();
    s.applied(Event::tick(1000));
    let zelda = launch(&mut s, "zelda-lttp");
    let zelda_window = win_of(3, "zelda3", &zelda);
    s.observed(vec![zelda_window.clone()]);
    // Its window closes with nothing else in front: the Library is shown, and the group remembered.
    s.observed(vec![]);
    assert!(crate::testkit::on_library(&s));
    let ff6 = launch(&mut s, "ff6");
    let ff6_window = win_of(4, "ff6", &ff6);
    s.observed(vec![zelda_window, ff6_window]);
    assert_eq!(s.session().top_window().map(|w| w.id), Some(3));
}

/// A Steam game found by its window is launched before the windows are followed, so that its window,
/// left where it is while its launch starts, isn't taken for a program found by it.
#[test]
fn a_steam_game_found_by_its_window_is_launched_not_found_as_a_program() {
    let mut library = clamshell_library::demo::library();
    if let Some(g) = library.entries_mut().iter_mut().find(|g| &*g.id == "ff6") {
        g.launch = Launch::Steam { appid: 620 };
    }
    let mut s = started(Init { library: Some(library), ..init() });
    let fx = s.observed(vec![WindowFacts { pids: vec![500], ..win(7, "steam_app_620") }]);
    assert!(fx.iter().any(|e| matches!(e, Effect::Launch { entry, .. } if &**entry == "ff6")), "{fx:?}");
    assert!(!fx.iter().any(|e| matches!(e, Effect::Adopt { .. })), "{fx:?}");
    assert!(s.session().running_entries().is_empty(), "no program found by its window");
}

/// The window rules are applied after the windows are followed, so that a window of a program found by
/// it goes down by its rule in the event that found it.
#[test]
fn a_found_programs_window_goes_down_by_its_rule_as_it_is_found() {
    use crate::session::below::{WindowRule, WindowRules};
    let rules = WindowRules::from_list(vec![WindowRule { owner: "window:org.x.Thing".into(), app_id: "org.x.Thing".into(), title: None }]);
    let mut s = started(Init { window_rules: rules, ..init() });
    s.observed(vec![WindowFacts { pids: vec![500], unit: Some("app-thing.scope".into()), ..win(5, "org.x.Thing") }]);
    assert!(s.session().running("window:org.x.Thing").is_some());
    assert_eq!(s.session().bottom_window().map(|w| w.id), Some(5));
}

/// A window sent down by its rule opens the windows' tab, and the tab it leaves is settled in the same
/// event, after the rules: here the dock's menu, which belongs to the dock's tab, closes with it.
#[test]
fn the_tab_a_rule_leaves_is_settled_in_the_same_event() {
    use crate::session::below::{WindowRule, WindowRules};
    let rules = WindowRules::from_list(vec![WindowRule { owner: "zelda-lttp".into(), app_id: "zelda3".into(), title: None }]);
    let mut s = started(Init { window_rules: rules, ..init() });
    let zelda = launch(&mut s, "zelda-lttp");
    tap(&mut s, Id::Tab(Tab::Dock));
    long(&mut s, Id::Dock(DockId::Entry(1)));
    assert_eq!(s.dock().menu().map(|m| &**m), Some("zelda-lttp"));
    s.applied(WindowEvent::Opened(win_of(7, "zelda3", &zelda)).into());
    assert_eq!(s.session().bottom_window().map(|w| w.id), Some(7));
    assert_eq!(s.bottom().tab(), Tab::Windows);
    assert_eq!(s.dock().menu(), None, "the dock's tab left: its menu closed");
}

/// The steps in the background run before the quitting entries are followed: here a paused game shown
/// again as the quitting one's window in front closes is thawed, then the quitting one, its windows gone,
/// is ended.
#[test]
fn the_background_is_followed_before_the_quitting() {
    let mut s = state();
    s.applied(Event::tick(100));
    let zelda = launch(&mut s, "zelda-lttp");
    let zelda_window = win_of(3, "zelda3", &zelda);
    s.observed(vec![zelda_window.clone()]);
    let ff6 = launch(&mut s, "ff6");
    s.observed(vec![zelda_window.clone(), win_of(4, "ff6", &ff6)]);
    s.applied(Event::tick(100 + crate::session::background::GRACE));
    assert!(s.session().paused("zelda-lttp"));
    s.applied(Event::Entry("ff6".into(), EntryAct::Quit));
    let fx = s.observed(vec![zelda_window]);
    let kinds: Vec<&str> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::Freeze { frozen: false, .. } => Some("thaw zelda"),
            Effect::EndRun { .. } => Some("end ff6"),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, ["thaw zelda", "end ff6"], "{fx:?}");
}

/// A paused game shown again because the window in front closed is thawed in the same event: the
/// background is followed once the front is settled.
#[test]
fn a_paused_game_shown_when_the_front_closes_is_thawed_at_once() {
    let mut s = state();
    s.applied(Event::tick(100));
    let zelda = launch(&mut s, "zelda-lttp");
    let zelda_window = win_of(3, "zelda3", &zelda);
    s.observed(vec![zelda_window.clone()]);
    let ff6 = launch(&mut s, "ff6");
    let ff6_window = win_of(4, "ff6", &ff6);
    s.observed(vec![zelda_window.clone(), ff6_window]);
    s.applied(Event::tick(100 + crate::session::background::GRACE));
    assert!(s.session().paused("zelda-lttp"));
    let fx = s.observed(vec![zelda_window]);
    assert_eq!(s.session().top_window().map(|w| w.id), Some(3));
    assert!(fx.iter().any(|e| matches!(e, Effect::Freeze { frozen: false, .. })), "{fx:?}");
}

/// A game whose window is on the bottom screen is in view there, and isn't paused while another program
/// is in front.
#[test]
fn a_game_whose_window_is_below_is_not_paused() {
    let mut s = state();
    s.applied(Event::tick(100));
    let zelda = launch(&mut s, "zelda-lttp");
    let zelda_window = win_of(3, "zelda3", &zelda);
    s.observed(vec![zelda_window.clone()]);
    s.applied(crate::WindowEvent::Activate(3).into());
    s.applied(Event::HardwareKey(crate::HardwareKey::WindowDown));
    let ff6 = launch(&mut s, "ff6");
    s.observed(vec![zelda_window, win_of(4, "ff6", &ff6)]);
    assert_eq!(s.session().top_window().map(|w| w.id), Some(4));
    s.applied(Event::tick(100 + crate::session::background::GRACE));
    assert!(s.session().shown(3));
    assert!(!s.session().paused("zelda-lttp"));
}

/// What the outside starts without goes out at the first event: the brightness as it was left, the
/// keymap in force and the pad's route (keymap before route, as [`crate::sync::Sent::sync`] says), the
/// main screen's refresh rate when the settings want one other than the screen's own, and the stick
/// lights (off here), which something else may have left on. The UI starting sends nothing of these
/// again.
#[test]
fn what_the_outside_starts_without_goes_out_at_the_first_event() {
    use crate::session::below::{WindowRule, WindowRules};
    let rule = WindowRule { owner: "zelda-lttp".into(), app_id: "zelda3".into(), title: None };
    let brightness = Brightness { level: Some(40), shares: Vec::new() };
    let keymaps = crate::keymap::Keymaps::initial();
    let mut modes = crate::presentation::modes::DisplayModes::default();
    modes.add(60_000);
    modes.add(90_000);
    let mut s = State::new(Init { keymaps: keymaps.clone(), window_rules: WindowRules::from_list(vec![rule]), brightness, display_modes: modes, ..init() });
    s.settings_mut().global.set(Setting::Keymap, 1);
    s.settings_mut().global.set(Setting::Refresh, 90);
    let keymap = s.keymapping().in_force(1);
    let fx = s.applied(Event::tick(1000));
    let sent: Vec<&Effect> = fx.iter().filter(|e| !matches!(e, Effect::Watch(..) | Effect::Apply { .. })).collect();
    assert_eq!(
        sent,
        [
            &Effect::Brightness { level: 40, bottom: 40, shares: Vec::new(), headroom: false },
            &Effect::Compositor(Compositor::Refresh(90)),
            &Effect::Keymap(crate::device_view::controllers::Player::ONE, keymap),
            &Effect::PadRoute(PadRoute::Ui),
            &Effect::Lights([crate::lights::Lit::OFF; 2]),
        ],
        "{fx:?}"
    );
    let fx = s.applied(Event::Start);
    assert!(!fx.iter().any(|e| matches!(e, Effect::Keymap(_, _) | Effect::PadRoute(_) | Effect::Brightness { .. } | Effect::Lights(_))), "{fx:?}");
}

/// Back from sleep, which may have reset what the settings set, the settings in force are applied again
/// though they didn't change; idle counts from the wake, so the screens come back on at their brightness.
#[test]
fn back_from_sleep_applies_the_settings_again_and_wakes_the_screens() {
    let mut s = State::new(Init { device_session: true, ..init() });
    s.ui_up();
    s.applied(Reading::Status(Status { brightness: Some(60), battery: Some(50), discharging: true, ..Status::default() }).into());
    s.applied(Event::tick(1000));
    s.applied(Event::Idle(crate::idle::IdleEvent::Watching(true)));
    assert!(s.applied(Event::tick(1900)).contains(&Effect::Sleep));
    let fx = s.applied(Event::Resumed);
    let global = s.prefs().settings().global;
    assert_eq!(s.idle().stage(), crate::idle::Stage::Awake);
    assert!(fx.contains(&Effect::Apply { entry: None, settings: global }), "{fx:?}");
    assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })), "{fx:?}");
    assert!(fx.iter().any(|e| matches!(e, Effect::Brightness { level: 60, .. })), "undimmed: {fx:?}");
    assert!(
        !s.applied(Event::Resumed).iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { .. }))),
        "awake already: the screens aren't sent again"
    );
}

/// The refresh rate calibration has the bottom screen off while it runs, and the main screen at the rates
/// its tool asks for. When it ends, both are as ClamShell wants them: the main screen's rate as the
/// settings say, and the bottom screen on, or off when it was turned off by hand.
#[test]
fn a_refresh_calibration_sets_the_screens_and_then_gives_them_back() {
    let refresh =
        |fx: &[Effect]| fx.iter().filter_map(|e| if let Effect::Compositor(Compositor::Refresh(hz)) = e { Some(*hz) } else { None }).collect::<Vec<_>>();
    let mut s = state();
    s.applied(Event::tick(1000));
    let fx = s.applied(PointerEvent::Activate(Id::Device(DeviceId::Refresh)).into());
    assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: false })), "{fx:?}");
    assert_eq!(refresh(&s.applied(Event::CalibrationRate(60))), [60]);
    let fx = s.applied(Event::RefreshCalibrated(Ok("done".into())));
    assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: true })), "{fx:?}");
    assert_eq!(refresh(&fx), [0], "the rate as it was");
    let fx = s.applied(Event::HardwareKey(crate::HardwareKey::BottomPower));
    assert!(fx.contains(&Effect::Compositor(Compositor::Outputs { top: true, bottom: false })), "{fx:?}");
    s.applied(PointerEvent::Activate(Id::Device(DeviceId::Refresh)).into());
    let fx = s.applied(Event::RefreshCalibrated(Ok("done".into())));
    assert!(!fx.iter().any(|e| matches!(e, Effect::Compositor(Compositor::Outputs { .. }))), "off by hand, it stays off: {fx:?}");
    assert!(s.applied(Event::CalibrationRate(120)).is_empty(), "none runs: the rate isn't changed");
}

/// The main screen's refresh rate goes to a game's as it launches, so that the switch, which blanks the
/// screen for a moment, is over before its window shows. Then it follows the settings in force, and it is
/// sent only when it changes.
#[test]
fn the_refresh_rate_follows_a_launch_at_once_then_the_settings_in_force() {
    let mut settings = crate::settings::Settings::default();
    settings.set(Some(&"zelda-lttp".into()), Setting::Refresh, Some(60));
    let mut s = State::new(Init { settings, ..init() });
    s.ui_up();
    let refresh =
        |fx: &[Effect]| fx.iter().filter_map(|e| if let Effect::Compositor(Compositor::Refresh(hz)) = e { Some(*hz) } else { None }).collect::<Vec<_>>();
    let mut fx = tap(&mut s, entry("zelda-lttp"));
    fx.extend(tap(&mut s, entry("zelda-lttp")));
    assert!(fx.iter().any(|e| matches!(e, Effect::Launch { .. })), "{fx:?}");
    assert_eq!(refresh(&fx), [60], "at the launch: {fx:?}");
    assert!(fx.iter().any(|e| matches!(e, Effect::Apply { entry: Some(g), .. } if &**g == "zelda-lttp")), "{fx:?}");
    let fx = crate::testkit::start(&mut s, "zelda-lttp");
    assert!(!fx.iter().any(|e| matches!(e, Effect::Apply { .. })) && refresh(&fx).is_empty(), "in force, as applied: {fx:?}");
    assert_eq!(refresh(&crate::testkit::end(&mut s, "zelda-lttp")), [0], "ended: the global rate, as is");
}

/// Which way two fingers scroll follows the settings in force: the compositor starts natural, so
/// nothing is sent at start; a game that scrolls reversed has it from when it is in force, and the global
/// one comes back when it ends. A change to the global setting is sent at once, and only a change.
#[test]
fn the_scroll_direction_follows_the_settings_in_force() {
    use crate::settings::{Choice, Scrolling};
    let scrolling =
        |fx: &[Effect]| fx.iter().filter_map(|e| if let Effect::Compositor(Compositor::Scrolling(d)) = e { Some(*d) } else { None }).collect::<Vec<_>>();
    let mut settings = crate::settings::Settings::default();
    settings.set(Some(&"zelda-lttp".into()), Setting::Scrolling, Some(Scrolling::Reversed.value()));
    let mut s = State::new(Init { settings, ..init() });
    assert!(scrolling(&s.applied(Event::Start)).is_empty(), "natural at start, as the compositor starts");
    tap(&mut s, entry("zelda-lttp"));
    tap(&mut s, entry("zelda-lttp"));
    assert_eq!(scrolling(&crate::testkit::start(&mut s, "zelda-lttp")), [Scrolling::Reversed], "the game's, in force");
    assert_eq!(scrolling(&crate::testkit::end(&mut s, "zelda-lttp")), [Scrolling::Natural], "ended: the global one");
    s.settings_mut().global.set(Setting::Scrolling, Scrolling::Reversed.value());
    assert_eq!(scrolling(&s.applied(Event::tick(1000))), [Scrolling::Reversed], "the global one changed");
    assert!(scrolling(&s.applied(Event::tick(2000))).is_empty(), "sent only when it changes");
}

/// The hardware gets settings only from sync: a launch in front has its settings applied with it, as
/// the entry whose window is waited for, while one in the background (autostart, a launcher started for
/// its game) leaves the settings in force as they are. The launch effect carries settings for the
/// launch's environment only; the system applies none of them.
#[test]
fn a_launch_in_front_gets_its_settings_applied_and_one_in_the_background_none() {
    let mut settings = crate::settings::Settings::default();
    settings.set(Some(&"zelda-lttp".into()), Setting::CpuMax, Some(50));
    settings.set(Some(&"ff6".into()), Setting::CpuMax, Some(70));
    let mut s = State::new(Init { settings, autostart: vec!["zelda-lttp".into()], ..init() });
    s.ui_up();
    let global = s.prefs().settings().global;
    let fx = s.applied(Event::Units(vec![]));
    assert!(fx.iter().any(|e| matches!(e, Effect::Launch { entry, .. } if &**entry == "zelda-lttp")), "{fx:?}");
    assert!(!fx.iter().any(|e| matches!(e, Effect::Apply { .. })), "in the background: {fx:?}");
    let fx = start(&mut s, "zelda-lttp");
    assert!(fx.contains(&Effect::Apply { entry: Some("zelda-lttp".into()), settings: s.settings_of("zelda-lttp") }), "now in force: {fx:?}");
    let mut fx = tap(&mut s, entry("ff6"));
    fx.extend(tap(&mut s, entry("ff6")));
    let launch = fx.iter().position(|e| matches!(e, Effect::Launch { entry, .. } if &**entry == "ff6"));
    let apply = fx.iter().position(|e| matches!(e, Effect::Apply { entry: Some(g), settings } if &**g == "ff6" && settings.get(Setting::CpuMax) == 70));
    assert!(launch.is_some() && apply.is_some(), "in front, with it: {fx:?}");
    assert_ne!(global.get(Setting::CpuMax), 70);
}

/// A launch whose window doesn't show (a tray program, or one whose windows go below) holds the main
/// screen's rate only while its window is waited for (see [`crate::session::intent::WINDOW_WAIT`]): the
/// program in front gets its rate back.
#[test]
fn the_refresh_rate_goes_back_when_a_launch_shows_no_window() {
    let mut settings = crate::settings::Settings::default();
    settings.set(Some(&"zelda-lttp".into()), Setting::Refresh, Some(60));
    let mut s = State::new(Init { settings, ..init() });
    s.ui_up();
    let refresh =
        |fx: &[Effect]| fx.iter().filter_map(|e| if let Effect::Compositor(Compositor::Refresh(hz)) = e { Some(*hz) } else { None }).collect::<Vec<_>>();
    s.applied(Event::tick(1000));
    crate::testkit::launch(&mut s, "ff6");
    crate::testkit::show_window(&mut s, "ff6", 5);
    let mut fx = tap(&mut s, entry("zelda-lttp"));
    fx.extend(tap(&mut s, entry("zelda-lttp")));
    assert_eq!(refresh(&fx), [60], "at the launch: {fx:?}");
    let fx = crate::testkit::start(&mut s, "zelda-lttp");
    assert!(refresh(&fx).is_empty(), "running, its window to come: {fx:?}");
    assert!(refresh(&s.applied(Event::tick(1000 + crate::session::intent::WINDOW_WAIT))).is_empty());
    assert_eq!(refresh(&s.applied(Event::tick(1001 + crate::session::intent::WINDOW_WAIT))), [0], "ff6's again");
}

/// A launch that fails gives the main screen back to the settings in force.
#[test]
fn the_refresh_rate_goes_back_when_a_launch_fails() {
    let mut settings = crate::settings::Settings::default();
    settings.set(Some(&"zelda-lttp".into()), Setting::Refresh, Some(60));
    let mut s = State::new(Init { settings, ..init() });
    s.ui_up();
    let refresh =
        |fx: &[Effect]| fx.iter().filter_map(|e| if let Effect::Compositor(Compositor::Refresh(hz)) = e { Some(*hz) } else { None }).collect::<Vec<_>>();
    let mut fx = tap(&mut s, entry("zelda-lttp"));
    fx.extend(tap(&mut s, entry("zelda-lttp")));
    assert_eq!(refresh(&fx), [60], "at the launch: {fx:?}");
    let fx = crate::testkit::launch_failed(&mut s, "zelda-lttp");
    assert_eq!(refresh(&fx), [0], "{fx:?}");
}

/// The screens' power is sent when it changes: the bottom one alone while they are on, and both for idle,
/// with the bottom one as it is set.
#[test]
fn the_screens_power_is_sent_when_it_changes() {
    use crate::idle::IdleEvent;
    let mut s = state();
    s.applied(Event::tick(1000));
    s.applied(Event::Idle(IdleEvent::Watching(true)));
    let outputs = |fx: &[Effect]| fx.iter().filter(|e| matches!(e, Effect::Compositor(Compositor::Outputs { .. }))).cloned().collect::<Vec<_>>();
    let key = |s: &mut State| s.applied(Event::HardwareKey(crate::HardwareKey::BottomPower));
    assert_eq!(outputs(&key(&mut s)), [Effect::Compositor(Compositor::Outputs { top: true, bottom: false })], "the bottom one by hand");
    assert_eq!(outputs(&s.applied(Event::tick(1300))), [Effect::Compositor(Compositor::Outputs { top: false, bottom: false })], "off for idle");
    assert_eq!(
        outputs(&s.applied(Event::Idle(IdleEvent::DeviceInput))),
        [Effect::Compositor(Compositor::Outputs { top: true, bottom: false })],
        "back, the bottom one still off"
    );
    assert!(outputs(&s.applied(Event::tick(1301))).is_empty(), "once");
}

/// While metadata is fetched, a library read again asks for the Library's entries shown first again, since the
/// metadata thread starts over with the new library.
#[test]
fn a_library_read_while_fetching_asks_for_library_views_view_first_again() {
    let mut s = state();
    let first = Effect::FetchFirst(vec!["zelda-lttp".into(), "metroid-zm".into()]);
    assert_eq!(s.applied(Event::Fetching(true)), std::slice::from_ref(&first));
    let fx = s.applied(Event::Library(Box::new(clamshell_library::demo::library())));
    assert!(fx.contains(&first), "the same view, asked for again: {fx:?}");
    s.applied(Event::Fetching(false));
    let fx = s.applied(Event::Library(Box::new(clamshell_library::demo::library())));
    assert!(!fx.iter().any(|e| matches!(e, Effect::FetchFirst(_))), "not fetching: {fx:?}");
}

/// A library read again updates what depends on its entries: the runners paused together, which a runner
/// new in the library then is.
#[test]
fn a_library_read_updates_the_runners_paused_together() {
    let mut s = state();
    s.applied(Event::tick(100));
    let runner = clamshell_library::RunnerOf {
        handover: true,
        pause: vec!["pause".to_owned()].into(),
        resume: vec!["resume".to_owned()].into(),
        ..clamshell_library::RunnerOf::new("android", "Android", true)
    };
    s.settings_mut().set(Some(&runner.key), Setting::Background, Some(crate::settings::Choice::value(crate::settings::InBackground::Pauses)));
    let mut library = clamshell_library::demo::library();
    for g in library.entries_mut().iter_mut() {
        match &*g.id {
            "ff6" => g.launch = clamshell_library::Launch::Steam { appid: 620 },
            "desktop:firefox" => g.runner = Some(runner.clone()),
            _ => {}
        }
    }
    s.applied(Event::Library(Box::new(library)));
    let pause = Effect::RunnerCommand(vec!["pause".into()]);
    assert!(!s.applied(Event::tick(100 + crate::session::background::GRACE - 1)).contains(&pause));
    assert!(s.applied(Event::tick(100 + crate::session::background::GRACE)).contains(&pause), "the new runner is paused together");
}

/// A video's play, once recorded, asks where mpv left it; the answer is kept as the entry's place.
#[test]
fn a_video_ended_asks_where_it_was_left() {
    let episode = "tv:Cosmos/Season 1/1. The Shores of the Cosmic Ocean.mkv";
    let mut s = state();
    s.applied(Event::tick(100));
    launch_now(&mut s, episode);
    start(&mut s, episode);
    s.applied(Event::tick(400));
    let fx = end(&mut s, episode);
    let file = std::path::PathBuf::from("/videos/Cosmos/Season 1/1. The Shores of the Cosmic Ocean.mkv");
    let at = fx.iter().position(|e| matches!(e, Effect::RecordPlay { entry, duration: 300, .. } if &**entry == episode));
    let read = fx.iter().position(|e| *e == Effect::ReadPosition { entry: episode.into(), file: file.clone() });
    assert!(at.is_some() && read == at.map(|i| i + 1), "the play, then the position: {fx:?}");
    s.applied(LaunchEvent::Position { entry: episode.into(), position: Some(700) }.into());
    assert_eq!(s.library_view().entry(episode).map(|g| g.playback.position), Some(Some(700)));
}

#[test]
fn dumping_window_events_is_one_backend_effect_without_changing_windows() {
    use crate::testkit::*;
    let mut s = state();
    let before = s.session().windows().to_vec();
    assert_eq!(
        s.applied(crate::Event::DumpWindowEvents("events.json".into())),
        vec![crate::Effect::Compositor(Compositor::DumpWindowEvents("events.json".into()))]
    );
    assert_eq!(s.session().windows(), before);
}

#[test]
fn immutable_device_profile_is_carried_from_init_through_state_events() {
    for profile in [crate::DeviceProfile::thor(), crate::DeviceProfile::vm(), crate::DeviceProfile::generic()] {
        let mut state = crate::State::new(crate::Init { profile, ..Default::default() });
        assert_eq!(*state.profile(), profile);
        let mut effects = Vec::new();
        state.apply(crate::Event::Home, &mut effects);
        assert_eq!(*state.profile(), profile);
    }
}

/// Quit (SIGTERM at a poweroff or a restart, or nested's window closed) saves at once what waits a moment
/// to be saved, and where the Library and the bottom screen are, then ends ClamShell.
#[test]
fn quit_saves_what_waits_then_ends() {
    let mut s = state();
    s.applied(Event::tick(100));
    s.applied(LevelEvent::Set(crate::Level::Brightness, 70).into());
    let fx = s.applied(Event::Quit);
    let kinds: Vec<&str> = fx
        .iter()
        .filter_map(|e| match e {
            Effect::Save(Save::Brightness(_)) => Some("brightness"),
            Effect::Save(Save::Resume(_)) => Some("resume"),
            Effect::Compositor(Compositor::Quit) => Some("quit"),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, ["brightness", "resume", "quit"], "{fx:?}");
}

/// The keymaps there are at start, with keymap 1's gyro on the pointer.
fn keymaps_with_the_gyro() -> crate::keymap::Keymaps {
    use crate::keymap::{Binding, Input, Output};
    let mut keymaps = crate::keymap::Keymaps::initial();
    assert!(keymaps.get_mut(1).unwrap().set(Input::Gyro, Some(Binding::to(Output::Pointer))));
    keymaps
}

/// The Gyro effects among `fx`.
fn gyro(fx: &[Effect]) -> Vec<bool> {
    fx.iter().filter_map(|e| if let Effect::Gyro(on) = e { Some(*on) } else { None }).collect()
}

/// The gyro's stream is open while a game whose keymap maps the gyro has the pad, after the keymap and the
/// route; it closes when the Library comes in front, opens again with the game, and closes as the screens
/// go off for idle.
#[test]
fn the_gyro_is_open_while_a_game_using_it_has_the_pad() {
    let mut s = started(Init { keymaps: keymaps_with_the_gyro(), ..init() });
    s.applied(Event::Idle(crate::idle::IdleEvent::Watching(true)));
    s.settings_mut().set(Some(&"zelda-lttp".into()), Setting::Keymap, Some(1));
    assert!(gyro(&s.applied(Event::tick(1000))).is_empty(), "closed at start: not sent");
    let zelda = launch(&mut s, "zelda-lttp");
    let mut fx = s.observed(vec![win_of(7, "zelda3", &zelda)]);
    fx.extend(s.applied(WindowEvent::Activate(7).into()));
    let route = fx.iter().position(|e| *e == Effect::PadRoute(PadRoute::Game));
    let open = fx.iter().position(|e| *e == Effect::Gyro(true));
    assert!(route.is_some() && open.is_some() && route < open, "the route, then the gyro: {fx:?}");
    assert_eq!(gyro(&s.applied(Event::Home)), [false], "the Library in front");
    assert_eq!(gyro(&s.applied(WindowEvent::Activate(7).into())), [true], "the game again");
    assert!(gyro(&s.applied(Event::tick(1001))).is_empty(), "once");
    assert_eq!(s.idle().stage(), crate::idle::Stage::Awake);
    assert_eq!(gyro(&s.applied(Event::tick(1300))), [false], "the screens off for idle");
    assert_eq!(s.idle().stage(), crate::idle::Stage::Off);
    assert_eq!(gyro(&s.applied(Event::Idle(crate::idle::IdleEvent::DeviceInput))), [true], "back");
}

/// A game whose keymap doesn't map the gyro, or maps it to nothing, leaves it closed.
#[test]
fn a_keymap_without_the_gyro_leaves_it_closed() {
    use crate::keymap::{Binding, Input, Output};
    let mut keymaps = crate::keymap::Keymaps::initial();
    assert!(!keymaps.get(1).unwrap().uses_gyro(), "the initial keymap");
    keymaps.get_mut(1).unwrap().set(Input::Gyro, Some(Binding::to(Output::Nothing)));
    assert!(!keymaps.get(1).unwrap().uses_gyro(), "mapped to nothing");
    let mut s = started(Init { keymaps, ..init() });
    s.settings_mut().set(Some(&"zelda-lttp".into()), Setting::Keymap, Some(1));
    s.applied(Event::tick(1000));
    let zelda = launch(&mut s, "zelda-lttp");
    let mut fx = s.observed(vec![win_of(7, "zelda3", &zelda)]);
    fx.extend(s.applied(WindowEvent::Activate(7).into()));
    assert_eq!(s.pad().route(), PadRoute::Game);
    assert!(gyro(&fx).is_empty(), "{fx:?}");
}

/// The gyro in a layer other than Base counts: the layer may come on in the game.
#[test]
fn the_gyro_in_another_layer_counts() {
    use crate::keymap::{Binding, Input, Output, Side};
    let mut k = crate::keymap::Keymap::new(1, "aim");
    let layer = k.add_layer("aim").unwrap();
    assert!(!k.uses_gyro());
    assert!(k.set_in(layer, Input::Gyro, Some(Binding::to(Output::Stick(Side::Right)))));
    assert!(k.uses_gyro());
}

/// A restarted pad thread starts with the gyro closed, so it is sent again whether it is wanted open.
#[test]
fn a_restarted_pad_is_sent_the_gyro() {
    let mut s = started(Init { keymaps: keymaps_with_the_gyro(), ..init() });
    s.settings_mut().set(Some(&"zelda-lttp".into()), Setting::Keymap, Some(1));
    s.applied(Event::tick(1000));
    let zelda = launch(&mut s, "zelda-lttp");
    let mut fx = s.observed(vec![win_of(7, "zelda3", &zelda)]);
    fx.extend(s.applied(WindowEvent::Activate(7).into()));
    assert_eq!(gyro(&fx), [true]);
    assert_eq!(gyro(&s.applied(Event::Restarted(Thread::Pad))), [true], "sent again");
    s.applied(Event::Home);
    assert_eq!(gyro(&s.applied(Event::Restarted(Thread::Pad))), [false], "closed, also sent again");
}
