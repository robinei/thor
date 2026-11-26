# State machines

What each feature's state is, how it moves, how features interact, and what pins each of these in tests.
`AGENTS.md` asks that a change to a feature updates its part here in the same change.

Notation: `state --event / condition--> state [effects]`. **Test:** the test that asserts the outcome
(file in `crates/state/src` unless the area names another), or **GAP** (nothing asserts it). The problems
found when this was first written (S1 to S51, all fixed), the decisions taken on them, and the notes kept
while the compositor was built are in `history/state-machines-notes.md`.

## Session: launches (session/)

### Window lifecycle and placement

`Event::Window` applies one change; `WindowBatch` applies one dispatch of the X11 window manager (a
window's facts and its title) before settling once.
State commits placement and selection during `apply`. A compositor reads `Session::place`,
`top_window`, `bottom_window` and `keyboard_focus` immediately after it returns. Home groups
(`Window.group`, a `Group`: an entry's by its key, holding all its launches' windows, or a window's own
for a window of no entry) are not physical output locations: a window below retains its home group. A
window of no entry has none until the settle after the event that opened it gives it one. The session holds the top screen's window (`top`, none while the Library is in front) and the bottom
screen's one slot (`bottom`), each once, and each group's selected window while it is hidden; keyboard
focus is independent and may
belong to a bottom client or ClamShell's UI (`None`).

`Opened` and `Changed` carry the window's facts (`WindowFacts`: id, app id, title, parent, limits,
role, colour, unit, processes and the game its launcher marked its process with), never its placement; the session's record of a window is those facts
with its group and screen, and a claim made on it. A window's owner is its main window's, worked out from
facts and claims only, never from the group it was placed in (`Session::running_of`): a library mark, its
unit (not a found program's before it is adopted: `a_found_program_doesnt_take_windows_by_its_keys_unit`), a found program's process, another main window of its process and app id; then a claim (a browsed
file's entry took it, or a window of no program went to the program in front's group); then a found
program's app id, which a claim stands against. Its group follows: the owner's, else the claim, else a
library mark's or launch unit's entry, else its own (`Session::home_of`). It is worked out as the window
opens and again at every settle (`Session::place_windows`), so it is never left behind by a change. On
`Opened` the state also decides whether the window comes in front (`Session::opening_focus`, below),
before returning. A known parent's bottom placement is inherited. `Changed` updates what the client
reports (app id, parent, limits, role, colour); it keeps the title, `x11` and the process (unit, process
ancestry and launcher's game) as `Opened` gave them, and cannot undo placement. `Title` is independent. The compositor sends Opened, Closed,
KeyboardFocus, and Activate once a token is checked, as each happens, and a window's Changed and Title at
the frame, once however many requests came, in one batch when both; a later fact cannot overwrite a newer
state decision.

Placing is the session's own: the steps in the Effects columns here and below (Focus, Show(Library), Move,
Down, Up, Return) are its window commands (`WindowCommand`), applied to the state during
`apply`, not effects sent out. The only window effect is closing (`Compositor::Close`). The Library is not a
window: it is in front when no top window is shown, and `Show(b)` puts a built-in (the Library, or the
Device view) in front, deselecting the top windows.

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| absent | Opened | present, home assigned synchronously, in front if its opening focus says so | Move before exact Focus when needed | windows `lifecycle_open_and_close_follow_launch_ownership`, `a_window_opens_in_front_as_its_opening_focus_says`, `a_launchs_window_and_its_rule_are_placed_before_its_unit_is_listed` |
| present | duplicate Opened | unchanged | — | windows `lifecycle_messages_keep_one_window_and_ignore_late_messages` |
| present | Title | updated title | matching bottom rule sends Down once | windows `lifecycle_title_applies_a_bottom_rule_once` |
| present | Changed | updated facts, same place and selection; title, `x11` and process kept from Opened | ownership rules may assign its home | windows `stale_identity_facts_cannot_undo_a_placement`, `changed_facts_keep_a_windows_x11_and_process` |
| present | Closed | absent, out of the bottom slot; a dialog in front brings back its parent, another window its group's; else what was in front before: the most recent top group still shown, or the Library if the Library was put in front since (the program was launched from it), the Library last | exact Focus or Show(Library) when a group empties | windows `lifecycle_close_falls_back_once_and_retains_the_other_windows`, `a_dialogs_close_brings_back_its_parent`, `closing_the_window_below_empties_its_slot`; front tests, `a_closed_window_goes_back_to_library_view_if_library_view_was_in_front_before_it` |
| absent | late Closed, Title, Changed, Activate or keyboard focus | unchanged | — | windows `lifecycle_messages_keep_one_window_and_ignore_late_messages`, `backend_changes_keep_the_placement`, `keyboard_focus_is_independent_of_both_screens_selected_content` |
| present on top | validated Activate | selected now | thaw/resume owner before exact Focus or Show(Library) | windows `activation_selects_the_window_on_its_screen`, `activation_thaws_a_suspended_owner_before_selecting_its_window` |
| present below | validated Activate | bottom shows this window now (the windows' tab opens) | thaw/resume owner, keyboard focus to it | same |
| either screen selected | KeyboardFocus(Some(id)) of a window shown, or None | the keyboard to that screen's stack, or ClamShell's UI; content stays; a window no screen shows is ignored | — | windows `keyboard_focus_is_independent_of_both_screens_selected_content` |
| top, regardless of keyboard focus | Down, including a remembered rule | previous bottom returned to its home without activation; requested window below; same-program next top or recent group/the Library selected; the keyboard to the top window | Return before Down, then exact top Focus/fallback | bottom `moving_another_window_down_swaps_the_single_bottom_slot`; windows `displacing_another_programs_bottom_window_does_not_activate_it`, `moving_the_top_window_does_not_require_keyboard_focus_there`, `a_window_sent_down_gives_the_keyboard_to_the_top_window` |
| below, shown or covered | Up | top at retained home, selected now; bottom shows ClamShell | Up to explicit home | bottom `moving_another_window_down_swaps_the_single_bottom_slot` |
| front launch waiting | Home or another explicit selection | foreground intent cancelled | navigation's own effects | windows `home_cancels_a_launchs_late_request_to_take_the_front`, `activating_another_window_cancels_a_launchs_late_request_to_take_the_front` |

Remembering a new bottom rule leaves existing sibling placements alone, including other launches of
the same app (`remembering_a_bottom_rule_does_not_move_existing_siblings_of_other_launches`). Subsequent
matching windows use the rule and displace the current bottom occupant.

The foreground launch intent (`front_launch`) and two-second replacement history are domain rules:
an explicitly requested launch may show its first window, and a splash may be replaced without losing
its place. When the window in front closes and its program still runs, the intent is set again for that
program for `REWAIT_SECS` (30), so its next window comes in front however late, as Steam's window after
its update dialog (`a_running_programs_next_window_is_shown_after_its_window_in_front_closed`). A
launch shows only the game; but once a launcher's game, launched in front, has waited
`LAUNCHER_SHOWN_AFTER` (30 s) for its window, the launcher's group comes in front
(`Session::follow_launcher`, a step of settle after the going back): a launcher still busy that long is
usually showing something to see, a prompt as a plain window that the dialog rule misses, its progress or
an error. It is promoted as a launcher's dialog is (`FrontIntent::promoted`), so it isn't remembered as
having been in front, and the game's window takes the front when it comes. A waiting again after the
game's window closed (`REWAIT_SECS`) is not a launch and brings nothing in front. The
compositor reads the placement they lead to from the state after `apply`.

At most one window is shown on top and one placed below, since each is one slot. Live ids are unique,
the slots name live windows and never the same one, remembered selections belong to their home groups,
and keyboard focus names a shown window or none: it is computed, the topmost of the stack on the screen
the keyboard is on (`Session::keyboard_focus`), so a window no screen shows can't have it. The randomized
event-sequence test checks these after every event, including lifecycle, activation and keyboard focus.
The allocation test includes repeated lifecycle events, Home-held changes, controller focus and activation with live bottom rules.

The compositor's tests check placement before the first configure with real clients
(`an_xdg_window_is_placed_and_configured_before_its_first_buffer`), and
`tests/nested-compositor.py` moves between the screens with real programs; the VM suite checks session
adoption, input routes and services. A dialog takes its parent's group and its parent's screen; a window of the process and app id of one open takes its group, whatever its client was identified as (`a_found_programs_next_window_joins_its_group_after_the_move`).

A screen shows a stack (`Session::stack`): the window in its slot's root, the window its parents lead to,
then the root's dialogs in the order they opened. The last takes the input and the keyboard; selecting a
window with dialogs selects its last. The compositor draws the stack back to front, each window placed by
its own presentation, with a black layer (`clamshell_ui::DIM`) behind the topmost darkening the rest, which
shows why they take no input; a touch there reaches nothing. Moving a dialog down moves its stack, and
window rules leave dialogs to their parent (`a_windows_dialogs_show_over_it_the_last_taking_the_input`,
`a_dialog_of_a_window_below_shows_below_over_it`). A window closing leaves its dialogs one stack, the first
standing for it as the root, on its screen (`closing_the_window_below_under_its_dialog_leaves_the_dialog_below`,
`a_closed_windows_dialogs_stay_one_stack`).
Stepping through a program's windows, the overview and Home with B go by stacks: a step is to another
stack, the overview has a cell for each, and Home with B closes the topmost
(`top_window_switching_steps_over_whole_stacks`, `home_b_closes_the_bottom_screens_dialog_over_its_window`).

The settle steps that follow the session (units, windows, window rules, what is shown, background,
quitting, dock) run in the order `State::settle`'s doc lists, with the test that pins each order that
matters.

### Launches

State: `Session.launching`, `running` (each with `origin: Ours | Found{pid} | Windows{since, until}`,
`seen`, `app_id`, `tray`), `units`, `front_launch`, `quitting`.

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| Idle | Play of the Device entry (`builtin:device`) | Idle | the Device view opens | device `the_device_entry_opens_it_…` |
| Idle | Play of another tool | Idle | `Tool` | running `play_of_a_tool_asks_for_it_and_of_an_unknown_id_does_nothing` |
| Idle | Play of a group | Idle | the Library reveals it, `Show(Library)` | dock `library_view_pins_and_unpins_any_entry_…` |
| Idle | Play of an id not in the library | Idle | nothing | same |
| Idle | Play, OpenAnother, autostart, a Steam game found by app id | Launching | runner resumed if paused; `Save(Resume)`; `Launch`; `front_launch` if in front; Starting notice when the user asked for it (see Starting) | tests `a_launch_says_it_is_starting`; background `a_runner_paused_together…` |
| Idle | Play of a Heroic game (Heroic's entry in the library) | Running(Windows) until `LAUNCHER_WAIT`, known by Heroic's mark; Heroic's entry Launching, in the background | `Launch` of Heroic's entry with `--no-gui` and the game's URL; `front_launch` of the game if in front | running `a_heroic_game_is_launched_by_heroic_and_runs_as_its_own_entry` |
| Launching | the same launched again | Launching | nothing | running `an_entry_runs_its_plays_count_…` |
| Launching | `Units` lists its unit | Running(Ours) | second screen may go dark again | running `a_launch_runs_while_a_unit_…`; tests `…start_and_end_come_to_the_same_in_any_order` |
| Launching | LaunchFailed, browsed file or app-id launch | Running(Windows, unseen, until now+15 s) | — | running `a_file_handed_to_another_program_…` (browsed); `a_failed_launch_known_by_app_id_waits_for_its_window` |
| Launching | LaunchFailed otherwise | Idle, or as it was for another launch of an entry that runs (Open another) | NotStarted notice, logged at warn | tests `a_launch_that_didnt_start_says_so`, `a_second_launch_that_didnt_start_says_so` |
| Launching | no answer from the launcher in 30 s | Idle | NotStarted notice; `front_launch` cleared | running `a_launch_never_answered_is_given_up` |
| Idle | LaunchFailed of no launch waiting (a late answer to one given up; the failure names its launch, so a newer launch of the entry waits on) | Idle | nothing | running `a_launch_failure_after_it_was_given_up_says_nothing`, `a_late_failure_leaves_a_newer_launch_of_the_entry_waiting` |
| Idle | `Units` lists a unit of a library entry (an earlier ClamShell) | Running(Ours) | — | running `entries_started_before_clamshell_…` |
| Idle | `Units` lists a scope of a key not in the library, a window or tray icon in it | Running(Ours), as found, named by the name whose key is the scope's (until a window or icon comes, nothing) | — | found `a_found_program_in_our_scope_is_found_again_after_a_restart` |
| Idle | a window with a library entry's mark (not Steam's): a handed-over app's app id, a Heroic or Lutris game | Running(Windows, seen) | Focus once in its group | running `an_app_handed_over_…`, `a_game_started_in_its_launcher_runs_as_its_entry` |
| Idle | a Steam game's window by app id | Launching, launched before the windows are followed, so its window isn't found as a program | as a launch | running `a_game_steam_started_is_followed…`; tests `a_steam_game_found_by_its_window_is_launched_not_found_as_a_program` |
| Idle | a stray window of no entry | Running(Found) | Move (its windows; a dialog stays with its main window, as `running_of` has it), Focus if focused, FindIcon, Adopt (own pid) | found `a_window_of_no_entry_…` and its siblings; `a_dialog_over_another_programs_window_stays_in_that_programs_group` |
| Idle | a tray icon not in a unit of ours (device session) | Running(Found{tray}) | Move/Focus, Adopt | tray `a_program_with_a_tray_icon_runs…` |
| Running(Found) | its scope listed | Running(Ours) (pid dropped, tray key kept) | — | tray test; tray `an_adopted_tray_program_keeps_its_menu` |
| Running(Found) | icon gone and no windows | Idle, no play recorded | — | tray test |
| Running(Ours) | unit gone while quit or force killed, no window seen yet | Idle | `RecordPlay`; logged at info | running `a_steam_game_force_killed_while_steam_starts_for_it_ends` |
| Running(Ours) | unit gone, a mark and windows (or just started, no window yet) | Running(Windows) since its launch, its first window waited for `HANDOFF`, a launcher's game's `LAUNCHER_WAIT` | — | running `a_game_known_by_app_id_runs_on_by_its_windows_after_its_unit`, `a_game_handed_over_to_its_running_launcher_is_known_by_the_launchers_mark`; its window come and gone: as below, `a_launchers_game_ends_with_its_unit_once_its_window_has_closed` |
| Running(Ours) | unit gone otherwise | Idle | `RecordPlay`; NotStarted if it never had a window or tray icon and isn't quitting | tests `a_launch_that_ends_without_a_window_didnt_start`; tray `a_program_with_only_a_tray_icon_started` |
| Running(Ours or Windows), unseen | the unit of its launcher started for it (Steam started for a Steam game, named with the game's launch's time and counter), once listed, gone: killed, failed or exited | Quitting(ended), then Idle with its unit | as ForceKill; NotStarted notice and a warn, unless already quitting | running `a_steam_game_ends_when_the_steam_started_for_it_ends_first`; once its window came, nothing: `steam_ending_after_its_games_window_came_leaves_the_game` |
| Running(Windows, unseen) | a new stray window before `until` | Running(Windows, seen) | Move, Focus | running `a_file_handed_…` |
| Running(Windows, unseen) | past `until` | Idle, no play | — | running `a_file_handed_…` |
| Running(Windows, unseen) | quit or force killed | Idle, no play; logged at info | — | running `a_launchers_game_force_killed_before_its_window_ends_at_once` |
| Running(Windows, seen) | no windows left | Running(Windows, seen) until `REOPEN_SECS` later, then Idle; a window again in the meantime keeps the run (a program replacing its only window) | `RecordPlay` from `since`, at the end | running `an_app_handed_over_…`, `a_program_replacing_its_only_window_runs_on` |
| Running | Show / Play | same | thaw, runner resumed, Focus; else tray Activate and `front_launch`; else, for a launcher with a command to show itself (Steam), `ShowLauncher` and `front_launch` (see Steam's interface); else NoWindow notice | background `pauses_hidden_thawed_…`; dock `running_entries_join_the_dock…`; running `a_windowless_steam_tapped_on_the_dock_is_asked_to_open_big_picture`, `a_windowless_program_that_cant_be_asked_says_it_has_no_window` |
| Running | Show when every window is moved down | same | thaw, runner resumed; the bottom screen shows them (the windows' tab opens) | running `show_of_an_entry_whose_windows_are_all_below_shows_them_there` |
| Running | Quit | Quitting | thaw, Close(windows) | running `quit_closes_the_windows_then_ends_…` |
| Quitting | windows gone, still runs | Quitting(ended) | EndRun, or EndProcesses (found, own pid) | same |
| Quitting | no longer runs | removed | runner stop, unless the end ran it (once) | same; running `a_quit_that_ends_an_entry_runs_its_runners_stop_once` |
| Quitting | its windows still there 10 s after they were asked to close (a close refused) | Running, not quitting: paused hidden again, not ended when its windows close later | — | running `a_quit_refused_is_given_up` |
| Running | ForceKill | Quitting(ended), so that nothing quits it again while it still runs (Quits when closed) | thaw, EndRun{force} or EndProcesses{force} | same; background `a_force_killed_entry_isnt_quit_again_by_quits_closed`, `force_kill_thaws_a_paused_entry_then_ends_it` |
| not running | Quit / ForceKill | unchanged | nothing | running `quit_and_force_kill_of_an_entry_not_running_do_nothing` |

### Starting (apply/launching.rs `launch_asked`, apply/queries.rs `State::starting`)

A launch the user asked for (the Library's Play, a stopped dock tile, Open another, Enqueue) shows the
Starting notice ("Starting TITLE…", 2 s) once launched. Autostart, a launcher's game launched once its
launcher has started, and a Steam game found by its window get none. After the notice, an entry says it
is starting for as long as `Session::starting` holds (its launch asked for and not listed, or it runs with
no window yet, waited for in front or by its windows): on its dock tile, under its name, and in the
Library's details, in the Open row, both worded by one function (views `format::Starting`): "Starting…",
or "Starting · LAUNCHER first". The dock tile's picture also pulses, grey and in colour by turns with each
second of the state's clock (the 1 s tick), so snapshots, at a fixed clock, are fixed too.

    not starting --launch asked for--> starting [Starting notice]
    starting --its unit listed, no window yet--> starting, as long as the game takes (a Steam game's first start: minutes)
    starting --its window comes (seen), LaunchFailed, no answer in LAUNCH_WAIT, the unit gone without a window--> not starting (NotStarted notice where the launch failed)
    starting --quit or force killed, its unit gone--> not starting
    starting --the launcher started for it (Steam) gone before its window--> not starting [force kill, NotStarted notice]
    starting (listed) --Home or another launch in front--> not starting (no longer waited for in front)

"LAUNCHER first" (`Session::launcher_first`) only while the launcher of the entry's game (Steam, Heroic,
Lutris) doesn't run, or runs with no window or tray icon yet having been started for this launch: a unit
of the launcher's named with the game's launch's time and counter, as the launcher thread names Steam's
when it starts it for a game (system `steam_started_for_a_game_has_a_unit_of_its_own`). A Steam that ran
before, which shows no window or tray icon (`-silent`), isn't first; nor is a launcher the library has no
entry for, whose running isn't known. Heroic, started by the game's launch as a launch of its own entry,
is first until its unit is listed, Heroic's launch not being named after the game's.

| Case | Test |
|---|---|
| Library's Play: the notice | tests `a_launch_says_it_is_starting` |
| a stopped dock tile: the notice for a moment, starting through its start until the window | tests `a_launch_from_the_dock_says_it_is_starting_until_its_window_comes` |
| Open another: the notice | tests `open_another_says_it_is_starting` |
| Enqueue of a file alone: the notice | enqueue `a_file_alone_with_nothing_playing_plays_as_itself` |
| LaunchFailed: not starting, NotStarted notice | tests `a_failed_launch_is_no_longer_starting` |
| Steam first while Steam was started for it (through the 40 s of logging on); not when launched again with Steam running | running `steam_first_only_while_steam_was_started_for_the_game` |
| Heroic first until it is up | running `a_heroic_game_is_launched_by_heroic_and_runs_as_its_own_entry` |
| the dock tile starting, and its pulse a second later | snapshots `dock-starting.png`, `dock-starting-pulse.png`; views `format::tests::starting` |

### Steam's interface (system/launch/steam.rs, packages/thor-session)

Steam is started in its controller interface, `-gamepadui`, every way it starts: its packaged desktop
entry and steam:// links run `steam -gamepadui %U`, and a Steam game from the Library runs `steam -gamepadui
-silent -applaunch ID`, as a launch of Steam's desktop entry when the client isn't running (with only
`WAYLAND_DISPLAY` and `DISPLAY` from the game's environment), or handed to the running client; `-silent`
keeps a cold start from showing the client's window. A launch shows only the game; if its window hasn't
come 30 s after the launch was asked for, Steam's window comes in front, if it shows one, until the
game's does (see Front and Home).

    no client --Launch(Steam game)--> the client started as Steam's own launch, its unit named with the game's launch's time and counter, so two such starts never share a name (`steam_started_for_a_game_has_a_unit_of_its_own`) [the argv above]; the game's unit runs `clamshell --follow-steam ID`
    client running --Launch(Steam game)--> the request handed to the client; the follower started

A cold client takes `-applaunch` once it has logged on. On the device (2026-11-12, Dark Souls) that
took 37 s, then Steam ran the game's install script (`AppId=ID Install=1`, Proton under FEX) for 75 s
with no window, and created the game's process 1 min 57 s after the tap; the game's window comes about
25 s later. Its logs (console_log.txt: `ExecCommandLine`, `GameAction ... LaunchApp changed task to`)
show each step. The override-redirect windows Wine opens during the install script never map. `-silent`
makes the client start in its desktop interface whatever `-gamepadui` says (`ComputeStartupMode: forcing
desktopui via -silent`), with no window and no tray icon. A Show or Play of Steam's entry while it has no
window, as from its dock tile while it was started for a game or while only its game is shown, asks it
to open Big Picture:

    Steam running, no window --Show/Play of Steam's entry--> ShowLauncher(Steam's command + steam://open/bigpicture) [run on the processes thread, not waited for or ended, since a client still starting may hold it]; front_launch for Steam's entry (REWAIT_SECS), so its window comes in front of the game when it opens; no NoWindow notice

Tests: `only_steams_entry_has_a_command_to_show_itself`,
`a_windowless_steam_tapped_on_the_dock_is_asked_to_open_big_picture`,
`steam_tapped_while_only_its_game_is_shown_opens_big_picture_in_front`, system
`a_launchers_command_to_show_itself_runs_without_being_waited_for`; the cold start's command,
`a_cold_steam_is_started_silently_with_the_game_on_its_command_line`. That the ARM client opens Big
Picture for the URL while running in its silent desktop interface is a device check.

Neither way passes the game's environment: the request is handed over, and Steam's own environment
would reach every game. The game gets its settings from Steam's launch hook instead
(`clamshell/steam/steam-launch-wrapper`, which Steam runs for every game, however started; see
docs/runners.md), which runs `clamshell --launch-env steam:ID`:

    hook --app id (AppId=ID among its arguments, else SteamAppId) and --launch-env prints--> the variables exported; Valve's wrapper exec'd
    hook --no app id--> logged (clamshell-steam); the game runs as it is
    hook --launch-env fails--> logged; `clamshell ctl launch-env failed steam:ID`; the game runs as it is
    hook --Valve's wrapper missing--> logged; the command after `--` exec'd
    state --StartedWithoutSettings(entry)--> WithoutSettings notice (its title, else its id); logged at warn

The hook's cases are `tests/steam_hook.rs` (a fake `clamshell`, `logger` and wrapper), `--launch-env`'s
runner `a_steam_games_runner_is_found_without_reading_the_library`, the notice
`a_steam_game_started_without_its_settings_says_so`. That Steam calls the hook with the app id and that
the variables reach the game in Valve's container was checked on a desktop's x86 client by hand
(docs/runners.md); the ARM client's path is a device check.

The state's side is pinned by `steams_windows_open_behind_a_steam_games_launch`,
`a_game_steam_started_is_followed_as_a_launch_beside_the_others`,
`a_steam_game_library_view_started_ends_by_the_launcher_not_its_windows`,
`a_steam_games_window_is_the_games_though_it_runs_in_steams_scope`,
`a_steam_game_found_by_its_window_is_launched_not_found_as_a_program`,
`a_launchers_game_still_without_its_window_brings_the_launcher_in_front` and
`a_launcher_without_a_window_is_not_brought_in_front`. The `-gamepadui` argument and the interface it gives are checked on
the device.

`clamshell --launch-env` takes a missing settings folder as the defaults; a folder that can't be
listed, or a file there that can't be read or parsed, ends it with an error and no environment, and the
hook then says LaunchEnvFailed and starts the game with its own environment (a session's start still
skips and logs a single unreadable file). Tests: `launch_env_reports_broken_existing_settings_but_accepts_missing_settings`
(the real command), `broken_settings_in_the_real_command_reach_the_hooks_notice_branch` (the hook).

### Android's Wayland relay (system/waydroid/wire.rs)

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| relaying | a header or body still incomplete | relaying | kept, at most one largest legal message (65,532 bytes) | `incomplete_headers_and_bodies_are_distinct_from_invalid_sizes`, `a_maximum_sized_valid_message_passes_through_the_bounded_buffer` |
| relaying | a declared size under 8 bytes or not a multiple of 4 | ended | warned; both sockets closed, the descriptors received released; the reverse relay ends with the closed socket | `malformed_input_ends_both_sockets_and_releases_received_descriptors` |
| relaying | descriptors with bytes not yet passed on | relaying | kept, and sent with the next bytes passed on, never alone; over 28 spread over several parts; over 112 waiting ends it | `a_descriptor_with_half_a_message_goes_on_with_the_rest`, `more_descriptors_than_a_send_holds_go_over_several_parts` |

### Front and Home

| Trigger | Result | Test |
|---|---|---|
| settle: the front group has no window left | Focus the most recent top group, else Show(Library); remember it 2 s | front `a_closed_window_goes_back_…` |
| settle: within 2 s a window reappears there | Focus it | front `a_window_in_front_replaced_at_once_…` |
| settle: `front_launch` and its window arrived | Focus, cleared | tests `a_launchs_first_window_is_shown_before_…` |
| `front_launch` (session/intent.rs) is set | for a launch in front: that launch's unit, until `WINDOW_WAIT` (600 s) after it was asked for, its launcher due in front 30 s after (see below); else the entry's key, any window of it counting: a tray Activate and a closed front's program still running (`REWAIT_SECS`), a launcher's game (`LAUNCHER_WAIT`), a program found by its window (`HANDOFF`). No intent is made up of a unit that isn't listed, and none is without a deadline | randomized test, invariant 4 |
| settle: `front_launch` past its deadline, its launch neither starting nor listed (unless its entry runs by its windows), or its entry no longer running | cleared: other programs' new windows open in front again | tray `a_launch_that_never_shows_a_window_is_given_up`, `an_activate_never_answered_is_given_up` |
| settle: `front_launch` a launch of a launcher's game (Steam, Heroic, Lutris; `launchers::launcher_of`) asked for `LAUNCHER_SHOWN_AFTER` (30 s) ago or more, its window not come | the launcher's group in front: Focus of the window it shows on the top screen, promoted as for a launcher's dialog (not remembered as having been in front); it stays until the game's window takes the front, the launcher going behind, or the intent ends (Home, another launch, the deadline). Once only. With no window on the top screen (Steam started `-silent`), nothing, until it shows one; the launcher is not asked to show itself (a tap on its dock tile does ask, see Steam's interface). Already in front, it stays as it is. Before 30 s, and for a launch of no launcher's game, nothing | running `a_launchers_game_still_without_its_window_brings_the_launcher_in_front`, `home_while_a_launcher_is_in_front_for_its_game_cancels_it`, `a_launcher_without_a_window_is_not_brought_in_front`, `a_launch_of_no_launchers_game_never_brings_another_program_in_front`, `a_heroic_game_still_without_its_window_brings_heroic_in_front`; randomized test, invariant 4 |
| settle: the front group has no window left and its entry still runs | `front_launch` waits for a window of the entry from any of its launches | front `a_running_programs_next_window_is_shown_after_its_window_in_front_closed`, `a_running_entrys_next_window_is_shown_from_any_of_its_launches` |
| Show of a running entry (launched, adopted or found) with no window but a tray icon | tray Activate; `front_launch` for the entry's next window | tray `a_launched_program_in_its_tray_shows_its_window_when_its_tile_is_tapped` |
| Home, the Library not in front | Show(Library); cancel foreground launch intent | front `home_always_shows_library_view_and_repeated_home_stays_there` |
| Home, the Library in front | stays; close Device view first if open | same; device `home_goes_to_the_library_from_the_device_view` |
| WindowPrevious / WindowNext | wrap within the selected top program's stacks, skipping the bottom slot; absent/single/the Library do nothing | windows `top_window_switching_wraps_within_the_program_and_skips_the_bottom_slot`, `top_window_switching_steps_over_whole_stacks` |
| dock tap on the entry in front with two or more top-level windows on the top screen | Overview open, the window in front chosen (a dialog's root); the window in front stays; again closes it | overview `a_tap_on_the_entry_in_front_shows_its_windows_and_the_pad_picks_one`, `one_window_and_its_dialog_open_no_overview` |
| Overview: Step(dir) / Choose or Pick(id) (a window pressed, as `PointerEvent::Act`) / Close | the choice moves within the grid; the window comes in front and it closes; it closes | overview `the_entry_again_or_b_goes_back_and_a_tapped_window_comes_in_front`, `a_window_of_the_overview_pressed_comes_in_front` |
| settle: Overview open, its group not in front or one window left | closed; a chosen window gone leaves the first chosen | overview `it_closes_with_its_group_out_of_front_or_one_window_left` |
| HomeHeld(bool) | the button's state, by which the overlay draws the window arrows (with another top window); a new hold starts unused, so the HomeTap after a Home-held arrow is taken by it; repeated values do nothing | windows `pad_activity_returns_keyboard_focus_to_top_without_moving_windows` |
| PadActive | keyboard focus returns to selected top content; placement stays | same |
| settle: program in force | the focused top window's owner, else the kept one if it runs, else the last running | running `the_settings_follow_the_front`, `the_program_in_force_falls_back_to_the_last_started` |

### Background (per entry and per runner)

State: `Pauses{unused, paused: Hidden | Held}`.

| From | Condition / event | To | Effects | Test |
|---|---|---|---|---|
| Running | set to pause, windows, none visible, not quitting, 10 s | Paused(Hidden) | Freeze on | background `pauses_hidden_…` |
| Paused(Hidden) | shown, no windows, quitting, setting changed | Running | Freeze off | background tests, `a_paused_game_set_to_run_hidden_is_thawed_at_once`; shown again as the front window closes, in the same event: tests `a_paused_game_shown_when_the_front_closes_is_thawed_at_once` |
| any | Suspend | Held | Show(Library) if visible; Freeze on | background `a_suspended_entry_stays_frozen_…`; dock `the_menus_autostart_and_suspend` |
| Held | shown after its windows were seen hidden (one suspended in view stays frozen while its window is still shown), Show, Quit, ForceKill | Running | Freeze off | same |
| — | `Frozen(keys)` at start | Held (kept while its unit is listed, until its entry runs) | — | same; found `a_found_program_in_our_scope_is_found_again_after_a_restart` |
| Running | set to quit when closed, seen, no windows | Quitting | as Quit | background `quits_closed_ends_once_…` |
| runner | none shown, launching or starting for 10 s | runner paused | RunnerCommand(pause) | background `a_runner_paused_together…`, `a_runner_isnt_paused_while_a_launch_waits_for_its_unit` |

Freeze and RunnerCommand have no acknowledgement; the state assumes they worked. RunnerCommand, EndRun,
Adopt, EndProcesses and Enqueue are carried out one after another in the order sent, on the processes
thread, so a runner's pause then resume leaves it resumed (system
`what_is_done_to_programs_is_done_in_the_order_asked`); a runner's command has 20 s.

### Tray, autostart, enqueue

- Tray: `set_tray` does nothing when unchanged; icons whose unit is ours give their menu to that entry,
  and an adopted entry keeps the key of the icon it was found by; an icon of a running Found entry sets
  its tray key, not its pid. Test: tray `a_program_with_a_tray_icon_runs…`,
  `a_guest_in_a_desktops_session_adopts_none…`, `an_adopted_tray_program_keeps_its_menu`,
  `a_tray_icon_gives_no_process_to_an_entry_found_in_another_programs`.
- Autostart: once, at the first settle after units are known and the library is read, launching
  unshown what isn't running. Tests: autostart `chosen_entries_start_once_…`,
  `chosen_entries_wait_for_the_library`.
- Enqueue: to the runner's running instance whose group was in front most recently; without one, a
  single file plays and several launch together; the file selection is cleared. Test: enqueue
  `enqueue_plays_with_nothing_playing_then_adds_…`, `enqueue_goes_to_the_launch_most_recently_in_front`,
  `a_file_alone_with_nothing_playing_plays_as_itself`.

### Dock (session/dock.rs)

State: `items{id, pinned}`, `menu`, `tray` (submenu path), `moving`, `unsaved`.

| From | Event | To | Effects | Test |
|---|---|---|---|---|
| — | settle | unpinned items not running dropped, new running ones appended | — | dock `running_entries_join_the_dock…` |
| closed | tap on an entry not running | — | queued Play | same |
| closed | tap, running, all windows down | — | queued Show, which shows them on the bottom screen | running `show_of_an_entry_whose_windows_are_all_below_…` |
| closed | tap, running | — | queued Show | dock tests |
| closed | long press | menu open | Battery watched (sync) | dock tests |
| menu | a choice | closed | OpenAnother, Autostart, Suspend, Quit, ForceKill queued; CloseWindow; Pin with `Save(Dock)`; Move starts moving | dock `the_menu_opens_another_…`, `the_menus_autostart_and_suspend` |
| menu | TrayMenu, a submenu, Back | tray path pushed / popped; Back at the top goes to the entry's menu | Tray Click on a leaf | tray test; dock `back_at_the_top_of_the_tray_menu_goes_to_the_entrys_menu` |
| menu | its entry leaves the dock | closed, tray path cleared | — | dock `the_menu_and_the_move_end_with_their_entry` |
| moving | Step | reordered, clamped | `Save(Dock)` if moved | dock `move_mode_reorders_…`, `move_mode_steps_left_and_by_rows` |
| moving | Done | closed | — | same |
| moving | long press | move ended, menu open | Battery watched (sync) | dock `a_long_press_while_moving_ends_the_move` |
| any | tab left | menu, tray path and move closed | — | dock `back_at_the_top_of_the_tray_menu_goes_to_the_entrys_menu` |
| — | Library read or start (with the library read) | entries gone from the library and not running dropped; the menu or move of one ends | `Save(Dock)` | dock `pins_of_entries_gone_…`, `the_menu_and_the_move_end_with_their_entry`, `pins_wait_for_the_library_before_any_is_dropped` |
| — | settle, a built-in running and not on the dock | the Library put in pinned, first (so a move of it is saved with the pins); the Device view and Help appended while they run | — | dock `the_librarys_tile_is_always_there`; help `help_is_pinned_and_unpinned_like_any_entry_and_closes` |
| — | the Library's Pin, Unpin or Quit | nothing: it has no Pin or Unpin in its menu or details, and its Quit does nothing; the Device view's Close (or Quit) closes it | — | same; setup `the_device_view_runs_on_the_dock_until_it_is_closed` |

## Second screen (bottom/)

### Tabs, keyboard and editor

| Transition | Test |
|---|---|
| the bar's buttons in `Tab::ALL`'s order, the Dock's first; at the first start (nothing to resume) the Dock is open | `the_dock_is_first_in_the_bar_and_open_at_the_first_start` |
| `ChooseTab(U)` or a tab tap, U new → tab U, `raised_from` cleared; `left_tab` closes the dock menu, releases levels, resets the time page | `the_touchpad_tab_always_points`, wifi `the_wifi_tab_watches_while_open` |
| the same tab again → nothing saved | resume `choosing_the_tab_in_front_saves_nothing` |
| `TextInput(true)`, no editor on the tab → Keyboard, `raised_from` = the tab | `a_text_field_brings_up_the_keyboard_and_back` and siblings |
| `TextInput(true)` with Keyboard shown or an editor on the tab → nothing | settings `a_text_field_doesnt_take_the_screen_…` |
| `TextInput(false)` with `raised_from` → back to it | same |
| `TextInput(false)` with an editor open on Keyboard → nothing, `raised_from` kept | `a_text_field_done_leaves_an_editor_on_the_keyboard_open` |
| `EditOnKeyboard(e)` → editor opened, raised from the tab | device `the_password_is_typed_below_…`, `renaming_types_on_the_keyboard_and_goes_back` |
| `EditOnKeyboard(e)` with an editor on Keyboard → refused, KeyboardBusy notice | `a_second_editor_for_the_keyboard_is_refused_and_what_is_typed_stays` |
| an editor on Keyboard saved or cancelled → back from the keyboard, unless another took its place (the new password after the current one) | renaming test (Save); device `the_password_editor_goes_back_where_it_came_from`; file name Cancel: `a_text_field_done_leaves_an_editor_on_the_keyboard_open`, files `a_new_folder_is_named_on_the_keyboard` |
| Pointing contacts → pointing, `Touchpad` effect; idle → off | `it_points_until_idle_…` |
| pointing (always in the touchpad tab) with the second screen on → the pointer shows (`State::shows_pointer`); idle, another tab or the second screen off → not | `the_pointer_shows_while_the_second_screen_points_and_is_on` |
| a finger below the bar that would tap and moves past `POINT_START` (on nothing, `BLANK_POINT_START`) points, after what moves by itself: a slider takes sideways motion, a list that scrolls (more rows than fit) up and down; a list whose rows fit takes none, and the space around and below its rows is nothing (the Volume tab's Apps) | ui `on_a_list_up_and_down_scrolls_and_only_sideways_points`, `on_nothing_a_finger_points_as_soon_as_it_moves`; views `below_a_lists_last_row_a_finger_points_at_once`, `only_a_list_that_scrolls_takes_up_and_down` |
| `Reading::Screens` with the second screen's pixels and millimetres → `SizeTouchpad(layout)`, again only when it changes; without millimetres → `SizeTouchpad(None)` | `the_touchpad_is_sized_when_the_screens_are_known` |

Editor: one per tab; Char appends, Backspace pops, Enter saves, Esc cancels, Ctrl+V and Paste insert the
clipboard as one line. Tests: `typing_editing_and_finishing`, `a_password_being_typed_stays_out_of_logs`,
`the_editor_pastes_…`, `an_editor_stays_with_its_tab`.

On-screen keyboard modifiers (`Latch{armed, held, used}` and caps): Down holds, Up releases (arming only
if unused), a tap toggles armed, a long press does nothing, a stroke clears armed latches. Tests:
`a_held_shift_acts_while_held`, `a_tapped_shift_arms_one_key`, `a_long_press_alone_neither_arms_nor_locks`,
`modifiers_combine_for_one_stroke`, caps and Fn tests. A Down without Up leaves a modifier held until its Up
(`a_modifier_down_without_its_up_stays_held`).
Modifiers armed on the capture screen go when it is left by Back or by leaving the Settings tab
(`modifiers_armed_on_the_capture_screen_go_when_its_tab_is_left`); Home doesn't leave it, since the
capture screen doesn't listen and Home acts on the top screen.

### Notice

`show(kind, now)` replaces any notice; a tick after 2 s removes it. Tests: `keys_step_the_levels_and_show_
them_for_a_moment`, `a_screenshot_is_asked_for_…`, `a_window_moved_down_…`; BottomRule(false):
`a_window_moved_up_says_its_rule_is_forgotten`; WithoutSettings: `a_steam_game_started_without_its_settings_says_so`; Account: device `an_account_change_says_how_it_went`; Controller: `a_new_controller_joins_player_1_with_a_notice_and_is_remembered`; NotSaved (library.json
or a store file that couldn't be written, from the rescan and store threads): `a_file_not_saved_is_said`,
system `a_write_that_fails_is_told`. The gyro's "hold still" notice stays until the calibration answers, at most 30 s:
`the_gyros_hold_still_shows_until_it_answers_at_most_30_s`. A notice is drawn on one line within the
screen, a longer one cut keeping its start (views `a_long_notice_is_cut_to_the_screen`, snapshot
`notice-long.png`).

### View, power and dim (bottom/screen.rs, session/below.rs)

State: `screen{off, idle_off}`, `used_at`, `dimmed`, `woken`; the window moved down is shown in its own
tab, `Tab::Windows` (the bar's rightmost button), with `before_windows` the tab it was opened from and
`left` a tab left as a window moved down, settled after the window rules as any tab left (`left_tab`).
Which window is below, the rules that send windows there (`window_rules`) and the windows they sent
(`sent_down`) are the session's (session/below.rs): a move down, by hand or by a rule, tells the
bottom screen to open the windows' tab and turn on (`Bottom::show_below`).

| Transition | Test |
|---|---|
| Home + right stick press: to the windows' tab, or from it back to the tab it was opened from; with nothing moved down the tab says how to move a window there | `a_window_moved_down_is_shown_there_and_remembered`, `the_windows_tab_with_nothing_below_shows_no_window` |
| a window moved down (by hand or by its rule), from any tab: the windows' tab opens, the screen turns on | `moving_a_window_down_from_another_tab_opens_the_windows_tab_with_the_screen_on` |
| the windows' tab button: lit while open, standing out while the front program's window is below another tab, dim with nothing below | `the_windows_tab_shows_the_window_below_and_marks_one_hidden_by_another_tab` |
| WindowDown: the selected top window moves down without needing keyboard focus; the old bottom window returns to its group, the screen shows it, a rule is added (notice, `Save(WindowRules)`). With a dialog in front, the rule and the record are the stack's root's | same; `a_programs_only_window_is_remembered_by_its_app_id_alone`; `window_down_with_no_window_in_front_does_nothing`; windows `a_stack_moved_down_with_its_dialog_in_front_is_ruled_by_its_root` |
| WindowUp: the window below goes back, its rule is forgotten | same; `moving_another_window_down_swaps_the_single_bottom_slot` |
| settle: a window matching a rule moves down once, after the windows are followed (a found program's window too, in the event that found it); the tab it leaves is settled in the same event | `a_rule_sends_the_window_down_when_its_program_opens_it_again`; tests `a_found_programs_window_goes_down_by_its_rule_as_it_is_found`, `the_tab_a_rule_leaves_is_settled_in_the_same_event` |
| the window below displaced by another (Return): back behind in its group, and if its stack had the keyboard, the keyboard goes to the window in front, or to ClamShell's UI with the Library in front | windows `a_window_displaced_from_below_gives_up_the_keyboard` |
| dock tap or BottomWindows → windows shown (the windows' tab), the screen turned on if it was off by hand | running `show_of_an_entry_whose_windows_are_all_below_shows_them_there` |
| Home+Start: wake if off by itself (dark for a game too, which sets `woken` as a tap does), else toggle off | `the_bottom_screen_turns_off_and_on`, `home_start_brings_back_…`, `…off_by_hand_and_by_itself_at_once`, `home_start_wakes_a_screen_dark_for_a_game` |
| settle: off by itself when not refreshing, no windows shown, no editor, and dark in a game (the tile's "Dark in game", until tapped) or untouched for the `ScreenOff` setting's time (the screens go off after as long without input; never with 0), on the charger too | `untouched_the_bottom_screen_goes_off_…`, `on_the_charger_too_it_goes_off_untouched_unless_screens_never_go_off`, `dark_for_a_game_it_goes_off_…`; `a_refresh_calibration_or_an_editor_keeps_it_on` |
| the screens back from idle Off to Awake (any input): a use, so a bottom screen that went off untouched with them comes back with them | `untouched_it_goes_off_with_the_screens_and_comes_back_with_them` |
| Resumed (the device woken from sleep): a use, as a touch is, so a screen off or dimmed by itself is lit again; one off by hand, or dark for a game, stays so | `waking_the_device_brings_back_the_bottom_screen_off_by_itself` |
| settle: dimmed after the `DimAfter` setting's time untouched (1 min by default; the time the screens dim without input; never with 0), unless windows are shown; other input (the pad, keys, the top screen) or an app keeping the screen on doesn't keep it lit | `the_bottom_screen_dims_untouched_and_lights_when_used`; idle `pad_input_keeps_the_top_lit_but_lets_the_bottom_dim`, `an_app_keeping_the_screen_on_keeps_the_top_lit` |
| dimmed is by its backlight alone (`Brightness{bottom}`, a third of the level as idle's dim), never drawn: put down, both backlights at the dim level; the pad in use, the bottom one dimmed and the top not; a touch, its backlight back at once | `the_bottom_screen_dims_alone_by_its_backlight`; views `the_bottom_screen_is_never_drawn_dimmed`; system `the_bottom_backlight_has_its_own_level_and_minimum` |
| dark (`bottom_dark`): for a game set to darken it, until woken, and never while a window is shown there; while dark, or off, or showing a window, the tab's readings aren't watched | `the_dark_second_screen_watches_nothing_and_a_window_there_keeps_it_lit` |
| Wake tap sets `woken`; a game starting resets it | `dark_for_a_game_…`, `a_game_can_start_the_pad_mouse_…`, `a_game_starting_lets_a_woken_screen_go_dark_again`; touch or pad focus don't wake a dark screen (kept by decision, S16 in the history notes) |

The placement history keeps, for each live window, the exact rule that moved it down, beside the record
that automatic placement has considered it; a sibling skipped as the rule was made has none. A title or
app id change and a displacement keep it, so a displaced window moved down again uses that rule while it
is saved; if another window forgot a shared rule, a move by hand remembers the facts again. Up removes
its own rule and saves the rest, siblings' rules intact; a repeated return does nothing; a window closed
drops its history. Tests: bottom/screen `returning_an_automatically_placed_window_forgets_the_rule_after_identity_changes`
and its neighbours (manual and automatic returns, the saved lists); session/windows
`a_backend_batch_keeps_replacement_history_until_all_changes_are_applied`; the randomized test's title
and identity changes, with live ids distinct throughout (invariant 4).

## Idle and sleep (idle.rs)

State: `stage: Awake < Dimmed < Off < Asleep`, compositor activity, `last_input`, `woke_at`,
`sleep_not_before`, `turned_off` (when the Screens off button was pressed, until input), `waking` (the
latest press came down while presses are swallowed), `lid_closed_at` (since when the lid's switch reads
closed, or since a wake with it closed). The stage is recomputed every settle from the time idle and the policy. Dimmed
comes after the global `DimAfter` setting's time without input of any kind (15 s to 10 min, 1 min by
default, or never), whatever the screen-off time (with "never" too; with screens off sooner than the
dim they go off without dimming first); Off and Asleep after the settings' times.

The sleep time is one of two global settings, by the power source: `SleepOnBattery` while the status
reads discharging (15 min by default), `SleepOnCharger` otherwise (30 min by default), which includes
the charger holding the charge at its limit and a machine with no battery. Both are 5, 15, 30, 60 min
or never. `Policy::of` reads the status's `discharging` at every settle, so a status reading that plugs
or unplugs the charger applies the other time at once, counted from the same last input: unplugged
past the battery's time, the device sleeps with that reading. The screens-off and dim times and
`LidSleep` are one each. The Power tab shows both as tiles beside the charge limit's (the settings
grid's tile: the moon, the time as its caption, "On battery" and "On charger" as its corner note, and a
tap steps the choices; snapshots and focus `power.png`).

Dimmed lowers the backlights to a third (both screens, by their shares). The bottom screen's own dim
(bottom/screen.rs) lowers its backlight alone to the same third, so the two dimmed screens match; it
follows its own touches after the same 60 s, and a touch is input too, so with no input both dim at once; the randomized test holds that the stage is
never Dimmed with the bottom screen lit, unless it shows windows (invariant 8), and slides the setting.

`DimAfter` and `ScreenOff` ("Screens off after", 1, 2, 5, 10 min or never) are slider rows on the
brightness tab (`widgets::slider_row`, below the brightness level; snapshots `brightness.png`,
`brightness-dim.png`), and on no tile. Dim after is drawn dim when the screens go off no later than they
would dim (`State::dims_before_off`), since then they go off without dimming. A key pressed
(`HardwareKey`) is input too. A global-only setting's slider has no Default stop: its stops are its
values, written to All as it slides and saved when let go (`Save(Settings)`).

The Screens off button (`Id::ScreensOff`, a row below those two; a tap or the pad's A) turns both screens
off at once, as if the time had run out: the stage is Off whatever the times and the compositor say, and
the bottom screen is off with it however recently it was touched (`State::bottom_off`). Input on the
devices or to ClamShell (a press, a key, the pad on the screens) more than 1 s after the press brings
both back; within that second it is the press itself, or the input thread's report of it. The
compositor's reports don't, so an app keeping the screen on keeps the device awake with the screens off.
Asleep comes (sleep time − `ScreenOff`) after the press, as long after as when the screens go off by
themselves, unless the compositor is busy (input or an inhibitor).

The lid is ClamShell's: logind ignores it (thor-system's `HandleLidSwitch=ignore`). The input watch
sends `Lid(closed)` when it first reads the switch and as it changes (system input/watch.rs, in the
device's session). While it reads closed the stage is at least Off, whatever the settings, the
compositor (a game keeping the screen on is turned off with the lid) and the Screens off button say,
so `Outputs{top: false}` turns both screens off and ClamShell stops drawing. Input while it is closed
doesn't count, since the lid covers the controls and both screens: it doesn't bring the screens back
and doesn't move `last_input`. The power key does nothing while it is closed (The power key, below).
Opening it is input: the screens come back at once. This takes the switch to read open with the device
lying fully open (flat), as a check on the device found (2026-11-12).

The global `LidSleep` setting ("Sleep when lid closed", `LidClosed::Sleep` by default, or `ScreensOff`)
is a switch row on the brightness tab below the Screens off button (`widgets::switch_row`,
`SettingsId::Switch(LidSleep)`; a tap or long press flips it and saves the settings; snapshot and focus
`brightness.png`). On, Asleep comes `LID_SLEEP_AFTER` (60 s) after the closing, or after a wake with the
lid still closed (`Resumed` moves `lid_closed_at` to then), where the device may sleep; the compositor
doesn't hold it off, and the busy check (`Busy`) postpones it as it does idle's own sleep. Off, the
device sleeps only by idle's own times, as with the lid open: the sleep time from the last input
before the closing, held off by the compositor's input or an inhibitor, logged as idle's own sleep. So
the device can be carried closed while it works. Closed, the power key's wakeup is off too
(`power/lid.rs`), which matters while asleep.

    any --Lid(true), not already closed--> off at least (lid_closed_at = now) [Outputs{top: false}; info "idle: screens off, the lid closed", once, unless the screens were already off]
    off (lid closed) --input on the devices or to ClamShell, KeptAwake, CompositorInput, the power key--> off (nothing counted)
    any --Lid(false), it was closed--> lid_closed_at none; input (the screens come back) [Outputs{top: true}]
    off (lid closed) --LID_SLEEP_AFTER since lid_closed_at, LidSleep on, may sleep, not before sleep_not_before--> asleep [Sleep; info "idle: sleep, N s with the lid closed"]
    off (lid closed) --Sleep since the last input before the closing, LidSleep off, the compositor not busy, may sleep--> asleep [Sleep; info idle's own reason]
    asleep --Resumed, lid still closed--> off (lid_closed_at = now); asleep again LID_SLEEP_AFTER later with LidSleep on

    awake --ScreensOff activated at t--> off (turned_off = t) [Outputs{top: false, bottom: false}]
    off (turned_off) --device or own input after t + 1 s, Resumed--> awake [Outputs{top: true, bottom: true}]
    off (turned_off) --CompositorInput, or input within t + 1 s--> off
    off (turned_off) --t + sleep time − ScreenOff, the compositor not busy, may sleep--> asleep [Sleep]

A press that comes down on dark screens or within 1 s of their waking (`PointerEvent::Down` sets
`waking`) is the wake-up until the next press comes down: its tap, long press, level set
(`LevelEvent::Set`) and slide start (`Slide::Start`) are swallowed, however long it stays down. The UI
asks `State::press_wakes` as a finger or the mouse comes down and makes such a press inert until it
lifts (`Input::wake`): it presses nothing (`Down(Blank)`), and doesn't point, drag a list or arm a
timer, so the tab isn't faded for pointing after a waking touch.

| Transition | Test |
|---|---|
| put down after a bottom touch: both screens dim at the same moment; then pad input lights the top screen at once (brightness back) and leaves the bottom dimmed until touched | `put_down_after_a_bottom_touch_both_screens_dim_at_once` |
| an inhibitor (CompositorInput) keeps the stage Awake with no input; once quiet, Dimmed a minute after the last input | `an_app_keeping_the_screen_on_keeps_the_top_lit` |
| `DimAfter` slid: both dims (Dimmed, and the bottom's untouched dim) follow the new time; never dims neither, the screens still go off | `the_dim_time_moves_both_dims` |
| Awake → Dimmed → Off → Asleep by time; effects through sync: dim brightness, `Outputs{top: false}`, the controllers slowed (`PadIdle(true)`, see "The controllers' rate while the screens are off"), status watch off, `Sleep` (after `Outputs`) | `the_state_dims_turns_the_screens_off_and_back_and_sleeps_only_when_allowed`; tests `the_screens_go_off_before_the_device_sleeps` |
| any input, KeptAwake while awake (one after the dim is ignored), Resumed or a running refresh → Awake: undim, `Outputs{top: true}` | same; `off_by_itself_before_the_screens_go_off_…`, `a_running_refresh_calibration_keeps_idle_awake`, `a_late_kept_awake_leaves_the_screens_dimmed` |
| `ScreenOff` slid on the brightness tab; with the dim no sooner, Off comes without Dimmed and `dims_before_off` is false; a HardwareKey is input | `the_screens_off_time_is_slid_and_a_dim_after_it_never_comes` |
| BottomTouched is input, at the touch (the input thread reports at most every few seconds) | `a_bottom_touch_is_input` |
| Resumed at State level (stage, and Apply resent) | tests `back_from_sleep_applies_the_settings_again_and_wakes_the_screens` |
| a press on dark screens, or within 1 s of waking, is swallowed | idle `a_press_on_dark_screens_only_wakes_them`, `a_tap_on_dark_screens_wakes_them_and_does_nothing_else` |
| a press that came down then sets no level and starts no slide until the next press comes down | idle `the_press_that_wakes_the_screens_sets_nothing`; views `the_screens_off_button_is_pressed_with_a_and_the_waking_touch_sets_nothing` (a touch through the UI) |
| a press that came down then is inert in the UI until it lifts: no pointing, drag, hold or tap | ui `the_waking_press_does_nothing_until_it_lifts`; views `the_screens_off_button_is_pressed_with_a_and_the_waking_touch_sets_nothing` (a waking finger on nothing that moves doesn't point; once on, it does) |
| ScreensOff → Off and both screens off; input within 1 s of it kept off; device input, a key after that → Awake, both on | `the_screens_off_button_turns_both_screens_off_until_input` |
| after ScreensOff, Asleep at sleep time − `ScreenOff`; CompositorInput keeps it Off without sleeping, until quiet | `after_the_screens_off_button_sleep_comes_as_after_the_screens_off_time` |
| entering Asleep logs at info why: the seconds without input or since the Screens off button, the screens-off and sleep times, and the compositor's report | `the_state_dims_turns_the_screens_off_and_back_and_sleeps_only_when_allowed`, `after_the_screens_off_button_sleep_comes_as_after_the_screens_off_time` |
| the pad reaches the button below the screens-off time and A presses it | views `the_screens_off_button_is_pressed_with_a_and_the_waking_touch_sets_nothing`; focus `brightness.png` |
| Busy → sleep postponed 5 min | `a_busy_machine_sleeps_later` |
| lid closed: Off at once with `LidSleep` on and off, with CompositorInput and where it may not sleep; device input, own input and KeptAwake while closed keep it Off | `closing_the_lid_turns_the_screens_off_at_once_and_input_keeps_them_off` |
| `LidSleep` on: Asleep 60 s after the closing; not where it may not sleep; input, a second `Lid(true)` and CompositorInput don't move it; after Resumed Off, and 60 s again | `with_lid_sleep_on_it_sleeps_a_minute_after_the_closing` |
| lid opened: input, Awake at once, and no lid sleep; open when first read is not input; ends the Screens off button's off | `opening_the_lid_is_input_and_brings_the_screens_back` |
| the sleep time: `SleepOnBattery` while discharging, else `SleepOnCharger`; 15 and 30 min by default; 0 is none; one screens-off time | `the_sleep_time_is_the_power_sources` |
| through the state: unplugged past the battery's time, `Sleep` with that status reading; plugged in before it, `Sleep` at the charger's time from the same input; no status reading counts as the charger | `plugging_or_unplugging_the_charger_moves_the_sleep_to_the_sources_time` |
| `LidSleep` off: no lid sleep; Asleep at the sleep time from the input before the closing, not with no sleep time or where it may not sleep, not with the compositor busy; opened → Awake | `with_lid_sleep_off_sleep_keeps_idles_own_time` |
| through the state, `LidSleep` on: `Outputs{top: false}` at the closing, logged once at info; input doesn't light them; `Sleep` 60 s after, logged; Busy postpones it by the retry time | `the_lid_through_the_state_turns_the_screens_off_then_sleeps` |
| through the state, `LidSleep` off: `Outputs{top: false}` at the closing, no `Sleep`, logged at info; `Lid(false)` → `Outputs{top: true, bottom: true}`; closed again, off at once, and `Sleep` at the sleep time from the input before the closing, logged as idle's own | `with_lid_sleep_off_the_state_turns_the_screens_off_and_opening_brings_them_back` |
| the switch: on by default; a tap and a long press flip it, `Save(Settings)` | `the_lid_switch_flips_sleep_when_lid_closed_and_saves`; the randomized test taps it |
| the switch row below Screens off now, the pad reaches it | snapshot and focus `brightness.png` |
| system: the watch sends `Lid` when it first reads the switch, on each `SW_LID` event and after `SYN_DROPPED`, in the device's session only, and logs it at info | on the device: the journal ("lid closed: screens off", "lid open"); lying fully open, the screens stay on |
| compositor input/quiet; watching off | `the_compositor_holds_idle_off_…`, `with_the_devices_no_longer_read_nothing_goes_idle` |
| AskAwake 10 s before dimming (or the screens going off, if sooner or never dimming), once, with the shown app's command | `an_app_shown_that_keeps_the_screen_on_…`, `without_a_dim_first_the_runner_is_asked_before_the_screens_go_off` |
| first tick, wall-clock jumps | `what_is_heard_before_the_clock_is_known_…`, `a_step_of_the_wall_clock_…` |
| a suspend that fails without Busy leaves the stage Asleep with screens off until input | `a_suspend_that_failed_waits_for_input` |
| the system's sleep thread (`power/sleep.rs`) holds logind's delay lock; PrepareForSleep(true) while held → `pad::Command::Sleep` (the gyro's stream closed if it was open, waited for at most 1 s), the lock released; PrepareForSleep(false), the clocks saying it slept, or 10 s released without sleeping → `pad::Command::Woke`, the lock taken again. A batch of signals is taken in its order: released once, a sleep given up at once (true, false) a wake, a sleep again before the lock was taken (false, true) still released | system `prepare_for_sleep_signals_are_taken_in_their_order`; the lock and the pad's part: VM `gyro_sleep` |

### Sleep, Restart and Shut down (power.rs; system power/sleep.rs)

State: `PowerStage`: `Ready`, `Confirming{act, until}`, `Closing{act, until}`, `Asked(act)`. The Power
tab's three buttons and the Tools' entries of the same names (`Tool::Power`, which `Session::launch`
hands back as `Instead::Power`) go through one rule, `State::on_power`, so a first press on either is
confirmed by a second on either. Both show `act_label` (views/power.rs).

| Transition | Test |
|---|---|
| Ready/Confirming --Sleep--> Ready [`Power(Sleep)`]: suspends at once through logind, suspend-then-hibernate where it can, without idle's busy check | `sleep_suspends_at_once`, `sleep_drops_a_confirmation_waiting` |
| Ready --Restart/Shut down--> Confirming{act, now + 4 s}; the button reads "Tap again to restart"/"…shut down" | `restart_and_shut_down_need_a_second_tap`; snapshot `power-confirm.png` |
| Confirming --a tick at or past `until`--> Ready (worked out from the clock, `Power::stage`); a press then is a first press | `the_confirmation_goes_back_by_itself` |
| Confirming(a) --the other one--> Confirming(b); --the tab left--> Ready | `the_other_button_or_leaving_the_tab_starts_over` |
| Confirming(a) --a again--> Closing{a, now + 15 s} [each running entry but the built-ins queued `Entry(id, Quit)`, as the dock's Quit; windows of no program `Close`] | `programs_close_before_the_power_goes_off` |
| Closing --settle, after `follow_quitting`: no program or window of no program left--> Asked [`Power(act)`]; the quits' effects come first, so games are asked to close (and can save) before logind is | `programs_close_before_the_power_goes_off` (the order pinned) |
| Closing --`until` reached with some left--> Asked [`Power(act)`], notice "N programs didn't close; restarting", warn logged with their ids | `a_program_that_doesnt_close_is_said_and_doesnt_hold_it_up` |
| Closing/Asked --any press--> nothing | `programs_close_before_the_power_goes_off` |
| Asked/Ready --`PowerFailed(act, why)`--> Ready, notice "Not restarted: why" | `a_refusal_is_said_and_the_tab_is_ready_again` |
| not the device's session: Sleep, or Closing done → no `Power` effect, notice "Only in the device's own session", Ready (the programs were still closed) | `outside_the_devices_session_nothing_is_asked_of_logind` |
| Tools' Sleep/Restart/Shut down → the same rule and confirmation | `the_tools_entries_go_the_same_way` |
| a Sleep asked logs at info what asked it: the Power tab, the Tools' entry or the power key | `sleep_suspends_at_once`, `the_tools_entries_go_the_same_way`; the power key's `each_release_is_logged_with_why` |
| system: `Power(act)` → logind's `SuspendThenHibernate` (where `CanSuspendThenHibernate` says yes) or `Suspend`, `Reboot`, `PowerOff`, not interactive, on a thread of its own; an error → `PowerFailed` | system `each_act_is_its_logind_method`; the calls themselves on the device (there is no fake logind bus): polkit allows them to the active local session's user by systemd's defaults (`allow_active`, `-multiple-sessions` too), which thor-system's rules leave alone |

### The power key (power_key.rs; system power/key.rs, input/watch.rs)

State: `down` (when the press now down came down, the idle stage then and the Screens off button's
`turned_off`), `acted_at` (the last release acted on), `resumed_at` (the last wake). Dark is the idle
stage Off or later, or `turned_off`. With the screens on (Awake or Dimmed), a press
sleeps through the Power tab's Sleep (`State::on_power`); with them dark it only wakes them, never
sleeps. It is acted on at the release, by the screens at the press: the press is input, so they may be
lit again by then. Every release logs at info what it did, its hold, and the stage at its
press. With the lid closed the key does nothing, not even light the screens (they stay off with the lid),
and a press down at the closing is forgotten; holding it 5 s still powers off (the system's side).

    any --Pressed or Released, the lid closed--> idle [a release: info "nothing: the lid is closed"]
    idle --Pressed--> down (now, dark) [input: dark screens lit through idle]
    down --Pressed within 2 s (the key on another device)--> down, the first press's dark kept
    down --Released, within 3 s of Resumed, or held 1 s or longer--> idle
    down --Released within 2 s of a release acted on--> idle
    down (lit) --Released--> idle (acted_at = now) [Power(Sleep), or outside the device's session the notice]
    down (dark) --Released--> idle (acted_at = now)
    idle --Released (its press not seen)--> idle
    down --Pressed 2 s or more after it (its release missed)--> down (now, dark)

The system's side: in the device's own session, while the input watch reads the profile's power key
device (`Controls::power_key`, a device with `KEY_POWER` whose name has it: `pmic_pwrkey` on the Thor),
it holds logind's `handle-power-key` block lock, so logind leaves the key alone; it ends with ClamShell,
and logind handles the key again per logind.conf (`HandlePowerKey=sleep`). A failure to take it is
logged and tried again every 30 s; meanwhile logind has the key, and presses aren't sent. The lock takes
logind's long press too (logind-button.c checks the same lock for it), so the watch does what
`HandlePowerKeyLongPress=poweroff` would: held for logind's long press time, 5 s, and found still down
on the device, it asks logind to `PowerOff` (a refusal is `PowerFailed(ShutDown)`, said in a notice);
that hold's release is a hold to the state, which does nothing. A wake is noticed from the clocks by
whichever of the clock thread and the input watch asks first (`time::wake::noticed`); the watch asks
before sending presses, so the press that woke the device comes after its `Resumed`. The lid is
ClamShell's (Idle and sleep: logind ignores it); closed, it also turns the key's wakeup off (`power/lid.rs`),
so asleep with the lid closed the key doesn't wake the device: opening the lid does. Closing the lid on a
sleeping device wakes it too (the switch's interrupt fires both ways), and that wake lost the closing,
lighting the screens inside. So the watch also reads the switch every pass and at least every 5 s
(`LID_READ_EVERY`), sending a change its events missed: the screens go off again, and with LidSleep on
it sleeps `LID_SLEEP_AFTER` later.

| Transition | Test |
|---|---|
| lit (Awake or Dimmed): Pressed → nothing; Released → `Power(Sleep)`, once | `with_the_screens_on_a_press_sleeps_at_its_release` |
| Off by idle: Pressed → `Outputs{top: true, bottom: true}`, Awake; Released → nothing; the next press sleeps | `with_the_screens_off_by_idle_a_press_only_wakes_them` |
| turned off by the Screens off button: a press lights both and doesn't sleep | `with_the_screens_turned_off_a_press_only_wakes_them` |
| within 3 s of Resumed a release does nothing; at 3 s it sleeps | `within_three_seconds_of_a_wake_a_press_does_nothing` |
| two releases within 2 s, in turn or both down then both up: one `Power(Sleep)` | `two_releases_within_two_seconds_count_once` |
| dark: the second device's press after the first lit the screens keeps dark; neither release sleeps | `the_second_devices_press_keeps_the_first_ones_dark_screens` |
| held 1 s or 5 s (the long press): no sleep, and not counted as acted on | `a_hold_is_not_a_press` |
| a release without its press; a press whose release was missed replaced by the next | `a_release_without_its_press_does_nothing` |
| outside the device's session: no `Power`, the notice | `outside_the_devices_session_nothing_sleeps` |
| each release logs at info its hold, the stage at its press and what it did (sleep, or nothing and why) | `each_release_is_logged_with_why` |
| lid closed: a press does nothing, the screens stay off, logged; one down before the closing does nothing; opened, a press sleeps | `with_the_lid_closed_a_press_does_nothing` |
| system: the lid's switch logged at info as it closes (the screens go off) and opens | on the device: the journal |
| system: the lock is `Inhibit("handle-power-key", "ClamShell", …, "block")`; held while the key's device is read, let go when not; a failure tried again after 30 s, a held lock not taken again | system `the_lock_is_logind_s_block_lock_on_the_power_key`, `the_lock_is_held_while_the_key_is_read_and_taken_again_after_a_failure`; the call itself on the device: `systemd-inhibit --list` shows ClamShell's `handle-power-key` lock (polkit's `inhibit-handle-power-key` is `allow_active`) |
| system: a press and its release with how long it was held; a repeat or a release without its press nothing; the long press once, at 5 s, not after a release or the key found up | system `presses_and_the_long_press`; powering off, and logind leaving short and long presses alone, on the device |
| system: a wake noticed once, by the first thread to ask | system `a_sleep_is_noticed_once`, `noticed_starts_with_no_wake` |

## The clock (state clock.rs; system time/clock.rs; ui core)

The state's two clocks (wall and monotonic, in seconds) are set by `Tick`s. The clock thread ticks at
the start of every second while the screens are on, and on every tenth second (`SPARSE_EVERY`) while
they are off, since nothing shows the time then and what is timed then (sleep, the lid's sleep, saves,
retries) is counted in minutes or tens of seconds: those come up to 10 s later with the screens off. It
is sent the bar's status watch (`Watch(Status, on)` as `Shown(on)`) and starts every second:

    every second --Shown(false)--> sparse [a tick at once]
    sparse --Shown(true)--> every second [a tick at once]
    any --the wall clock jumped against the monotonic one (a wake from sleep, the clock set; a timerfd the kernel cancels then)--> [Resumed if the clocks say it slept, a tick at once]
    any --its commands gone--> ended

Without the timerfd (warned of) a wake is noticed at the next tick. Restarted, the thread ticks every
second and is told if the screens are off (`each_restarted_reader_is_sent_its_tabs_watch`). Tests:
system `the_next_tick_is_at_the_next_whole_period`, `the_jumps_timer_waits_for_a_jump`,
`the_clock_ticks_at_once_when_told_and_sparsely_with_the_screens_off`; the wake itself on the device.

Between ticks, the UI reads the clocks as it takes each event, where the host gives it them
(`Config::clock`, the binary's `time::clock::clocks`): a second or more past the state's clock, a tick
for now is handled first, so an event is timed by the second it came in. That matters most for the press
that wakes the screens, which its grace (`WAKE_GRACE`) times. A tick older than the state's clock, sent
before one read in the UI was handled, is dropped; `Start` and ticks themselves get none before them. In
tests no clock is given and the ticks alone set it. Test: ui
`each_event_is_timed_by_the_clocks_read_as_it_is_taken`.

## Device view (setup/)

| Transition | Test |
|---|---|
| the account (`setup::account::Account`) is a fact: Unread at start, NoHelper, Failed(why) or Read{password, ssh}; a crashed read reads as Failed. Programs (launches, autostart) run only once it is NoHelper or Read with a password | `no_password_brings_setup_back_and_holds_launches`, `an_unreadable_account_keeps_setup_and_holds_programs`, `once_setup_is_done_a_failed_read_never_brings_it_back` |
| the main screen shows another of ClamShell's views (`State::top` changed) and the event didn't put the focus somewhere itself (other than on what it pressed): the focus goes to the start the new view declared (`PointerEvent::Start`, not input, the ring as it was): Setup's step's first target, the Device view's first row, the Library's selection, the edit mode's row | UI core `the_focus_starts_where_the_view_shown_says` |
| Setup (`setup::wizard`), worked out from the account, whether Setup was done (`first-start.json`) and the step reached: Read without a password → the password step, at any start; Unread or Failed before Setup is done → the password step, reading; once it is done, Unread or Failed → nothing shown (read again quietly, programs held), the window in front staying; else, before Setup is done, the step reached. Steps Password (typed twice; Next only with NoHelper), Wi-Fi (Skip or Next), Time zone (Back, Done); the step's tab is chosen below, but the bottom screen shows only the keyboard (and the editor), the bar hidden, keys only to the editor; Setup is an app shown by need (`BuiltinApp::Setup`, its definition's `needed`): put in front over any window while needed, closed when not (settle, `follow_needed`); Done → `Save(FirstStartDone)`, the default tab, Help opened in front (`EntryAct::Play`), so once |  `setup_goes_password_wifi_zone_and_done_ends_it_for_good`, `without_a_helper_the_password_step_is_passed`, `an_unreadable_account_keeps_setup_and_holds_programs`, `once_setup_is_done_a_failed_read_never_brings_it_back`, `keys_without_an_editor_go_nowhere_while_setup_shows` |
| the Device entry → it runs (on the dock) and shows; Close or Quit → closed, the Library in its place if it showed | `the_device_view_runs_on_the_dock_until_it_is_closed`,  `the_device_entry_opens_it_and_close_goes_back_to_library_view` |
| Home with the view shown → the Library, the view still running; repeated Home stays on the Library | `home_goes_to_the_library_from_the_device_view` |
| unread or Failed, or the Device view or Setup in front with the screens on (their definitions' watches), while the UI is up → `Watch(Account)` on (read as it turns on); otherwise off | `the_account_is_watched_while_the_view_is_in_front` |
| Failed (without thor-account's recorded status, polkit can refuse pkexec for a while, as when ClamShell starts while the console's login is being replaced) → `Account(Read)` at a tick 2 s after the failed reading, the wait doubling with each failure in a row up to 60 s, as the watch stays on; a read asked and not answered is asked again 60 s on; any other reading ends it, and launches run once it reads with a password | `a_failed_read_is_read_again_with_growing_waits_and_launches_follow`; invariant 13 |
| Wifi / Zone rows → their tab, its watch | `the_wifi_and_zone_rows_open_their_tabs` |
| Password → editor for the current, the new, then the new again → `Account(Password)`; the two differing → `AccountChanged(Err)` | `the_password_is_typed_below_the_current_one_first` |
| Password or Ssh unavailable (no helper, or ssh without a password): the row is drawn dimmed, still tapped and focused, and the tap does nothing; so is the time tab's "Set automatically" without timedated | `the_password_is_typed_below_the_current_one_first` (the tap off the device), views `unavailable_rows_are_still_focusable` |
| the system's account read: no helper → NoHelper; thor-account's recorded status (`/run/thor-account`) there → it, the helper not run (no polkit); not there or unreadable → logged (warn), then `thor-account status` through pkexec, its failure Failed (logged) | system `the_account_is_read_from_the_recorded_status_or_else_through_the_helper` |
| the system's account thread carries out `Account` commands in the order sent, a change followed by its read; a panic answers `AccountChanged(Err)` and a Failed reading | system `the_account_is_read_and_changed_in_the_order_asked`, `a_change_that_panics_is_answered_as_failed` |
| Ssh with a password → `Account(Ssh)`; further taps do nothing until AccountChanged, at most 30 s | `remote_login_needs_a_password`, `remote_login_waits_for_its_answer_before_another_tap`, `remote_login_is_asked_again_after_30_s_without_an_answer` |
| the account through the device's own helper: read from its recorded status, changed through pkexec from ClamShell's user service, thor-system's polkit rule and `thor-account` (the first password from Setup, launches held until then and running after, Remote login off and on, each recorded), on the packaged system; the status recorded at boot by thor-account.service, root's and readable by all, and read at ClamShell's start without pkexec (`session_units`) | the VM's `account` check (`tools/vm/vm-checks.py`); the helper's rules alone: `Account` in `tools/tests/package-recovery.py` |
| thor-account's status (as `thor-account status` says it) recorded in `/run/thor-account`, root's, readable by all, written beside it and renamed over it: by `thor-account record` from thor-account.service at boot, before the user's sessions, for `thor`; and by thor-account after each password or ssh request, done or refused; one that can't be written is removed (so not read stale) and said on stderr. A change made otherwise (passwd, systemctl) shows from the next boot or `record` | `Account` in `tools/tests/package-recovery.py`: `test_record_at_boot_writes_the_status_readable_by_all`, `test_each_change_records_the_status_again_by_renaming_over_it`, `test_a_status_that_cant_be_recorded_removes_the_file_and_says_so`, `test_record_through_pkexec_needs_a_caller_and_status_without_one_fails`; the unit enabled: `SystemInstall` |
| Calibration (the sticks and triggers) → `CalibrateController`; progress; done saves or fails; further taps do nothing until done, or 30 s without progress | `a_calibration_shows_its_progress_and_keeps_its_result`, `the_calibration_waits_for_its_end_before_another_tap`, `the_calibration_is_asked_again_after_30_s_without_word` |
| Gyro → notice + `CalibrateGyro`; result notice; without one the notice goes after 30 s. The pad thread opens a closed gyro for the calibration and closes it after (see "The gyro's stream"), and always answers: `GyroCalibrated(false)` at once with no gyro, and 3 s after the request when the gyro sent too few samples to end it (a sensor hub not up yet) | `the_gyros_hold_still_shows_until_it_answers_at_most_30_s`; system `a_gyro_calibration_without_a_gyro_is_answered`, `a_calibration_without_samples_fails_in_time` |
| Players and controllers (`device_view::controllers`): a count of players, 1 to 8 (1 at first), and every controller the pad thread takes, remembered by its key with its name and player, in the order first seen; both saved (`Save(Controllers)`). `--Controller(Connected{key, name})-->` unknown: listed as player 1, connected, notice (`Controller(name, 1)`), saved; known: connected (a new name saved). `--Disconnected(key)-->` listed, not connected (shown dimmed, never dropped). The count's row (tap, or `StepCount(±1)` from the pad's left and right) steps it round 1..8, and the controllers of players gone go to player 1. A controller's row (tap, or `Step(i, ±1)`) steps its player round 1..count; with one player, or a row not there, nothing. Each change → `Save(Controllers)`, `Players{count, by key}`. The pad thread is sent `Players` only on a change, and at start from the same file the state reads: a controller not among them is player 1 there as here. The Device view shows them on its right side (in place of a stick calibration while one runs): the count, then each controller with its player, a disconnected one's value dimmed, ‹› where there is another value to step to; the pad's left and right on a row step it (views `left_and_right_step_the_players_and_a_controllers_player`; snapshot `device-controllers.png`) | `a_new_controller_joins_player_1_with_a_notice_and_is_remembered`, `a_row_tapped_or_stepped_cycles_its_player_within_the_count`, `lowering_the_count_moves_controllers_of_players_gone_to_player_1`, `a_disconnected_controller_keeps_its_player_and_can_be_given_another`, `players_step_round_within_the_count`, `the_saved_form_has_no_connection` |
| Refresh → `CalibrateRefresh` once at a time, the bottom screen off (`Outputs`) while it runs; `CalibrationRate(hz)` from the tool (`clamshell ctl calibration rate HZ`) → `Refresh(hz)` while it runs, nothing otherwise; result → the bottom screen's power and the rate given back (`Outputs`, `Refresh(0)`), one turned off by hand meanwhile staying off | `the_refresh_calibration_runs_once_at_a_time_…`; tests `a_refresh_calibration_sets_the_screens_and_then_gives_them_back` |

## Help (help.rs)

Help is a built-in app (`BuiltinApp::Help`, runs while open, on the dock while it runs or pinned), placed in
the starter library.json's Apps. Its lines are worked out in the state, so the list's length is known there:
the left column from the tables the pad's input goes by (`controls::HOME`, `controls::HOME_CHORDS`,
`controls::PAD`) and, after Home's combinations, the power button (`help::POWER_BUTTON`,
`power_key::SAYS`, beside the power key's rules), the right from `bottom::touch::TOUCH` and `help::GOOD_TO_KNOW`; a `\n` in a text starts a
line of its own. A row is named by its inputs' labels (`keymap::Button::label`), the names the keymap screens
use too: Select, Start, Home, AYN and Back.

| Transition | Test |
|---|---|
| the Help entry or its dock tile → it runs (on the dock) and shows; Close or B → closed, the Library in its place | `help_is_pinned_and_unpinned_like_any_entry_and_closes`; views `on_help_the_pad_scrolls_and_b_closes` |
| a new user's dock (the home's starting `dock.json`, copied only when the home has none) has Help pinned; Unpin (its menu, or X in the Library) removes it from the dock while it isn't running, its entry staying in the Library | `help_is_pinned_and_unpinned_like_any_entry_and_closes`; system `a_new_users_dock_pins_help` |
| Setup's Done at the first start → Help in front, the Library behind it; not at a later start, Setup being done for good | setup `setup_goes_password_wifi_zone_and_done_ends_it_for_good` |
| every row of `HOME_CHORDS` and `PAD` is drawn, named by its inputs, the power button once among the buttons, and every line of every text whole at the device's size | `every_control_has_a_line`; views `help_shows_every_control_and_every_line_whole`; snapshots `help.png`, `help-end.png` |
| the two columns scroll together as `ListId::Help`: a finger on them, the wheel, or the pad's shoulders (a page) and triggers (an end); the focus is on Close, whose only move by direction is down to the second screen, so a text page has no trap | views `on_help_the_pad_scrolls_and_b_closes`; snapshot focus `help.png`; randomized test (its targets) |

## Pad route and pointer (nav/pad.rs, nav/pointer.rs)

Claimant: pad mouse, else the Library in front, else the game, whatever tab is open: nothing on the second
screen takes the pad by itself, so the Keyboard tab can stay open during a game for typing by touch. Route: Ui
for the Library; else, if switched to the second screen (Select, or Home + Select from a game), Keys on the
Keyboard tab and Ui on any other; else Game/Mouse; Listen, instead of Ui, while a keymap
screen listens. Ui whatever the rest while a dock entry is being moved or the overview of the program's
windows is open, listening included. The focus ring hides when the route leaves Ui.

| Transition | Test |
|---|---|
| front changes the claimant, the route follows; the Keyboard tab opened (by touch or a text field) leaves it | `the_pad_goes_to_library_view_or_the_program_by_what_is_in_front`, `a_text_field_brings_up_the_keyboard_and_back` |
| Keyboard tab open with a game in front: the game keeps the pad; the switch → Keys; again → Game | `the_keyboard_tab_open_leaves_the_pad_with_the_game_until_switched` |
| Keys: the D-pad's arrows, A's Enter and B's Backspace go down and up with the buttons, up no sooner than `KEY_HELD_AT_LEAST` after down (a release sooner waits for the pad thread's tick); pressed again while it waits, up first | system `a_key_goes_up_with_its_button_but_not_too_soon`, `maps_the_dpad_a_and_b` |
| Select switches to the second screen and back (Keys there on the Keyboard tab) | `select_moves_the_pad_between_…`, `select_does_nothing_with_a_builtin_in_front` |
| Home + Select sends the switch from any route, the game's included, where Select alone is the game's; the game sees neither; with the Library in front it moves the focus between the screens as Select does | system `home_with_select_switches_the_pad_from_any_route` |
| Select (from the pad or a desktop's Tab) bringing the pad to the second screen brings the focus there: where it was when Select took the pad away, else the open tab; decided by the UI core after the switch is applied | views `select_from_a_game_brings_the_focus_to_the_second_screen` |
| a claimant change keeps the switch to the second screen (a text field bringing up the keyboard under it: Keys); the Library claiming the pad clears it | `the_pad_moved_to_the_second_screen_stays_there_until_select_or_library_view` |
| pad mouse by hand, by game, kept by hand | `pad_mouse_toggles_independently_…`, `the_pad_mouse_follows_the_game_…` |
| listening, dock move, focus ring | `a_new_keymap_is_named_edited_and_mapped`, `moving_a_dock_entry_takes_the_pad_…`, `the_focus_ring_hides_when_the_pad_leaves_…` |
| a row of tabs (`widgets::tabs`: the Library's collections, the settings' levels, the edit mode's places and its Sources and Runners): the current tab has the amber line under it, or, while the pad's focus is on it, the focus ring instead. The pad comes into a row on its current tab (by direction, or by Select to a focus remembered there; a remembered tab no longer current is passed over), or on any of its tabs while none is current (the edit mode's places while Sources or Runners is open, and the other way round); left and right go along the row, past ‹ and › to the tabs hidden there, and past its ends on by direction. A tab the focus comes to is opened (`Focus`, then `Activate` of it), so the focused tab is always the current one. The Library's tabs are its list's: only the current one is reached, and its left and right are the list's (`CollectionStep`). While the edit mode's form is open the pad doesn't reach its tabs (or +): another tab would close the form unsaved | UI `a_row_of_tabs_is_come_into_on_its_current_tab`; views `the_pad_opens_the_level_tab_it_moves_to`, `the_pad_opens_the_edit_modes_tabs_it_moves_to_but_not_from_a_form`, `a_focused_tab_has_the_ring_in_place_of_the_line`; focus.txt |
| Down/Up light a target; Activate resolves the item pressed | `down_and_up_light_a_target`, `the_pressed_item_is_lit_where_it_is_now`, `a_press_acts_on_the_item_that_was_drawn`; a Down without Up leaves the press until the next Down: `a_down_without_its_up_lasts_until_the_next_down` |

### Controllers and players' pads (system/input/pad/mod.rs, merge.rs)

The pad thread takes every controller (CLAMSHELL_GAMEPAD: only that one) but Steam Input's virtual pads
(Steam's vendor id, 28de, on a virtual device in sysfs), which read the virtual pads and would feed them
back into player 1's (device `steams_virtual_pads_are_left_alone`), and keeps a virtual Xbox 360 pad
for each player up to the count (`Players`), with fixed buttons and ranges, so a pad never has to be made
again for another controller. A run (`Service::Session`) holds the controllers and a router per player;
the virtual devices outlive runs and controllers.

    no run --connect: the virtual devices made if missing (a pad per player)--> run [the controllers there taken]
    run --/dev/input changed (Look), or every 5 s without inotify or once its watch fails (`a_failed_watch_falls_back_to_timed_looks`)--> controllers not taken yet are grabbed [Controller(Connected)]; the Looks waiting are looked for once
    run --a controller's read fails (unplugged)--> it is let go: what only it held on its player's controller is released, its rumble stopped, a calibration of it ends (Calibration(Done(name, None))), the gyro goes if it was its [Controller(Disconnected) once no controller of its key is left]; then Look
    run --Players(count, by key)--> routers for players added made, then each controller to its player (released on the old, held on the new, so a moved controller's held buttons reach a new player's router: `a_controller_moved_to_a_new_player_keeps_what_it_holds`), then the routers of players gone dropped (each letting go first) and the pads to the count
    run --a player's pad can't be made (Players raised, uinput refusing)--> the pads there are stay, that player's events are dropped; it is tried again at each look (`a_pad_that_cant_be_made_leaves_the_others`)
    run --a virtual device fails to be written--> no run: the devices made again, the controllers said gone
    run --panic--> no run: pads at rest, HomeHeld(false), the controllers said gone; found again at once

Each turn of a run takes the commands waiting, then routes the input read since the last turn, ticks the
routers, feeds the calibrations of the sticks and triggers and sets the motors, and works out when the next turn is due
without input; then it waits. So a command that changes what time does or what the motors play (the
route, Rumble, a keymap, a calibration) takes effect at once, not at the next input
(`the_turn_after_a_command_works_out_the_wake_time`).

A player's controllers are merged: a button is down while any holds it, each stick, trigger and hat axis
is the one furthest from rest (the first controller on a tie), a controller's D-pad buttons are its hat;
each controller's axes are put in the virtual pad's ranges first, from its own rest and range, after its
own calibration of its sticks and triggers (below). Rumble on a player's pad goes to that player's controllers with force feedback
(player 1's only while the game has the pad; its keymap's buzz to player 1's). A controller's failed
rumble write is tried again after 1 s, and five in a row leave it without rumble until it is taken again
(`a_rumble_is_given_up_only_after_failures_in_a_row`). Programs launched are told
to ignore every controller grabbed (`SDL_GAMECONTROLLER_IGNORE_DEVICES`). A calibration is of the
controller used last.

A controller's sticks and triggers are calibrated (`device_view::calibration`, the pad thread's
`calibrate` and `calibrator`). A calibrated controller's raw values are corrected in its own range
before anything reads them: a stick axis from its centre and extremes; a trigger from its rest, with a
band of 2% of its range above it reading as released (the Thor's triggers rest at about 145 and 71 of
1552 and scatter about 11 counts after a release), to its full pull. A value past what was recorded
widens it for the session: a stick's extreme moves out, a trigger's rest down or its full pull up. An
uncalibrated controller's values are as they are (so the Thor's triggers read about 23 and 11 of 255
at rest until calibrated). A calibration withholds the sticks and triggers from the router while it runs:

    let go --everything still 1 s (each stick axis within 4% of half its range, each trigger within 4% of its range)--> turn [centres; each trigger's rest the lowest it read while still]
    turn --every stick axis turned half way to each end--> pull
    pull --each trigger the controller has pulled 80% of the way from its rest to its end (none: at once)--> release
    release --everything still 0.5 s--> done [Calibration(Done(name, Some)), kept for the controller]
    turn, pull, release: each value widens the extremes, rests and full pulls
    any --30 s from the start--> given up [Calibration(Done(name, None))]

Tests: state `a_raw_stick_value_maps_through_its_centre_and_extremes`, `a_stick_extreme_passed_widens`,
`a_trigger_reads_its_minimum_at_rest_and_its_maximum_at_a_full_pull`,
`a_trigger_that_rests_at_its_minimum_keeps_its_range`, `a_trigger_below_its_rest_or_past_its_full_pull_widens`;
calibrator `let_go_turned_around_pulled_then_let_go_calibrates`, `a_controller_without_triggers_skips_the_pulls`,
`not_turned_far_enough_in_time_fails`, `not_pulled_far_enough_in_time_fails`,
`moving_sticks_or_triggers_keep_it_from_taking_the_rests`; calibrate
`stick_and_trigger_values_are_corrected_and_the_rest_left_alone`, `the_thors_triggers_read_0_released_and_255_pulled`,
`an_uncalibrated_trigger_is_as_it_is`, `the_snapshot_at_the_start_is_corrected`,
`a_calibration_takes_the_sticks_and_triggers_from_the_router_and_reports_its_end`. The Device view draws
each stick as a circle and its trigger above it as a bar, each with its dot and the range reached
(snapshot `device-calibration.png`). On the device: the Thor's triggers read 0 on the virtual pad at rest
and 255 at a full pull after a calibration (`evtest` on "clamshell pad (Xbox 360)").

Tests: merge `axes_are_put_in_the_virtual_pads_ranges_from_each_controllers_rest`,
`a_button_is_down_while_any_controller_holds_it`, `each_axis_is_the_controller_furthest_from_rest`,
`dpad_buttons_are_the_hat_merged_per_axis`, `a_controller_gone_lets_go_of_what_only_it_held`,
`each_player_has_its_own_controller`, `a_resync_presses_home_first_and_lets_it_go_last`; pad
`a_player_2_controller_drives_its_own_pad_through_its_own_keymap`,
`a_controller_unplugged_lets_go_on_its_pad_and_the_players_stay`, `each_players_rumble_is_its_own`,
`launches_ignore_every_controller_grabbed`, `looks_that_come_together_are_one_look`; device `a_controller_is_known_by_its_ids_and_unique_id_or_name`.
Grabbing, hotplug over USB and Bluetooth, uinput pads and real rumble: the VM suite (`pad_*`, one fake
pad) and on the device with several controllers.

The controllers' calibrations and players saved are read once as the session is prepared,
and the state and the pad thread are given the same; with nothing saved, both get the defaults. The
x86 emulation presets are written before either host starts, and the host's start only sends the
prepared input. Checked by reading (`clamshell/src/session.rs` `saved`) and by every session the nested
test starts; later changes and restarts follow the events and effects above.

### Home chords and directional flicks (system/input/)

The reusable `Flick` recogniser receives normalised X/Y, arms below 30%, and reports the axis further
out once it passes 70%. It stays disarmed until both axes return below 30%. `begin` with an already
deflected stick waits for that return. Tests: `input::flick` pins thresholds, diagonals, repetition and
initial deflection; it knows neither Home nor window actions.

The pad router owns the chord policy. Home press emits `HomeHeld(true)` and centres the game's right
stick through the current keymap; its physical position is still tracked. While Home is held, right
stick flicks become WindowDown / WindowUp / WindowPrevious / WindowNext. Home release emits
`HomeHeld(false)`, and emits `HomeTap` only if no chord used it. State consumes that tap when a
Home-held arrow already switched a window; otherwise it shows the Library. Direct Home always shows the Library. A stick still out on release remains taken
until it returns, including during remap ticks and gyro samples. A stick at rest on release is the game's at once, since the merge sends no event for a
value unchanged (`home_tapped_with_the_stick_at_rest_leaves_it_the_games`). Unplugging releases Home for state:
at the end of a run (`losing_the_controller_releases_home_for_the_state`), and a controller of player 1
that goes while Home is held on it lets Home go without a tap (`a_controller_gone_with_home_held_isnt_a_tap_of_home`),
and with Home and B held it neither closes the window nor quits (`a_controller_gone_with_home_and_b_held_closes_nothing`).
Tests: `home_flicks_once_and_neutralises_the_games_stick_until_it_returns`,
`losing_the_controller_releases_home_for_the_state`. Away from the game, Home's press gives the mapping
in force the right stick at rest (`home_away_from_the_game_centres_the_right_stick_for_the_mapping`). The
D-pad pressed with Home held is Home's, as any button is
(`home_with_the_dpad_is_a_combination_the_game_doesnt_see`). After dropped events, the merge makes up
Home's press before the other buttons' and its release after theirs
(`merge::a_resync_presses_home_first_and_lets_it_go_last`). Only player 1's router has Home and its
chords; another player's passes Home to its game as Guide, remaps by its own keymap, and is always in the
game (`another_players_router_passes_home_to_its_game_and_remaps_by_its_keymap`). The activity watch counts a button press or an axis
past 4096 (`game_activity_is_an_axis_past_a_threshold`). The VM `pad_windows` check exercises real evdev
routing, tab switching and bottom-slot swaps.

In the game the keymap is worked out at the end of each controller report, and at the tick after gyro
samples bound to a stick, so a report's changes reach the game as one report, with what passes through
(`a_controllers_report_reaches_the_game_as_one_report`); once warm it allocates nothing
(`no_alloc::the_games_route_allocates_nothing_once_warm`).

Home + right stick press switches to the windows' tab and back; Home + Start controls bottom power; Home + R1
takes a screenshot; Home + B closes or quits; Home + Select switches the pad between the top screen and the
second screen (see Pad route). These are the rows of one table in the state, `controls::HOME_CHORDS`, which the
router goes by and Help shows; each row does what it says
(`every_home_chord_in_the_table_does_what_it_says`). The pad's buttons on ClamShell's screens are
`controls::PAD`, which the navigator goes by (`navigator::every_button_in_the_table_means_what_it_says`). The D-pad doesn't move windows or switch the bottom view. Tests:
`home_chords_use_the_right_stick_and_not_the_dpad`, `home_with_select_switches_the_pad_from_any_route`, and the B and R1
chord tests. The UI's overlay over the top screen's window draws the window arrows while Home is held
(`Id::WindowArrow`); a press on one sends `PointerEvent::Act` as it comes down, which the state turns into the same `HardwareKey` event as the pad's window keys (`a_window_arrow_pressed_steps_as_the_window_key`).

## Keymaps (keymap/)

Screens: the picker's (List, Menu, Load, SaveAs, Overwrite, Delete: `profiles::picker`, shared by every
kind of profile, the keymaps' own through `Owner`), then Edit, Pick, Holds, Mouse, Layers, Capture,
LayerPicker, LayerMenu; Undo per keymap since the edit screen opened. One Back for all of them
(`Id::Profile(Keymap, Back)`), so the pad's focus stays on it between the edit screen and the picker.

| Transition | Test |
|---|---|
| Keymap tile → List; a row → chosen for the level edited | `the_picker_chooses_a_keymap_for_the_level_edited` |
| One keymap setting per player (`Setting::Keymap` for player 1, `Keymap2`..`Keymap8`), each chosen per game, runner and All as player 1's is; the grid has a keymap tile per player up to the count, player 1's first, each marked Keymap 1..N in its corner when there are several (one player: Keymap, as before). A keymap tile's tap or long press makes the keymaps' screens that player's (`Keymapping::player`), so the picker, its Reset and the tile's step choose that player's keymap, or the last player's once the count has gone below it (the count lowered with the picker open); a keymap's users are counted, and a deleted one forgotten, in every player's. Sync sends each player's keymap in force up to the count (`Keymap(player, keymap)`, player 1's first), and a player back within the count is sent its own again | `each_player_has_a_keymap_of_its_own`, `a_player_back_within_the_count_is_sent_its_keymap_and_a_deleted_one_is_forgotten_for_all`, `the_keymap_picker_of_a_player_gone_chooses_within_the_count` |
| Own → made, the keymaps saved then the settings (a stop between leaves an unchosen profile, never a setting naming an id a later profile could take) | `making_a_games_own_keymap_saves_the_keymaps_then_the_settings` |
| Menu: rename, duplicate, load into own, save as, delete (asks if in use; settings forget it: all games back to Default if it was theirs, and who chose it chooses Default) | `rename_duplicate_and_delete_…`, `a_named_keymap_is_loaded_…`, `a_games_own_keymap_is_saved_…`; settings `forgetting_a_keymap_sets_who_chose_it_to_default` |
| Edit: select, bind, map to (pick, capture, mouse, layers), toggles, slides, undo, layers | `a_new_keymap_is_named_edited_and_mapped`, `targets_offered_fit_the_input`, `the_hold_and_double_tabs_…`, `parameters_slide_…`, layer tests, `undo_goes_back_…` |
| Calibrate from Edit; MakeOwn from Edit; Back from Load and the pickers; an empty name | `calibrate_on_the_edit_screen_calibrates_the_gyro`, `make_own_on_a_shared_keymaps_edit_screen`, `back_goes_up_from_load_and_the_pickers`, `an_empty_name_makes_nothing` |
| Listened only while the route is Listen | `the_keymap_screens_stay_with_their_tab_and_listen_only_in_view` |

## Tone curves (curve/)

Screens: the picker's (`profiles::picker`, as for keymaps; Default colours is the default, "Unchanged"; its hint says what a curve does: "Maps the game's SDR or HDR to the screen's"), then Edit
(a slider per parameter: `widgets::slider_row`, as the keymaps' and the lights' parameters are; a finger
on a row slides it at once, as nothing else is tapped there; views
`the_editors_parameters_are_one_slider_row`). One Back for all of them (`Id::Profile(Curve, Back)`). The curve chosen is
`Setting::Curve` (an id, 0 Off), per game or for all; the compositor applies it to the game's picture.

| Transition | Test |
|---|---|
| Curve tile → List; a row → chosen for the level edited; Off → 0 | `the_tile_opens_the_picker_and_a_row_chooses_a_curve_for_the_game` |
| List: Make own → own curve copied from the one in force, Edit opens, chosen; curves saved before the settings that choose it (a stop between leaves an unchosen profile, never settings naming one not saved) | `a_games_own_curve_is_made_from_the_one_in_force_and_opens_on_its_sliders` |
| Edit: slide start/to → the curve changes as it moves (the compositor reads it each frame); end → saved once if moved. Any slider (curve, keymap, light, setting, level) still held when another starts, its end missed, is ended first and saved | `a_slider_changes_the_curve_as_it_moves_and_saves_once_when_lifted`, `a_slider_left_without_its_end_is_saved_as_another_starts` |
| Edit --Back--> List --Back--> closed | `back_goes_from_the_sliders_to_the_picker_and_out` |
| Menu: Delete in use → asks; confirmed → removed, its games back on Off | `deleting_a_curve_in_use_asks_and_puts_its_games_back_on_off` |
| List: New → named → Edit, a curve that changes nothing | `a_new_curve_is_named_and_changes_nothing_until_edited` |

The mapping (`Curve::map`, mirrored by the compositor's shader): black point, shadow contrast, decode,
highlights above the start expanded into the curve's share of the screen's room above white
(`Curve::peak_in`) with a smooth join, saturation around luminance; on a screen within its headroom
(`Curve::map_on`); HDR content's light through `curve::map_hdr`, its highlights compressed from the knee
into the screen's peak, its peak as declared or as the program's "HDR content peak" setting sets it
(`State::window_hdr_peak`), edited on the edit screen's last row under a caption saying where its value is
read from or that it is written to the level the picker was opened from: a slider (`Control::Setting`,
`State::setting_stop`) whose first stop, Default, writes nothing there
(`the_hdr_content_peak_is_the_games_setting_slid_from_default_and_outlives_its_curve`); tested in
`curve::tests`. The edit screen's plot follows `State::curve_plot`: the
game's window's content and its screen's description (`Reading::Screens`), and behind the curve the
picture's histogram: while the edit screen is open the compositor draws the plotted window's picture
small, its luminance as the content's signal level (SDR's, or PQ's with its white at the reference),
reads it back four times a second and counts it into 64 bins, without the black bars a game draws at
its edges and the blended line beside each (`colour::histogram`, `Reading::Histogram`,
for `State::histogram_window`). The loop wakes for each sample and readback on both hosts, whether or not
the picture changes; measuring that fails is warned of and tried again five seconds later, the plot showing
none meanwhile (`sampling_has_a_deadline_only_while_wanted_and_is_tried_again_after_a_failure`). The plot draws the levels along the bottom, each bar filled with the grey
of the light the curve gives it (black to paper white the darker half of the greys, paper white to the
screen's peak the lighter) but for its left quarter, the grey of its light as the content is, so a bar
lighter or darker on the right than on the left is brightened or darkened. There are no axis lines. The
curve is orange and the content as it is blue, to stand out from the greys. The bars' edges are on
whole pixels, and the screen's black is labelled below them. `tests/picture-scaling.py` checks the histogram is drawn for the test
pattern, and `curve-edit-histogram.png` shows one. The randomized test taps the
curve screens and slides their parameters.

## Stick lights (lights/)

Screens: the picker's (`profiles::picker`, as for keymaps and curves; Lights off is the default, "The
sticks unlit"), then Edit: the two sticks drawn lit, Linked, Hue, Saturation and Brightness (`Control::Light`, the
same held sliders as the curve's), and "Charging shows the battery". One Back for all of them
(`Id::Profile(Lights, Back)`). The view (`views/src/lights.rs`) draws the sticks lit in their colours;
on a device without lights (no `lights` in its profile) the Lights tile is dimmed and the edit screen's
header says so, and both still work. The set chosen is `Setting::Lights` (an id, 0 Off: all lights off), per
game, runner or for all. A set holds a colour per stick (hue, saturation, brightness), Linked, and
whether charging shows the battery (`lights::Lights`).

What the lights show (`State::lights_shown`): while a set is on its edit screen with the settings tab
open, that set's colours, so that each change shows as it is made; otherwise the set the settings in
force choose (the program in front's, else All's), and while charging (`Status::charging`, from the
status thread's battery reading) with "Charging shows the battery" on, the charge's colour instead, red
at empty through yellow to green at full, at each stick's brightness. Sync sends it as
`Effect::Lights([left, right])` when it changes (`Sent::lights`); at start it is unknown, so the first
event sends it; back from sleep (`Resend::Resumed`), which turns the LEDs off, and after the lights
thread's restart, it is sent again.

| Transition | Test |
|---|---|
| Lights tile → List; a row → chosen for the level edited; Off → 0 | `the_tile_opens_the_picker_and_a_row_chooses_lights_for_the_game` |
| List: Make own → own set copied from the one in force, Edit opens, chosen; lights saved before the settings that choose them | `a_games_own_lights_are_made_from_the_ones_in_force_and_open_on_their_edit_screen` |
| Edit, linked: slide start/to → both sticks change as it moves, and the lights follow at once; end → saved once if moved; Back → the lights in force again | `linked_a_slider_sets_both_sticks_and_the_lights_follow_it_live` |
| Edit: Linked → unlinked (saved); a stick tapped → the sliders set it, from its value, and the other keeps its colour; Linked again → the picked stick's colour copied to the other (saved); the edit screen opens with the left picked | `unlinked_the_picked_stick_is_set_and_linking_copies_it_to_the_other` |
| Edit: "Charging shows the battery" → saved; charging → the charge's colour, unplugged → the colours; on the edit screen, the colours | `charging_shows_the_battery_when_the_set_says_so` |
| The lights in force change (a choice at All, a game in front with its own) → `Lights` once; unchanged → nothing; `Resumed`, `Restarted(Lights)` → `Lights` again | `the_lights_in_force_are_sent_when_they_change` |
| Menu: Delete in use → asks; confirmed → removed, its games back on Off | `deleting_lights_in_use_asks_and_puts_its_games_back_on_off` |
| List: New → named → Edit, a set that is off until edited | `new_lights_are_named_and_off_until_edited` |

The colours as written (`Colour::rgb`, `lights::charge_colour`) are tested in `lights::tests`. The system
crate's lights thread writes them to the LEDs the device profile names (see "Device facts"). The randomized
test taps the lights' screens, slides their parameters and reads charging.

## The Library (the Library/)

| Transition | Test |
|---|---|
| list steps, collection steps (each keeps its place), drag scrolls | `the_list_scrolls_to_keep_the_selection_on_screen`, `collections_keep_their_own_place`, `a_drag_scrolls_…` |
| tap selects, tap again opens a group or plays; Up leaves a group | `selecting_then_activating_again_launches`, `a_group_opens_and_back_goes_out_to_it` |
| tap on an entry not in the list does nothing, the focus included | `a_tap_on_an_entry_not_in_the_list_does_nothing` |
| long press on the selected entry, by touch or pad: its actions open, the focus ring on the first | `a_held_on_the_selected_entry_opens_its_actions` |
| typing filters; Enter activates; Clear | `typing_with_builtin_in_front_finds_entries_by_their_titles_start` |
| favourite on/off: relayout by name and id, `Save(Favourites)`; a focus in the list follows the selection | `a_favourite_shows_in_its_collection_…`, `a_favourite_removed_moves_the_focus_with_the_selection`, `the_favourites_tab_goes_with_its_last_entry` |
| favourite on/off with a source away (an SD card out): `Save(Favourites)` keeps the away entries' saved favourites (`Library::away_favourites`, read with the library) | `a_favourite_saved_keeps_those_of_away_sources`; the loading in `sources_name_their_runner_and_metadata_and_wait_for_their_card` |
| a play recorded: relayout (a focus in the list follows the selection), `RecordPlay`, `ReadPosition` for videos | tests `a_launchs_start_and_end…`, `a_video_ended_asks_where_it_was_left`; the Library `a_play_recorded_keeps_library_views_place_and_focus` |
| a relayout closes a group no longer in its collection (Recent, Favourites) | `a_group_that_leaves_its_collection_is_closed_there` |
| a group launched from elsewhere: its collection's places reset, the path opened, `Show(Library)` | `a_group_started_from_elsewhere_opens_in_library_view` |
| Unread at start (`Init::library` is `None`; the binary reads it on a thread): the Library empty, no "nothing found" said; the tab restored at once; the place, and the focus left nowhere, as the library comes; a resume saved meanwhile is the place it goes back to | resume `before_the_library_is_read_the_place_waits_for_it`; views `an_unread_library_isnt_said_to_be_empty` |
| Library read: places restored by name and id, with what is typed in each list | `listings_outlive_the_library_read_again`, `a_library_read_keeps_what_is_typed`; the selection gone: the list's first, `a_library_read_without_the_selected_entry_selects_the_first` |
| Continue, Meta, Position | `continue_plays_on_where_the_series_was_left`, `fetched_metadata_goes_to_its_entry`, tests `a_video_ended_asks_where_it_was_left` |
| actions and button shortcuts (Y, X, Start) | `an_entrys_actions_come_from_…`, `copy_then_paste_…`, `selected_entries_are_what_the_actions_act_on`, `the_shortcuts_are_off_on_the_actions` |
| a collection tapped from Apps, TV or any other reported tab → that collection, the focus, no effect at once; a repeated tap the same | `tapping_a_collection_from_apps_or_tv_selects_the_same_tab` |
| an entry's key (process-control slices, settings files): a slug of its id's last part (16 characters at most), `_`, 64 bits of FNV-1a of the whole id in hex (`clamshell --key` prints it) | library `keys_use_the_complete_id_and_remain_bounded` |
| two ids giving one key → both left out of every index and reported as a problem, again at each rebuild, so no key selects or launches the other | library `conflicting_persistent_keys_are_rejected_before_any_lookup`; state `entries_with_the_old_hash_collision_have_independent_control_slices`; system `settings_with_the_old_entry_key_collision_survive_independently` |
| Library read: a place's folder is made only for what goes in it, so neither a folder with nothing in it nor one holding only such folders is shown; its problems keep its id (`place:<id>`) and show in no tab, only in Tools' Rescan library. A tab with nothing in it is kept if a dir source on internal storage fills it, saying in the middle of the screen where its files go (the dir, or the dir its sources' dirs are in); with nothing selected, the pad's focus is on the tab (it starts there, and a focus in the Library's list or tabs follows there), so left and right switch tabs from it in one press each, as from an entry; there it has the focus ring in place of the underline, as every focused tab does (see the pad's rows of tabs); the tab stays current when the library is read again with entries in it, its first selected | system `a_tab_with_nothing_in_it_says_where_its_files_go`, `also_builtins_browsed_folders_and_bios`; state `an_empty_tab_selects_nothing_until_its_files_come`; views `an_empty_tab_says_where_its_files_go`, `left_and_right_switch_tabs_in_one_press_each`, `a_focused_tab_has_the_ring_in_place_of_the_line`; snapshot `top-empty-tab.png` (the pad's focus on the tab, ringed, no underline; focus.txt: the pad starts on the tab) |
| Library read: a dir source with `items` mirrors its folders as deep as they go: a folder with matching files anywhere under it is a group (a series and its seasons, an artist and its albums), listing its folders, then its files, and playing and enqueueing all of them in that order; one with none isn't there; a file at the top matched by `match` is an entry of its own (a loose track); the scan reads only names | system `the_starters_music_mirrors_the_music_folder`, content `a_folder_with_items_is_a_group_of_groups`; library `a_folder_queues_its_playlist_else_its_files_of_the_runner`; snapshot `top-music-artist.png` |
| Library read: a folder whose place has `icon_of` takes the named entry's icon image, once every entry is there; while the entry isn't there or has no icon, its own `icon` (logged); a tab with `icon_of` is a problem. The edit mode's icon chosen clears `icon_of` | library `a_folder_takes_the_icon_of_the_entry_named`; system `a_folder_takes_the_icon_of_the_app_named`; state `a_folders_picture_and_icon_are_chosen`; snapshot `top-folder-icon.png` |
| the top line: the first of the library's problems that concern what is shown, with how many more (`problems_here`): one of the library as a whole (library.json, a program not installed) in every tab; one of a source (its folder missing, a metadata key missing) in its place, a tab anywhere in it, a folder in it and the folders inside; a runner's missing BIOS in the folders of the sources naming it, else everywhere. Tools' Rescan library lists them all; the notice of new problems counts them all | state `a_problem_is_shown_where_it_concerns`; system `also_builtins_browsed_folders_and_bios`, `sources_name_their_runner_and_metadata_and_wait_for_their_card`; snapshots `top-problem-elsewhere.png`, `top-problem-here.png` |

### Files tab (the Library/files.rs)

State: `clip`, `selected`, `armed`, `busy`, `hidden`, the listings.

| Transition | Test |
|---|---|
| Delete / Empty Trash arm, then confirm on the same target | `deleting_asks_first` |
| another action or the details changing disarms | `another_action_or_the_details_changing_disarms` |
| Select toggles; Trash/Restore/Delete act on the selection and clear it | `selected_entries_are_what_the_actions_act_on` |
| Copy/Cut set the clip, and with nothing to copy do nothing; a listing drops the selected ids that are gone | `copy_then_paste_into_the_folder_open` (copy), `a_listing_drops_the_selected_entries_that_are_gone`; nothing to copy can't be reached once gone ids are dropped |
| Paste; a cut entry leaves the clip when its move succeeds | copy tested; `a_cut_entry_stays_in_the_clip_until_it_is_moved` |
| Rename, New folder, Extract → editor on the keyboard; Save gives the operation, Cancel goes back | `renaming_types_on_the_keyboard_and_goes_back`, `an_archive_is_a_folder_…`, `a_new_folder_is_named_on_the_keyboard` |
| Open in, Eject, Mounts (rescan) | `open_in_eject_and_mounts` |
| Listed: listing set, gone folders closed, selection kept by id; the index rebuilt, a key the listing made collide a problem | `the_folder_open_is_listed_and_watched_while_open`, `a_listing_closes_the_folders_gone_from_it`, `a_listing_that_makes_a_key_collide_is_a_problem` |
| Library read again: the listings of the folders open (each collection's open path, a pick's way) applied again in order with one index build; the others dropped, listed again when opened | `only_the_open_folders_listings_outlive_the_library_read_again`, `listings_outlive_the_library_read_again`; tests `a_reload_keeps_the_listings_of_folders_in_folders_listed_again` |
| Busy, Done: each operation sent ends in one Done, in order; `busy` lasts while any runs; Failed (outside an operation, an archive not mounted) only tells | `busy_lasts_while_any_operation_runs` |
| sync: `Browse(Open)` on folder or hidden changes, `Browse(InUse)` by hash | `the_folder_open_is_listed…`, `an_archive_is_a_folder_…` |
| the browse thread (or ClamShell) started again: an archive mount left running is kept until `InUse` has named it and then doesn't; the rest left are cleaned up (system `files/archives.rs`) | system `a_mount_kept_from_before_is_unmounted_only_once_the_files_in_use_have_named_it`, `mounts_left_running_are_kept_and_the_rest_cleaned_up`; ignored `live_mount_and_unmount` (ratarmount) |

### Edit mode (the Library/edit.rs, form.rs)

State: `panel` (Places, Sources, Runners), `tab`, `open` (folder ids), `cursor`, `cut`, `form`
(`opened`, `index`, `item`, `field`, `choosing`), `choosing_icon`, `problem`, `wrote`; on the Library,
`written` (the config last written and how many writes aren't read back). What shows and is changed is
`config_shown`: the last written while any write isn't read back, else what was read.

| Transition | Test |
|---|---|
| the Device view's Library Edit → edit mode on the Library; Done leaves | press tests; `a_tab_lists_its_folders_those_sources_make_and_a_new_row` |
| a change → `WriteLibrary(config)`, the Library's `written` set and counted; `LibraryWritten` (the write's own read, in order on the rescan thread) counts it down, and at none what was read shows; a plain `Library` read changes nothing shown | `names_are_written_each_on_the_last`, `an_edit_isnt_undone_by_a_read_from_before_it` |
| the open folders are those opened still there, up to the first gone (removed, moved out) | `places_keep_names_of_their_own_and_own_tabs_stay` |
| Rename, New folder, New tab → name editor; a name empty, with a `/`, or another's there (a place, or a folder the Files tab browses there) → not given, `problem` | same; `names_are_written_each_on_the_last` |
| Cut (not ClamShell's own tabs) / Paste (not into itself or a folder in it, nor next to a namesake; refused, the cut stays) / Remove (unused, not own) | `places_move_and_unused_ones_go`, `places_keep_names_of_their_own_and_own_tabs_stay` |
| Icon → the icons, one chosen written; Picture → a pick of an image | `a_folders_picture_and_icon_are_chosen` |
| Sources, Runners: a row opens its form (`opened` counted), the last row a new one; Move up/down; Remove (a runner only while no source names it, by its id or its name's) | `sources_and_runners_are_edited_in_forms`, `saving_keeps_ids_apart` |
| a form field: typed (editor for that form, `FormField(field, opened)`; for a form closed since, dropped and logged), chosen (its options; the type it has kept), toggled; Choose… → a pick for it | form tests, `a_sources_folder_is_chosen_in_the_files_tab`, `choosing_a_sources_own_type_keeps_it`, `words_with_quotes_round_trip` |
| a chosen field's options are a scrolled list (`EditChoices`, as many rows as options while choosing, else none), the current one marked; the pad's up and down go through all of them and the list follows | views `every_option_of_a_long_choice_list_is_reached` |
| a key typed: not found in the Library's list behind | `typing_in_the_edit_mode_finds_nothing` |
| Save: a scan without an id gets one from its folder, others' kept apart; a runner's id must be its own, and changed, the sources naming it follow; refused, the form stays with `problem` | `saving_keeps_ids_apart` |

### Pick mode (the Library/pick.rs)

State: `pick` (`takes`: Folder, Files(patterns), Program, Save{name, patterns}, SaveFiles(names);
`purpose`: a form's Field, a PlacePicture, or an App request; `confirm`; `on_the_way`; `back`), and
`answered` until the state takes it; `files_place`, the Files tab's place before; on the Library, `own_aside`.

| Transition | Test |
|---|---|
| start → the Files tab alone, the tab before kept to go back to; without a Files tab nothing starts (logged) | `a_sources_folder_is_chosen_in_the_files_tab`, `without_a_files_tab_nothing_is_chosen` |
| what the pick takes is Choose's; others dimmed; folders open | `a_program_is_a_file_that_may_be_run`, `a_folders_picture_and_icon_are_chosen` |
| `go_to(folder)`: the deepest Files folder (at the tab's top or in its groups) having it revealed, the rest opened as each is listed, only from the folder reached; a level missing is logged | `a_pick_starts_in_the_folder_asked_for`, `the_way_to_the_folder_asked_for_ends_where_the_person_goes`, `a_folder_on_removable_storage_is_gone_to` |
| saving: `save_here()` from the open folder, its listing, hidden files' showing and the names: Off (no writable folder open, not listed, a name not one file's), Saves, or Replaces the names that are or may be there, asked again first; Choose on a file saves over it, asked again | `a_file_is_saved_in_the_open_folder_or_over_one`, `a_save_waits_for_the_folder_to_be_listed` |
| Choose → answered (a field filled, a picture written, an app's paths); Cancel, B → nothing chosen; Home → see the portal below | same tests |
| end (chosen, cancelled, set aside) → the Files tab back at its place from before the pick | `a_pick_leaves_the_files_tab_as_it_was` |
| a pick of ClamShell's own (a field's, a picture's) is kept when a window comes in front and by Home, as the rest of the Library is; an app's pick over it sets it aside (`own_aside`), and it goes on when that ends | `an_own_pick_left_behind_a_window_waits_while_an_apps_goes_on` |

## Apps' file choosers (portal.rs, apply/picking.rs; system session/portal.rs)

The portal thread keeps each call (`Pending`: asker found, sent, closed) and does what follows from that
after each read: Asked once found and not closed; a closed one answered as ended (response 2), the state
told Closed only if it had it. The state's requests (`Portal::asked`) each have the program that asked,
found by the asking process (the window whose process it is, or started; else the program in front).

| Transition | Test |
|---|---|
| Asked, its program in front (or windowless, or none) and no pick going on → the pick over it, the Library in front, starting in the folder asked for | `an_apps_file_is_chosen_in_the_library_and_the_app_comes_back`, `a_request_of_a_program_without_windows_is_picked_over_any` |
| Asked from a program behind → waits until it is in front | `a_request_waits_for_its_program` |
| answered → `FileChosen{paths}` (none: cancelled), its program back in front | same |
| while Setup shows (in the Library's place), requests wait and an app's pick is set aside | `a_request_waits_while_setup_shows` |
| Home, or another program shown, while picked → set aside (its program's; one of none is answered with nothing), shown again when its program is | `requests_wait_and_are_cancelled_or_given_up`, `a_request_waits_for_its_program` |
| Closed → dropped; picked, the pick ends and its program comes back | `requests_wait_and_are_cancelled_or_given_up` |
| system: a call kept, Close before or after it was sent on, answered, reconnect | live `an_open_call_waits_for_its_answer`; VM check `portal` |

### Fetch priority and resume

- While metadata is fetched, each change of the Library's view sends `FetchFirst`; Fetching and Library resend
  it. Test: tests `while_metadata_is_fetched_library_views_view_goes_first`,
  `a_library_read_while_fetching_asks_for_library_views_view_first_again`.
- A folder listing that changes the entries in the list counts as a change of the view. Test: files
  `a_listing_that_changes_the_entries_shown_asks_for_their_metadata_first`.
- The Library or tab changes touch the resume debounce; a tick 2 s later saves it; Quit (SIGTERM or SIGINT
  read by the event loop, or nested's window closed) saves it and a brightness change still waiting at
  once, then ends ClamShell (`quit_saves_what_waits_then_ends`). Tests:
  resume `the_place_is_saved_after_a_pause_and_restored`, `open_groups_are_restored`.
- The record keeps every collection's place, clamped to its list (one that shrank while another was
  shown). Test: the Library `the_resume_record_keeps_a_place_past_its_shrunk_list`.

- Metadata workers: queued --reserve--> starting; a start that fails releases only its reservation and
  leaves every job waiting (`Fetching(false)` if no worker is left), and a later fetch reserves the
  missing workers again; a running worker may take the failed one's share without clearing busy early.
  Tests: `failed_worker_starts_leave_jobs_available_for_retry`,
  `a_failed_start_does_not_take_work_from_a_running_worker`.

## Lists and presses (nav/)

`Scroll{offset, visible, anchor, to_show}` per list. Scrolling anchors on the top row's item; settle keeps
anchored lists on their item and every list within its ends; Focus scrolls just enough. A row asked to
be shown before the list was drawn (the time zone pages open on the current region or zone) is shown
once `Visible` says how many rows fit, unless the list was scrolled meanwhile
(`the_regions_open_on_the_current_one_once_the_rows_that_fit_are_known`). Tests:
`rows_under_the_view_stay_when_the_list_changes`, `a_list_changed_by_any_event_stays_within_its_ends`,
`the_pads_focus_on_a_row_shows_it`. Presses resolve by item key: rows tested; items
`a_dock_press_acts_on_the_entry_it_came_down_on`, `a_collection_press_acts_on_the_collection_it_came_down_on`,
`an_output_press_chooses_the_output_it_came_down_on`, `a_battery_row_press_opens_the_program_it_came_down_on`
(the Power tab's rows, keyed by their group, re-rank at every reading).

## Drawing (ui/gfx/)

| Transition | Test |
|---|---|
| a character waiting for its font (the finder thread) keeps the built-in advance for fitting, measuring and drawing, so a text cut to fit stays within its room, at the start or the end, before and after the answer | `fitting_keeps_waiting_characters_within_the_available_width`, `a_character_waiting_for_its_font_keeps_its_room`, `a_font_found_on_the_finder_thread_draws_the_character_once_back` |
| the glyph cache keeps the 64 sizes last used, the icon cache 64 sides; a size used is refreshed without allocating; a 65th drops all of the oldest size's rasters, and a later request makes the same pixels again | `historical_resize_sizes_are_bounded_without_changing_rasters`, `historical_icon_sizes_are_bounded_and_evicted_masks_reproduce_exactly`; images `eviction_drops_the_least_recently_drawn_and_keeps_both_screens_latest` |

## Settings (settings/)

| Transition | Test |
|---|---|
| tile tap cycles the value at the level edited (global-only settings always global); a profile tile's (Keymap, tone curve, Lights) steps through Default (Default colours, Off), the level's own, then the named ones | `games_override_the_global_settings`, `a_profile_tile_steps_through_its_profiles_and_its_picker_resets` |
| tile long press opens its menu (`Prefs::menu`, list `Values`): its values, the one in force marked; a row sets it and closes; Reset (last, when the level chooses it itself, or All differs from stock) goes back to the level below's (`Panel::inherited_value`); Back closes. A profile tile's long press opens its picker, which ends with the same Reset | `a_tiles_menu_picks_a_value_and_resets_to_the_level_below`, `a_profile_tile_steps_…` |
| the levels an item inherits from, in force and in the panel alike (`Session::settings_entry`): a running entry's runner as it started, until it starts again after an edit gave it another; else the library's | `the_panel_and_the_settings_in_force_name_the_same_runner` |
| A level tab selects the level; Reset drops an item's overrides and env | `the_panel_offers_the_items_levels`, `a_runner_can_leave_its_items_without_settings_…` |
| the levels below All are the entry's to say (`Entry::own_settings`): its runner's if it has one, and its own only if it isn't one of ClamShell's screens or tools (which start no program), browsed, nor a group, and its runner gives items their own; ClamShell's screens (Help, Device, Library), the Tools (Rescan, Fetch missing art, Sleep, Restart, Shut down) and a folder without a runner have none, and the panel edits All | `an_entry_that_starts_no_program_has_no_levels` |
| Env editor | `the_environment_editor_takes_the_keyboard` |
| runner keymaps given on Library / Start: `Save(Keymaps)` then `Save(Settings)`, as for a keymap made own (`making_a_games_own_keymap_saves_the_keymaps_then_the_settings`) | `a_runner_gets_its_keymap_once`, `a_runners_keymap_given_while_its_item_runs_is_applied` |
| tiles that act through the launch's process (`Setting::through_launch`, the Env tile) dimmed (`Panel::handed_over`) for a runner that hands its apps over and its items, and for the own level of a launcher's game other than Steam's (Heroic's, Lutris's: it runs in the launcher's processes, with the launcher's settings) | battery `an_app_handed_over_is_known_by_its_app_id_and_edited_without_what_it_cant_get`; running `a_launchers_game_other_than_steams_is_edited_as_handed_over` |
| a change applies to the program in force (sync's Apply) | tests `a_running_game_takes_changes_at_once`, `a_game_coming_in_front_gets_its_settings_…` |
| the hardware's settings (sync's Apply, the only route to the tuning thread; `Launch` carries settings for its environment only): the entry whose window is waited for to come in front (`Session::awaited_entry`: a launch in front from when it is asked for, a tray Activate, a launcher's game), else the program in force. A launch in the background (autostart, a launcher started for its game) changes nothing | tests `a_launch_in_front_gets_its_settings_applied_and_one_in_the_background_none`; randomized test, invariant 2 |
| a launch's environment (`settings::launch_env`, one function for ClamShell's launches, where the launch thread calls it with the `Launch` effect's values and Env tile variables, and for `clamshell --launch-env`): the settings acting at launch (`Setting::through_launch`: the cap's `MESA_VK_WSI_PRESENT_MODE=fifo` and `vblank_mode=3`; x86 emulation's `FEX_APP_CONFIG`; the Vulkan driver's `VK_DRIVER_FILES`), then `SDL_GAMECONTROLLER_IGNORE_DEVICES` (the grabbed controllers; for Steam, joined to Steam's own list), then the Env tile's for All, the runner, the entry. Later ones win, so the user's Env tile wins over what ClamShell sets. A name that can't be a variable (`settings::env::env_name`, `[A-Za-z_][A-Za-z0-9_]*`), which would make systemd-run refuse the launch, is left out by the same rule everywhere: the Env tile's (not counted on the tile), ClamShell's own (an exported bash function), and in Steam's hook | `only_variables_names_are_taken`, `names_that_cant_be_variables_are_left_out`, `the_settings_then_the_controllers_then_the_env_tile` (the order pinned), `the_launch_carries_the_games_settings_and_environment`, `a_capped_game_is_launched_presenting_in_fifo` |
| x86 emulation (`Setting::X86`, file key `x86`): Proton's own (0, nothing set), Fast (1), Safe (2), at every level; Fast and Safe give `FEX_APP_CONFIG=~/.cache/clamshell/fex/{fast,safe}.json`, written at ClamShell's start (and by `--launch-env`) where missing or changed | `the_settings_then_…`; system `every_preset_is_written_once_and_kept_while_unchanged` |
| Vulkan driver (`Setting::VulkanDriver`, file key `vkdriver`): System (0, loader defaults), Newest (1, `VK_DRIVER_FILES=/usr/lib/turnip-devel/share/vulkan/icd.d/freedreno_icd.aarch64.json`), at every level; changes take effect at the next launch. The Env tile follows and can override it | `the_env_tile_can_override_the_selected_driver_and_system_does_not_force_one`, `the_settings_then_…` |
| installed graphics unknown/known --startup or driver tile tap/long press [ReadInstalled]--> refreshed versions, through `Reading::Installed`; missing, appearing, removed or repeated readings never rewrite the saved choice or apply a running program's settings. Newest is dimmed when missing, still tappable. Its version requires the package record, library and manifest; system version prefers vulkan-freedreno over mesa | `the_vulkan_choice_is_kept_when_its_package_appears_and_vanishes`; system `package_versions_are_exact_and_presence_requires_both_manifest_and_library`; snapshots `settings-vulkan-{missing,installed}.png`; randomized events and no-alloc test |
| Newest launch --package removed or files missing--> warn and use loader defaults; resolve on the launch thread or in the one-shot Steam hook, never the compositor. Settings, controller ignore, user Env, private compositor displays follow in that order | system `package_removal_between_launches_uses_system_without_hiding_user_overrides`, `the_launch_thread_keeps_setting_then_user_then_display_order`; binary integration `launch_env_resolves_the_driver_and_preserves_the_env_override_under_a_session_lock`. Adreno execution and the path through pressure-vessel need the device (steam-android-plan 2.6) |
| dimming: a `through_launch` tile and the Env tile are dimmed "no effect" where the launch hands its app over (`Panel::handed_over`: Android). x86 emulation is otherwise lit everywhere: whether an entry runs x86 code isn't known (a Steam game may be native arm64, a Heroic or Lutris game runs through Wine, a runner's command may be an x86 program), and its variable does nothing where FEX doesn't run | views `face`; status `an_app_handed_over_is_known_by_its_app_id_and_edited_without_what_it_cant_get` |
| UI scale (`Setting::UiScale`, file key `uiscale`): Auto (0, the default), 100, 125, 150, 175, 200 (percent), at every level; the settings in force's for a window's program, on the screen the window is on, is its scale (`State::window_ui_scale`; Auto is the device profile's `Screen::ui_scale`: the Thor's top 150, bottom 175, else 100), 1 for a game's window and an X11 window whatever is set; a change applies at once (`docs/picture.md`, "UI scale"). The tile reads "UI auto 1.5×" (the top screen's Auto) and, dimmed "no effect", "UI auto 1×" where the panel edits a game or its runner (`State::ui_scale_inert`) | `a_windows_ui_scale_is_its_screens_unless_set_and_a_games_is_one`, `the_ui_scale_tile_applies_at_once_and_does_nothing_for_a_game`; the compositor's in "Presentation and geometry" |
| touchpad scrolling (`Setting::Scrolling`, file key `scrolling`): Natural (0, the default) or Reversed (1), at every level; the settings in force's goes to the compositor (`Compositor::Scrolling`, see Sync's resends and Input's Scrolling) | `the_scroll_direction_follows_the_settings_in_force`; compositor `a_finger_scroll_reaches_the_window_with_its_source_and_stop_in_the_settings_direction` |
| shared profiles are saved under `named-` file names, apart from the entries' and runners' own; a save naming one file twice fails before any saved data is replaced | system `named_entry_and_runner_profiles_survive_save_and_rename_for_every_kind`, `duplicate_profile_files_fail_before_replacing_saved_data` |

Records kept by entry id are never pruned: an entry's overrides and Env text (`Settings`), its own
keymap, curve and lights (`Profiles`, by owner), and every controller seen (by spec). An entry that
leaves the library for good, its desktop file uninstalled or its source gone, keeps them in the saved
files, and they still count among a profile's users in its picker. This is deliberate for now: an entry
that comes back (a card reinserted, an app reinstalled) finds its settings again, the records are small,
and pruning would need to tell "gone for good" from "away", which only sources neither browsed nor away
can.

## Radios (radios/)

Wi-Fi and Bluetooth readings replace the state whole; the system is the authority.

- Wi-Fi: a tap joins (a password editor for a secure unsaved network, and for a saved one whose
  password was just refused, the new one replacing the saved connection once it joins:
  `a_saved_network_whose_password_was_refused_asks_for_it_again`; NeedsLogin for an enterprise
  one); a long press forgets a saved one; power toggles. Tests: `joining_asks_for_a_password_only_when_
  needed`, `a_network_that_needs_a_login_says_so`, `the_switch_toggles_the_radio_and_a_cancelled_password_joins_nothing`. A reading keeps the join's busy
  mark until it shows the join, the network connected or an error other than the one from before the
  join (a reading sent before the command still has that one): `a_join_stays_busy_until_a_reading_
  answers_it`. The login needed stays until the next attempt, the system's own error or that network
  connected: `a_login_needed_stays_until_the_next_attempt`.
- Wi-Fi connected (system/network/wifi): connected is NetworkManager's device Activated, never an access
  point's place in the scanned list. The network joined is the device's ActiveAccessPoint read by itself,
  its SSID and strength; it can be missing from the device's list. Not Activated, or no active access
  point ("/") → not connected, even with a saved network's access point listed:
  system `only_an_activated_device_is_connected`. In the tab's list the joined network is one row, that
  access point alone with its strength, the listed ones with its SSID left out: system
  `the_access_point_joined_counts_though_not_listed`. The bar's icon and the Device view's Wi-Fi row show
  one reading, the status's `wifi` link (SSID and strength), read the same way by the status thread every
  few seconds while the screens are on and sent when it changes, a change of strength or network
  included; the tab reads it the same way, so they agree: the ignored system `reads_networkmanager`, by
  hand on a machine with NetworkManager, and on the device.
- Bluetooth: a tap connects (pairing) or disconnects; a long press forgets; discovery runs while the
  tab is open. BlueZ is read every second while the tab is open, every 5 s otherwise, and not at all
  while the screens are off (the bar's status watch, `Watch(Status, off)`, sent to the Bluetooth thread
  too as `Screens(false)`), since each reading wakes BlueZ and the bus; back on, it is read at once. A
  reading a connection under way waits for comes then. The screens' command clears no error shown.
  Restarted, the thread starts with the screens on and is told if they are off
  (`each_restarted_reader_is_sent_its_tabs_watch`). Test: system `nothing_is_read_while_the_screens_are_off`. Test: `taps_connect_or_disconnect_and_a_long_press_forgets`. A connect's busy mark is
  kept over readings as a join's is: `a_connection_stays_busy_until_a_reading_answers_it`.

### Bluetooth pairing codes (system/network/bluetooth/bluez.rs)

A new device is paired by the connecting worker with our agent registered as DisplayYesNo for the
pairing's time; the code it is asked to show reaches the state in the Bluetooth reading (`code`), and the
tab's status line says it while the device is busy. Off the pairing, the desktop's own agent is the
default again.

| From | BlueZ asks the agent | To | Effects | Test |
|---|---|---|---|---|
| no code | DisplayPasskey(n) or DisplayPinCode(pin): a keyboard pairing by a code typed on it | Type(code) | shown, six digits: "Type 042137 on Keyboard, then Enter" | system `the_agent_shows_a_keyboards_code_and_clears_it` |
| no code | RequestPinCode: an old keyboard asking the host for a PIN | Type(pin) | a random six-digit PIN made here, shown and given | same |
| no code | RequestConfirmation(n): numeric comparison, a device with a screen of its own | Compare(code) | shown, "Phone should show 042137"; confirmed here, as the user asked to pair: the comparison is the user's, turning it down on the device if they differ | same (the comparison case) |
| any | RequestPasskey: a code shown on the device to type here | unchanged | rejected: there is no way to type one | same |
| any | RequestAuthorization, AuthorizeService | unchanged | accepted: the user asked to pair | by reading |
| a code | Release or Cancel | no code | cleared | same |
| a code | the pairing's connect ends, connected or failed | no code | busy and code cleared together | by reading (`connecting_worker`) |
| any code | the tab drawn | | the status line from the code's kind, drawn without allocating | views `a_pairing_code_is_said_by_its_kind`, `no_alloc` (a keyboard's code) |

## Levels (levels/)

The sound (volume, mute, streams, outputs) is the system's: readings are kept as they come, each with
the number of the last sound command carried out when it was read, and what is shown is ClamShell's
latest command of a kind until a reading has seen it, then the reading (`Levels::volume`). A reading
from before a command can't win over it; one after shows whatever changed the sound since. The status
and the mixer share a `pw-dump` graph read less than a second ago only if it was read after the last
command carried out, so a reading never claims a command its graph hasn't seen (system
`a_graph_read_before_a_command_is_read_again_after_it`). Commands
the sound thread hadn't carried out when it restarted give way to the readings. Brightness and
per-screen shares are ClamShell's; the slider; the brightness save. Tests:
`the_volume_tab_watches_and_sets_levels`, `commands_lost_with_the_sound_thread_give_way_to_the_readings`,
`brightness_is_the_level_times_each_screens_share`, `the_pad_steps_levels`,
the slider tests. A finger on a level row in a list that scrolls (the Apps, the screens' backlights) waits
for its first move: up or down drags the list and sets nothing, sideways sets the level and follows,
let go still it sets the level where it came down (ui
`a_level_row_in_a_list_scrolls_with_a_vertical_swipe_and_sets_with_a_sideways_one`). A level row's target is the part of the row between its name and its number, over the row's whole height, and level rows that follow each other leave no gap; a finger on it never points (views `a_level_row_takes_a_finger_over_its_whole_height`). Setting a muted stream's level unmutes it, as the output volume does:
`setting_a_muted_streams_level_unmutes_it`. Dimming takes a third of the brightness, at least 1 but
never more than it was: `dimming_never_raises_the_brightness`. The Mute key shows the volume's notice
only when the mute changed (not while the volume is unknown):
`the_mute_key_shows_the_level_only_when_it_changes_something`. The volume, mute and brightness keys
come from the input watch (system/input/watch.rs), in the device's own session only, from every device
that has any of them and isn't a full keyboard; one key alone is enough (the Thor's volume down is
pmic_resin's only key): system `devices_with_any_hardware_key_are_taken_and_keyboards_not`,
`hardware_keys_and_their_presses`, and `keys_step_the_levels_and_show_them_for_a_moment` for both
volume keys. Real key devices are checked on the device. The brightness is sync's
(`Levels::wanted_brightness`, `Levels::wanted_brightnesses`): ClamShell's level; dimmed, a third of
the known level; the second screen's the same, or a third while it is dimmed alone (`State::bottom_dimmed`;
invariant 2 of the randomized test); back from dimmed, the level known before; nothing while ClamShell neither set a level nor touched the backlights. The
backlight's reading stands for the level only until ClamShell first sets the backlights, after which
they hold what it set (dimmed, say), so a reading taken while dimmed and coming after the wake changes
nothing: `a_dimmed_reading_after_the_wake_leaves_the_brightness_as_it_was`. A level set while dimmed is
sent dimmed. Tests:
`what_the_outside_starts_without_goes_out_at_the_first_event`,
`the_screens_come_back_from_dimming_at_the_brightness_they_had`, `a_level_set_while_dimmed_is_sent_dimmed`.

### The headroom mode (shown.rs, levels/; system/display/brightness.rs; compositor/drm)

The top screen's backlight driven brighter than the brightness, and its picture drawn dimmer to match,
while a window with light above white is in front on it (`docs/picture.md`, "The headroom mode"). The
state decides whether it is wanted; the brightness thread whether the panel has the room, and how its
backlight goes there; the compositor draws what the thread reports.

States: off; wanted (`State::headroom_wanted`, sent as `Brightness{headroom: true}`); on, as the thread
reports it (`Reading::Headroom` with `set` above `user`).

- `off --a window above white (ColourDescription::above_white) comes in front on the top screen, the
  screens on--> wanted [Brightness{headroom: true}]`; sent once while that holds; before ClamShell set a
  brightness, at the level read (`the_headroom_mode_is_wanted_while_a_window_above_white_is_in_front_on_the_top_screen`,
  `the_headroom_mode_sets_the_brightness_read_when_none_was_set`).
- `wanted --its colour turns SDR / another window in front / ClamShell's app in front / the screens off
  (idle, the lid) / the window closes--> off [Brightness{headroom: false}]`; coming back wants it again
  (the same test). A window above white on the bottom screen wants nothing
  (`an_hdr_window_on_the_bottom_screen_wants_no_headroom`).
- `--Reading::Headroom{user, set, available}--> kept` (`State::headroom`, read by the compositor each
  turn: `the_top_backlights_report_is_kept_for_the_compositor`).
- `--Restarted(Brightness)--> [Brightness{..., headroom}]` as any brightness (restart.rs): the new
  thread reads where the backlight is and goes on from there.

The brightness thread (system/display/brightness.rs), for the profile's top backlight: `user` is what the
level and the top's share set (`raw`), `available` the mode's value (`available`: `user` times the cap,
at most the maximum; `user` when that leaves less than 1.2), `room` the cap (what clients are told). Each
value goes out as `Reading::Headroom`
(when it is news) and is written `lead` later where the picture changes with it.

- `--Brightness, the mode as before, no ramp--> [report, the top at user or available at once]`: in the
  mode a new level changes `user` and the picture's scale, the backlight staying at its maximum
  (`the_headroom_mode_steps_the_top_backlight_and_reports_each_step`).
- `--Brightness, the mode coming on or going off--> ramp [the steps, a step apart, in even ratios, each
  reported then written; the last exactly the end]`, logged once at info with H and the raw values. The
  mode is on while wanted and with room (`available` above `user`), so a brightness lowered while it is
  wanted brings it in and one raised to the top takes it out
  (`a_brightness_lowered_while_the_mode_is_wanted_brings_it_in_steps`); wanted with too little room it
  is logged as such and sets nothing above `user` (the same tests,
  `a_ramp_keeps_white_where_the_brightness_puts_it`, `the_headroom_is_the_cap_within_the_panels_maximum_and_none_below_the_least`,
  `the_thread_runs_the_ramp_to_its_end`).
- `ramp --Brightness--> ramp again from where the backlight is` (`a_command_during_a_ramp_goes_on_from_where_the_backlight_is`).
- `--a write fails--> [warned; the backlight read back and reported as it is]`, so the picture is not
  dimmed for a backlight that didn't rise (`a_top_backlight_not_set_is_reported_as_it_is`).
- No top backlight: the mode wanted is logged once at info and nothing more (desktops, the VM).

The compositor's side (drawing at `user / set`, telling clients the room, no scanout meanwhile) is in
`docs/picture.md`, "The headroom mode", with its tests; the timing between a step's backlight and its
frame is checked on the device.

Invariant 2 of the randomized test: once a brightness was sent, the last asks for the headroom mode
exactly while it is wanted; it is wanted only with a window in front on the top and the screens on. The
generator gives windows PQ colours and sends `Reading::Headroom`.

## Status (status/)

- Battery warning: a notification of ClamShell's own (`NotificationId::Battery`, see Notifications) at
  10 % and at 5 % while discharging, each once until it stops discharging; none on the charger in bypass
  mode; critical at 5 %; each replaces the one before. Tests: `the_battery_warns_only_while_discharging`,
  `the_battery_warning_says_the_level_and_is_critical_at_5`.
- Spender menu: opens on an endable row; Quit/ForceKill end a process or queue the entry's act. Test:
  `a_rows_menu_quits_or_kills_what_it_is`. It closes when the tab is left or its row is gone:
  `a_rows_menu_closes_when_the_tab_is_left_or_the_row_goes`.
- Time pages: regions, a region's zones, set, back; reset on leaving the tab (`leaving_the_tab_resets_it_to_its_main_page`); NTP and stepping the
  clock by hand. Tests: `regions_then_their_zones_…`, `the_clock_set_by_the_network_or_by_hand…`.

- GPU load: the kernel's direct busy reading whenever there is one, which never walks processes and
  drops the fallback's baseline; without it, the clients' DRM times, sampled only while the metrics
  show, a first interval seeded at start where needed; a lost source, missing or reset counters, no time
  elapsed or clients gone give no load this time (`gpu_held`, the state keeping the last load shown and
  its graph skipping the reading) until an interval is valid; a machine without either source gives
  none. Readings every second while shown, every five while hidden, none while the screens are off, the
  graphs' history kept. Tests:
  `a_direct_gpu_reading_never_scans_processes_and_clears_the_fallback`,
  `gpu_fallback_handles_missing_reset_and_repeated_samples`.
- Metrics watch `Watch(Metrics, on)` (the sysinfo or Power tab shown, the screens on): `hidden
  --Shown(true)--> shown [a reading at once, the next 250 ms later (AGAIN_AFTER), then every second]`,
  so the loads, rates between two readings, are of now within a moment; `shown --Shown(false)--> hidden
  [every five seconds]`. Tests: `shown_again_the_second_reading_comes_soon`,
  `the_thread_reads_at_once_when_shown_and_again_soon_after`.
- The screens: the metrics thread is sent the bar's status watch too (`Watch(Status, on)`, its
  `Screens(on)`): `on --Screens(false)--> off [nothing read, commands included]`, `off --Screens(true)-->
  on [a reading at once, the next 250 ms later, then as shown or hidden says]`; commands waiting together
  read once. The battery's and the thermal zones' files wake the firmware behind them, and nothing is
  drawn then. Restarted, the thread starts with the screens on and is told if they are off
  (`each_restarted_reader_is_sent_its_tabs_watch`). Tests: `with_the_screens_off_nothing_is_read`,
  `the_thread_reads_nothing_while_the_screens_are_off`.
- The values and graphs last read stay shown while the watch is off and once it is on again; nothing is
  cleared. While the screens are off (idle `Off` or `Asleep`) a reading that comes anyway (one under
  way) updates the values but adds nothing to the graphs, which go on from where they were at the wake,
  with neither a gap nor zeros for the time off; the first reading after the wake has the loads over
  the time off. Test: `readings_and_their_graphs_stay_while_the_screens_are_off_and_on_again`.

## Notifications (notifications/, apply/notifying.rs)

ClamShell is the session's notification server. A program's notification comes from the bus thread
(`system/session/notifications.rs`) as `Notification(Notified)`, with the id the thread gave it; the
battery warnings are ClamShell's own (`NotificationId::Battery`) and tell the bus nothing. A program's
text comes bounded (`security.md`). They are held by id, newest first, at most 32. Each is waiting, or seen since `t` while the bottom screen is lit
(`State::bottom_lit`: on, not refreshing, the screens not off by idle). How long it shows
(`Notification::lasts`): the request's timeout in whole seconds rounded up, 5 s for -1, until dismissed
for 0 or a critical one.

| Transition | Test |
|---|---|
| timeouts: -1 → 5 s, 0 → never, 1500 ms → 2 s, critical → never | `the_time_a_notification_shows_follows_its_request` |
| `--Notified(n)--> held, newest, waiting`; one with an id held replaces it and is the newest | `notifications_are_held_newest_first_and_one_sent_again_replaces_its_own` |
| settle step 15: `waiting --lit--> seen since now`; `seen since t --now ≥ t + lasts--> gone [NotificationClosed(id, 1)]` | `a_notification_waits_for_the_bottom_screen_and_then_shows_its_time` |
| `seen --not lit (off by hand or by itself, screens off)--> waiting` (its time starts again) | `its_time_starts_again_when_the_screen_is_lit_again`, `the_screens_going_off_by_idle_hold_its_time_too` |
| `--Closed(id)--> gone [NotificationClosed(id, 3)]`; an id not held, or closed already, does nothing | `a_program_closes_its_own_and_an_unknown_id_closes_nothing` |
| `--Tapped(id)--> gone [ActionInvoked(id, key), NotificationClosed(id, 2)]`, the action only if it has a default action; the order is pinned (a client may end on the close) | `a_tap_invokes_the_default_action_then_dismisses` |
| `--Dismissed(id)--> gone [NotificationClosed(id, 2)]` (the close mark) | `the_close_mark_only_dismisses` |
| Tapped or Dismissed on dark screens, or within 1 s of their waking → only wakes them | `a_tap_on_dark_screens_only_wakes_them` |
| `--Notified--> past 32: the oldest gone [NotificationClosed(id, 4)]` | `past_the_most_the_oldest_is_closed` |
| ClamShell's own (Battery) close without an effect | status `the_battery_warning_says_the_level_and_is_critical_at_5` |

Interactions: a critical notification wakes the screens as input does (`idle.own_input`) and turns the
bottom screen on (`Bottom::light`: off by hand or by itself, or dark for a game), routed through
`State::notify`; an ordinary one waits (tests
`a_critical_notification_wakes_the_screens_and_turns_the_bottom_screen_on`,
`a_critical_notification_lights_a_screen_dark_for_a_game`). A tap on one is input and a use of the
bottom screen. Taps reach the state from the bottom screen's overlay as the press comes down
(`Core::press_overlay`), as `PointerEvent::Act`, which the state turns into `Tapped` or `Dismissed`
without moving the focus (`a_notification_pressed_is_tapped_and_its_close_mark_dismisses_it`), not
through the pointer's presses; the overlay draws them, and so offers them to touch, only while the bottom
screen is lit (ui `the_newest_three_show_below_the_bar_each_with_its_close_mark`). The pad reaches them
too: the overlay's targets are among the second screen's for its moves, the screen's targets they cover
(by their middle) are left out, and A on one is the same `PointerEvent::Act` (views
`the_pad_reaches_notifications_and_not_what_they_cover`).

What the bus thread does (the name, `Notify` answered with the id, `replaces_id`, the signals) is checked
by its parsing tests, a live test by hand (`a_notify_call_is_answered_and_sent_on`), and the nested
compositor test, which sends them with `gdbus`, closes one and taps another.

## Sync's resends (sync.rs)

| Resend | Raised by | Re-sends | Test |
|---|---|---|---|
| Resumed | `Event::Resumed` | Apply, Lights | tests `back_from_sleep_applies_the_settings_again_and_wakes_the_screens` |
| FetchFirst | Fetching, Library | FetchFirst | tests `while_metadata_is_fetched_library_views_view_goes_first`, `a_library_read_while_fetching_asks_for_library_views_view_first_again` |
| Restarted(thread) | `Event::Restarted` | what that thread was sent (below) | tests in `apply/restart.rs` |

At start only what the outside starts with counts as sent (`Sent::new`): the settings in force
applied, the screens on at their own rate, the bar's status watched. So the brightness, the keymap,
the pad's route, the stick lights and a refresh rate the settings want go out at the first event (tests
`what_the_outside_starts_without_goes_out_at_the_first_event`); Start sends none of them again.

The main screen's refresh rate needs no resend: sync sends `Wanted::refresh` whenever it differs from
what was sent (the calibration's rate, else the rate of the settings applied: the entry whose window is
waited for to come in front, while the front intent lasts (session/intent.rs), else the settings in
force. Tests `the_refresh_rate_follows_a_launch_at_once_then_the_settings_in_force`,
`the_refresh_rate_goes_back_when_a_launch_fails`, `the_refresh_rate_goes_back_when_a_launch_shows_no_window`,
`a_refresh_calibration_sets_the_screens_and_then_gives_them_back`).

The scroll direction needs none either: sync sends `Compositor::Scrolling` with the settings in force's
`Setting::Scrolling` whenever it differs from what was sent, which starts as natural, the compositor's own
start (test `the_scroll_direction_follows_the_settings_in_force`; the randomized test checks after every
event that the last one sent is the one in force).

### A system thread started again (apply/restart.rs)

A system thread that panics is started again by `os::worker::restarted` and the wiring sends
`Event::Restarted(thread)` (tested end to end in the system crate's wiring,
`a_thread_started_again_after_a_panic_tells_the_state`). What the thread was carrying out is lost; what it was sent and still stands is
sent again, or what waits on it ends. A thread that panics five times in a row, each soon after it
started (as when what it is sent again reproduces the panic), is given up, logged at error; its commands
then go nowhere, logged once (system crate, `a_thread_that_keeps_panicking_soon_after_starting_is_given_up`):

- `idle --Restarted(Pad)--> [Keymap, PadRoute, PadActivity, Apply]` (the pad keeps its virtual devices
  through the restart; tested `a_restarted_pad_is_sent_its_keymap_route_and_settings`)
- `--Restarted(Tuning)--> [Apply]` (tested `a_restarted_tuning_thread_is_sent_the_settings_in_force`)
- `--Restarted(Mixer | Battery | Metrics | Status | Wifi | Bluetooth | System)--> [Watch(w, wanted)]` for
  the watches that thread serves (`Watch::threads`): each watch's state as sent is kept, and a restart
  sets those of the thread to how it starts (off; the bar's status on), so the usual difference sends
  what it lost and nothing else (tested `a_restarted_reader_is_sent_the_watches`; each thread with the tab
  it serves, `each_restarted_reader_is_sent_its_tabs_watch`; the account's,
  `a_restarted_system_thread_is_sent_the_account_watch`). A tab left in the same event still has its
  watch turned off (tested `a_tab_left_as_a_reader_restarts_has_its_watch_turned_off`)
- `Asleep --Restarted(System)--> [watches]`, the sleep taken as refused (Busy): Sleep again after
  `SLEEP_RETRY` if still asleep; awake, only the watches (tested
  `a_restarted_system_thread_is_asked_to_sleep_again_after_the_retry`)
- `--Restarted(Brightness)--> [Brightness]` if ClamShell set a level, dimmed if idle dimmed it (tested
  `a_restarted_brightness_thread_is_sent_the_level_clamshell_set`)
- `--Restarted(Lights)--> [Lights]` (tested `the_lights_in_force_are_sent_when_they_change`)
- `--Restarted(Touchpad)--> [SizeTouchpad]` (tested `a_restarted_touchpad_thread_is_sent_the_second_screens_layout`)
- `--Restarted(Store)--> [Save of everything saved]` (tested `a_restarted_store_is_sent_everything_saved`);
  the favourites only once the library is read, as before it they would be none (tested
  `a_restarted_store_saves_the_favourites_only_once_the_library_is_read`)
- `files running --Restarted(Files)--> the oldest operation done, failed [notice]`; the rest run (tested
  `a_restarted_files_thread_fails_the_operation_it_had_and_browse_lists_again`)
- `--Restarted(Browse)--> [Browse(Open), Browse(InUse)]` (same test)
- `--Restarted(Icons)--> [FindIcon for each entry found by its window]` (tested
  `a_restarted_icons_thread_is_asked_again`)
- `--Restarted(Freezer)--> [Freeze(slice, paused) for each slice of ours]` (tested
  `a_restarted_freezer_is_sent_each_slice_as_it_is`)
- `--Restarted(Notifications)--> nothing`: the notifications are the state's, and the thread's ids come
  from a counter that outlives it (tested `a_restarted_notifications_thread_is_sent_nothing_and_they_stay`)
- `--Restarted(Portal)--> nothing`: its requests' calls are gone, so the state drops its requests and a
  pick for one ends (`portal_restarted`)
- `--Restarted(Rescan)--> [Tool(Rescan)]`: the writes of library.json it hadn't read back won't be, so the
  Library drops them (`writes_lost`) and the library is read again
- Other threads: nothing; `apply/restart.rs` says why for each. Short-lived threads the state waits on (a
  launch, the refresh calibration, an account change) answer with a failure if they panic
  (`os::worker::or_on_panic`). The randomized test restarts random threads.

## Windows in the compositor (compositor/)

The compositor's side of the windows: `windows.rs` (facts, configure, the presentation cache, titles),
`handlers.rs` (the xdg-shell and commit callbacks), `geometry.rs` (one transform for drawing and input),
`scene.rs` (what is shown where), `software.rs` (surfaces drawn on the CPU), `input.rs` (`hit`, `ui_at`),
`render.rs`, `server.rs` (its turn, `frame`, `reject_client`), `clients.rs`,
`trace.rs`; in the state, `presentation/` (the presentation policy) and `Session::opening_focus`.
They run the same way under the nested host (`nested.rs`) and the DRM host (`drm/`). The state's side of
the same windows is under Session, "Window lifecycle and placement".

### Lifecycle and facts (windows.rs, handlers.rs)

A Wayland toplevel is a `ClientWindow`, opened and mapped or not. Its facts are its app id, title, parent,
size limits, role (Normal, or Dialog through xdg-dialog), colour, unit and processes; `x11` is set only by
the X11 adapter.

    none --get_toplevel--> unopened [id given]
    none --a second toplevel on the same wl_surface--> none [client ended, reason logged]
    unopened --commit--> opened [Opened(facts); at the end of the frame, after the facts of the commit's dispatch, the first configure as the state placed it]
    opened --commit with a buffer--> mapped
    opened --title, app id, parent or dialog hint changed--> opened [at the frame: Changed(facts), Title, or both in one batch, where they differ from the state's]
    opened --commit with changed limits or colour--> opened [at the frame: Changed(facts)]
    mapped --commit with a null buffer--> unopened [Closed(id); a pending change dropped]
    unopened (after an unmap) --commit--> opened [Opened(facts), the same id]
    any --toplevel destroyed--> none [Closed(id)]

Changed keeps placement, selection, keyboard focus, title, `x11` and the process.

The first configure waits for the end of the frame because SDL sets a window's title after its initial
commit, in the same dispatch, and a rule matching the title sends the window down: configured at once, it
was sent the top screen's size and then the bottom's before it answered, and SDL, which waits on the
compositor while it handles a configure, acked the older after the newer and was disconnected (dethrace's
map window).

Tests: `an_xdg_window_is_placed_and_configured_before_its_first_buffer` (opened before the first buffer,
configured at 960×540, its unit identified),
`a_window_a_rule_sends_down_by_the_title_after_its_initial_commit_is_configured_once` (one configure, the
bottom screen's, and the client acking SDL's way stays connected), `an_unmapped_window_leaves_the_state_and_comes_back_on_top`
(unmapped and remapped under the same id), `a_dialog_of_a_window_below_shows_over_it_there_at_its_fixed_size`
(a fixed-size child with its parent), `a_destroyed_window_leaves_the_state_and_the_server` (close),
`a_burst_of_titles_reaches_the_state_once_per_frame`,
`a_wayland_app_id_and_title_change_reach_the_state_in_one_batch_at_the_frame`,
`a_wayland_limits_change_is_reported_once_per_frame`;
`a_toplevel_marked_a_dialog_has_the_dialog_role`; in the state
`presentation_facts_and_colour_do_not_change_placement_or_selection`, `backend_changes_keep_the_placement`,
`stale_identity_facts_cannot_undo_a_placement`, `changed_facts_keep_a_windows_x11_and_process`,
`lifecycle_messages_keep_one_window_and_ignore_late_messages`.

### Clients' processes (clients.rs)

A client is taken in once its process is identified (unit, ancestry, launcher's game), so that it is
answered as its game's from its first request; an X11 window opens once its process is. The read is off
the compositor's thread, since it can block on the process's mmap lock: one thread per process being read,
what asks for a process already being read joining that read. Nothing is cached: a process's unit changes
when ClamShell adopts it.

    asked --the same process asked for again--> asked [joined: one read]
    asked --read--> answered [each that waited: a client taken in, an X11 window given its process]
    asked, a client waiting --its other end hung up--> asked [the client dropped, at the next turn; the read goes on]
    asked --the thread can't start--> answered [no game's, warned]

Tests: `a_games_client_is_answered_as_the_games_once_identified`,
`a_client_gone_or_stuck_while_identified_holds_up_nothing` (two clients of a stuck process share its read),
`asks_for_one_process_share_its_read`, `a_client_hung_up_while_its_process_is_stuck_is_dropped`; wm
`a_window_opens_once_its_process_is_identified`, `a_menu_doesnt_wait_for_its_process_and_a_promoted_one_does`.
A pid reused while its read is under way gets the old process's answer; that needs the pid to wrap within one
read, and is accepted.

An inherited scope (from before a restart) is taken back as an entry only when a window's or a tray
icon's key matches the scope's key; an app id changed alone never gives the scope to another entry. Until
then its windows keep their unit's group and stay usable, selecting a frozen one thaws its scope even
without an entry, and a freezer thread started again replays the scope's state once. Tests: state
`recovery_does_not_assign_a_scopes_control_key_to_a_changed_app_identity`, apply_alloc
`an_unidentified_scope_is_checked_without_allocating_on_later_events`, the randomized test (seed 39 found it).

### Opening focus (session/mod.rs)

On Opened the state decides whether the window comes in front (`Session::opening_focus`).

| Condition at Opened | Result | Test |
|---|---|---|
| a launch waits for its window | in front only if it is that launch's (in its unit, of its entry by mark or process, or a dialog of one), or, for a launcher's game, a dialog of the launcher (a dialog or a window with a parent), whose group is then promoted: in front while the launch waits, not remembered as having been, and back behind once the last of the dialogs that promoted it closed; others open behind | `steams_windows_open_behind_a_steam_games_launch`, `a_launchers_dialog_comes_in_front_while_its_game_starts_and_goes_back_after`, `a_launchers_dialog_answered_goes_back_though_the_launcher_has_other_child_windows` |
| its parent's stack is shown, on either screen | over it, with the keyboard, whatever else waits | `a_dialog_of_the_window_in_front_takes_the_input_while_a_launch_waits`, `a_dialog_of_a_window_below_shows_below_over_it` |
| it has a parent | in front if the parent's program is shown | `opening_focus_respects_launch_intent_and_shown_program` |
| not in a unit of ours | in front | same; `a_window_opens_in_front_as_its_opening_focus_says` |
| the first window of a unit of ours | behind (it waits for the launch's intent) | same |
| a later window of a unit of ours whose program is shown | in front, with the keyboard | same |

A dialog of a window on the bottom screen is placed there over it, with the keyboard
(`a_dialog_of_a_window_below_shows_below_over_it`; the compositor test above checks it with a real
fixed-size child).

### Presentation and geometry (state/presentation/, geometry.rs)

The state gives each window a presentation: a layout (Fullscreen or Centred) and a scale (Fit, Integer,
Stretch, Native). With the Size setting at Default, a main window (no parent, role Normal) fills the
screen: a game's at Fit, any other at Native. Dialogs, utility and splash windows, and windows of a fixed
size that is none of the screen's resolutions or Xwayland's modes are Centred at Native; a fixed size equal
to one of those fills the screen. Size at Fit, Integer or Stretch applies to main windows only.

The compositor configures a window the same way for X11 and Wayland (`geometry::configure`): a fixed-size
window at its size, a Fullscreen one at the screen's area or at its game's resolution (an X11 game at the
mode Xwayland emulates for it), and any other X11 window at its own size clipped to the area, centred in
it; any other Wayland window gets no size (0×0: the client chooses within the bounds, the area, and one
larger is scaled down), and is centred as it is drawn. A Fullscreen window is told it is maximized (xdg
Maximized; X11 _NET_WM_STATE_MAXIMIZED_VERT and _HORZ), so that an app keeps its own bars (a browser's
tabs and address bar), unless its client asked to be fullscreen (xdg `set_fullscreen`, before or after
its first configure; X11 _NET_WM_STATE_FULLSCREEN in the _NET_WM_STATE it is mapped with, or a
_NET_WM_STATE message to add or toggle it): then it is told fullscreen, at the same size and place. A
Centred window is told neither, whatever it asks. Asking to be maximized or not changes nothing and is
answered with the configure the window has. Every client is told server-side decorations (xdg-decoration),
which are none, whatever mode it asks for. Keyboard focus sets Activated. Drawing and input use one
`Geometry` (viewport, origin, scale) per window. A scaled Fullscreen window is fitted by its picture (the surface `picture_surface` picks, such
as Wine's game subsurface), in the picture's own shape when that differs from its place by more than 2 %.
Native never scales up. A press on the black around a top window reaches neither the window nor the Library
behind it.

A Wayland window at a UI scale (`docs/picture.md`, "UI scale") is configured in its own size, its area
divided by the scale and rounded down, with the bounds the same, and shown at the scale: Native shows it at
most at the UI scale rather than at most at 1, and the `Geometry` that draws it gives input in its own
coordinates. Its surfaces, its subsurfaces and popups with them, are told the scale (`Server::prefer_scales`)
as the windows are configured, before the configure that goes with it. Tests: geometry
`a_window_at_a_ui_scale_is_configured_to_its_area_over_the_scale_and_shown_at_it`,
`at_a_scale_that_doesnt_divide_the_screen_a_buffer_drawn_for_it_is_shown_one_to_one`,
`a_dialog_at_a_ui_scale_is_centred_at_it_and_one_too_large_fitted_down`; the compositor's
`a_window_at_a_ui_scale_is_configured_by_it_shown_at_it_and_follows_a_change`,
`a_games_window_is_at_one_whatever_its_ui_scale`, `ui_scale::tests::a_client_without_fractional_scaling_draws_at_the_whole_scale_above`;
`tests/ui-scale.py` below.

What is shown where is placed in one list, the scene (`scene.rs`), front first: the cursor while it
shows, the UI's software surfaces (its overlays and screens, with the part of each shown) and the windows
shown, each with its `Geometry` and whether input reaches it (not the overview's on the top screen, which
the overlay's cells take); a window's popups and subsurfaces are drawn and hit with it. Drawing makes its elements from it; `hit`, frame callbacks and presentation feedback, popups and
idle inhibition read the windows' places from it. Each reader asks for it to be placed (`Server::place`),
and it is placed again only when what it is placed from changed: the state's revision, the windows as
their clients left them (`windows_epoch`: any commit, a window added, bound or gone, a resize), the
screens' areas for windows and the overlays' areas; otherwise asking costs a comparison, and the cursor's
place, which goes by time and is redone on every ask. The list is kept, so placing allocates nothing once
it has held the most there have been. In debug builds each read of a window's place is compared with a fresh placement and panics
on a difference, so a stale scene fails the tests and the nested harness. Tests: the whole compositor
suite and `tests/nested-compositor.py` run with the check; `the_overviews_cells_are_targets_in_place_of_the_arrows`
(the overlay's cells are the compositor's, unmoved by the burn-in drift),
`placing_again_with_nothing_changed_does_nothing` (a commit, a state event, an overlay drawn anew and a
resize each place it once), `an_idle_turn_places_and_configures_nothing`. The windows are synced
(configured, given their outputs, the keyboard's focus set) once per turn, at its end, and otherwise only
where the order needs it: after a press before its button or touch
reaches a client; input places the scene first, so that a touch in the dispatch of a commit that moved its
window lands on it where it is now (`a_touch_right_after_a_resizing_commit_lands_on_the_new_geometry`). The
configures and outputs are told again only when the state, the windows or the areas changed
(`Server::configure_windows`).

    window --role or limits Changed--> the same place and selection, a new presentation [configure]
    filling window, maximized --set_fullscreen, or _NET_WM_STATE add/toggle FULLSCREEN--> fullscreen [configure]
    filling window, fullscreen --unset_fullscreen, or _NET_WM_STATE remove/toggle FULLSCREEN--> maximized [configure]
    centred window --set_fullscreen or unset_fullscreen--> the same [the configure it has]
    window --moved below or above--> a new area [configure to it; until the client answers, its old buffer is fitted]
    window at UI scale s --the setting changed, or moved to the other screen--> at s' [its surfaces told s', then configure to its area over s'; its old buffer shown at s' until it draws again]
    surface made --part of a Wayland window--> told the window's scale | --of no window yet--> told its client's entry's on the top screen | --Xwayland's--> told nothing

Tests: in the state `dialogs_and_fixed_windows_are_centred_and_games_fit_ignored_sizes`,
`a_game_window_fixed_at_its_screens_mode_fills_the_screen`,
`a_size_shows_main_windows_as_it_says_whatever_their_size_but_not_dialogs`; geometry
`fitting_preserves_aspect_and_uses_the_same_inverse_for_input`,
`native_size_is_sharp_and_oversized_fixed_windows_scale_down`,
`a_fullscreen_game_at_a_lower_resolution_is_configured_to_it_and_scaled_up`,
`a_fixed_window_is_configured_to_its_size_centred_however_large`,
`a_centred_window_keeps_its_own_size_within_the_area_and_an_unknown_one_is_the_clients`,
`an_emulated_mode_is_configured_only_when_fullscreen`,
`a_filling_window_is_told_maximized_unless_it_asked_for_fullscreen`,
`a_mode_stretched_over_the_screen_keeps_its_shape`,
`integer_scaling_shows_the_largest_whole_multiple_of_the_picture`,
`a_picture_in_part_of_its_window_is_what_is_fitted`; the compositor's lifecycle test above (a client that
stops acknowledging configure is fitted below at once), `a_centred_wayland_window_chooses_its_own_size`; told maximized or fullscreen, the compositor's
`an_app_is_maximized_and_fullscreen_when_it_asks`,
`a_window_asking_for_fullscreen_before_its_first_configure_is_configured_so`,
`a_client_is_told_server_side_decorations`, X11's
`a_window_is_maximized_and_fullscreen_when_it_asks` (the messages; our own setting of _NET_WM_STATE isn't
read back) and `the_state_a_window_is_mapped_with_says_whether_it_asks_for_fullscreen`. The activated state, and the black
around a window, are checked by `tests/nested-compositor.py` (real pixels above, below, on return and at
Home; X11 fixed-size and transient windows centred on black). `tests/picture-scaling.py` checks that test
games (Wine's subsurface and viewport, SDL 3 on Wayland and on X11, at the desktop's size and at a lower
mode) fill the top screen at each Resolution, Scaling, anti-aliasing and Sharpen setting.

### The presentation cache (windows.rs)

Each window keeps what the state says of it (`Shown`: presentation, clarity, curve, HDR peak, frame rate
cap). Placing the scene (`refresh_shown`, first thing in `place`) reads it again only when Core's state
revision changed, which every applied event does, the UI's own included; so the windows are never placed by
an old presentation, and frames, configures and hit tests read the cached values.

    cached at revision r --an event applied--> stale --the scene placed--> cached at r+1

Test: `a_windows_presentation_is_worked_out_again_only_when_the_state_changes` (ten repeated syncs keep the
revision; a role changed to Utility gives Centred, back to Normal Fullscreen).

### Titles (windows.rs, server.rs)

A title request of an opened Wayland toplevel marks it dirty. `Server::frame`, run once per composed frame
by both hosts (and on each frame turn on DRM with both screens off), sends one Title per dirty window whose
title differs from the state's. A title set before Opened comes with Opened's facts.

    clean --set_title--> dirty
    dirty --frame, the title differs--> clean [Title]
    dirty --frame, the same title--> clean
    dirty --unmap--> clean

Test: `a_burst_of_titles_reaches_the_state_once_per_frame` sends 101 titles in one
dispatch and then 100 identical ones, and finds one Title record in the event ring and the last title in
the state.

### Viewports (protocols.rs, handlers.rs)

Both hosts offer wp_viewporter. A source rectangle crops the buffer after its transform and scale; a
destination sets the surface's logical size, which presentation and hit testing use. Destroying the
viewport restores the buffer's size at the next commit. An invalid request is a protocol error that ends
its client. Viewports add no facts to the state.

    buffer size --a destination committed--> destination size
    destination size --viewport destroyed, commit--> buffer size

Test: `viewport_destination_drives_geometry_and_destroy_restores_buffer_size` (a 640×480 buffer at scale 2,
a cropped source, a 600×400 destination, then 320×240 after destroy; the centre's hit coordinates; one
state window throughout). A game's picture subsurface stretched by a viewport:
`a_picture_in_part_of_its_window_is_what_is_fitted` and `tests/picture-scaling.py`.

### Window colour facts (state/colour.rs, compositor/colour/)

A window's colour is the parametric description committed through wp_color_management on the surface
holding its picture, else on its toplevel: primaries (named or CIE xy), transfer function, luminances,
and optionally the mastering primaries and luminance, MaxCLL and MaxFALL. The DRM host describes each
screen by the device profile's panel colour, with unknown luminance left unset; the nested host by its
host's preferred description, as PQ when the host takes HDR. The picture's pipeline is in `picture.md`.

    window --a commit with a new description--> the same placement, selection and focus [Changed(facts) at the frame]
    window --Changed with the same facts--> unchanged

Tests: in the state `presentation_facts_and_colour_do_not_change_placement_or_selection` (repeated facts
too), and the randomized test (window fact changes include colour); in the compositor
`parametric_descriptions_are_double_buffered_and_preferred_information_is_available`,
`an_invalid_colour_request_disconnects_its_client_without_ending_the_server`,
`each_screen_is_described_as_its_panel_and_the_top_is_preferred`,
`clients_are_told_the_hosts_headroom_not_the_contents_volume`, and the conversion tests in
`colour/math.rs` (white points within 5e-4 in x and y are one: `white_points_match_within_their_precision`).
A description reaches the final pass as uniforms, its program chosen by its kind of
transfer function alone: a client setting a new description at each commit compiles nothing
(`clients_descriptions_share_a_program_per_kind_of_transfer`; `a_surface_drawn_straight_is_the_final_pass`
checks the uniforms' arithmetic on the GPU against the CPU's, for exponents, primaries and luminances). `tests/nested-compositor.py` checks that a surface's colour reaches the window's facts in
the exported event ring, and PQ, linear and SDR pixels from an EGL client.

### A client's failure (server.rs, render.rs, clients.rs)

    client --a duplicate toplevel role, or a popup that can't be tracked or configured--> ended [protocol error, reason logged]
    client --its buffer fails to import while drawing: a shared-memory pool it shrank under us--> ended [reason logged; the frame goes on]
    client --its buffer fails to import while drawing, for our reasons (the GPU's memory, a context lost in a recovery)--> the surface not drawn this time [a warning once for the surface, then debug; tried again at the next drawing]
    client --a dmabuf fails to import--> failed [logged]; --more than 64 imports pending--> invalid_format ends the client
    surface --its colour can't be drawn (primaries without a matrix to BT.2020, a final-pass program the driver refuses)--> drawn as sRGB [a warning once for the surface; the screen's composition goes on]
    client --protocol error--> gone [warn]; --disconnects--> gone [debug]

Other clients' windows and the event loop go on. Under the nested host a renderer or host window error
ends the session (there is nothing left to show on); on DRM a failed compose is logged and the loop goes
on.

Tests: `a_protocol_error_disconnects_only_its_client` (a duplicate role on a second connection; the healthy
client's title still changes afterwards), `a_dmabuf_that_fails_to_import_is_failed_and_its_client_stays`,
`a_buffer_refused_for_our_reasons_leaves_its_client_connected` (the refusal and which errors are the
client's), `a_refused_x11_buffer_leaves_xwayland_connected`, `a_surface_whose_colour_cant_be_drawn_is_drawn_as_srgb`. A real failed import while drawing is not
induced in a test.

### The window event ring and its replay (trace.rs)

Core's observer records events before they are applied and can't change the state. The ring keeps the last
256 window inputs: window events (a `WindowBatch` as one record), Home, HomeTap, HomeHeld, the window
chords (down, up, previous, next, close, quit, bottom view), and PadActive when it gives the keyboard back
to the top window. Each record has a sequence number, both clocks, and the selection before it (top,
bottom, keyboard, the number of windows).

    n < 256 records --a window input--> n+1
    256 records --a window input--> 256 [the oldest dropped]
    any --another event--> unchanged
    any --`clamshell ctl window events FILE`--> unchanged [DumpWindowEvents: the ring, the final selection and the windows, written as JSON at mode 0600 by a worker; success or failure logged]

`Recording::replay` applies the recorded clocks and inputs to a state fixture with the same library, rules
and launch context, checks each selection before an input and the final one, and reports the first
mismatch by its sequence number. A ring that wrapped needs a fixture as it was at its first record.

Tests: `recorded_window_batches_and_chords_replay_through_state` (a batch as one record, the JSON's round
trip, mode 0600, a write failure, a mismatch, replayed windows, title and focus),
`the_ring_keeps_only_the_last_256_window_inputs`,
`dumping_window_events_is_one_backend_effect_without_changing_windows`,
`the_window_event_dump_command_keeps_the_requested_path`; the randomized test generates the event.
`tests/nested-compositor.py` exports the live ring and checks it (at most 256 records, window inputs, an
empty final selection, X11 title changes and colour facts in it); the VM suite reads the windows from the
same export.

## Input in the compositor (compositor/, system/input/pad/)

Both hosts pass Smithay's input events to `Server::input` (`input.rs`): the nested host its winit window's
(absolute pointer positions, each touch event ending a frame), the DRM host libinput's on the seat
(relative mouse motion, libinput's own touch frames). An absolute device's position is placed in the scene
by its host: the nested window covers the whole scene; on DRM a touchscreen or tablet goes on the screen the
device profile names it on (an unnamed touchscreen on the profile's catch-all, anything else on the top
screen), turned back from the panel's mounting. DRM turns on tapping for ClamShell's virtual touchpad.
Every input event counts as the compositor's input for idle.

Tests: `a_turned_panels_corners_reach_the_screens_corners`,
`an_input_device_is_on_the_screen_the_profile_names_it_on`,
`a_device_is_named_by_its_ids_and_its_name_with_underscores`. The VM suite (DRM host) drives a virtio
multitouch screen and checks `touchpad` and `keyboard_points` (a tap clicks, a finger moves the pointer).

### Scrolling (input.rs)

A scroll goes to the window under the pointer (else to ClamShell's view there, one notch a non-zero
event). On the DRM host, a two-finger scroll (libinput's finger source: ClamShell's touchpad and a
touchpad plugged in) takes the direction of `Setting::Scrolling` in force, as the state last sent it
(`Compositor::Scrolling`, the program in front's, overridable per runner and entry): natural (the
default) turns the amounts round and tells the client the motion is inverted
(`wl_pointer.axis_relative_direction`), reversed passes them as libinput gives them. A wheel, a
continuous source and the nested host's scrolling (the desktop's own direction) are passed as they come.

    finger scroll --amount on an axis--> the client gets axis_source finger, the amount (turned round when natural), frame
    finger or continuous scroll --zero amount on an axis (the fingers lifted)--> axis_stop on that axis, frame
    wheel --steps--> axis_source wheel, axis_value120, the amount, frame

The stop is what GTK, Qt and Firefox start kinetic scrolling from. X11 has no such event, so an X11 client
under Xwayland gets the scroll but no fling.

Tests (tests/pointer_tests.rs):
`a_finger_scroll_reaches_the_window_with_its_source_and_stop_in_the_settings_direction` (the exact events,
natural and reversed, and a wheel), `a_desktop_hosts_finger_scroll_keeps_its_direction`. libinput's finger
source for the virtual touchpad: on the device.

### Touch contacts (touch.rs)

Up to 32 contacts, each a slot with a target fixed at its down: a client surface (with the window's
geometry and the surface's origin), a UI screen, or nothing. Each slot keeps its own surface, so both
screens can be touched at once. Every down, motion and up hides the cursor (unless the second screen
points, see The cursor); a down also dismisses menus
outside the window touched (see Popup menus).

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| none | down on a target of the screen's overlay as last drawn (`Core::press_overlay`) | ignored | the target acts once: a Home arrow switches the window, a notification is tapped, its close mark dismisses it | `touching_a_home_arrow_switches_once_and_consumes_home_release`, `touching_a_notification_taps_it_and_its_close_mark_dismisses_it` |
| none | down on a mapped, visible window's surface (not the black around it) | client | `WindowEvent::Activate`; wl_touch down in surface coordinates | `touch_contacts_keep_independent_surfaces_and_native_coordinates` |
| none | down on the bottom screen's UI, the bar over a window below included | UI (bottom) | Core press; keyboard focus kept | same; `a_text_field_opens_the_keyboard_and_takes_its_characters_as_text` |
| none | down on the top screen's UI (no top window) | UI (top) | `KeyboardFocus(None)`; Core press | GAP |
| none | down on black | ignored | — | `touch_contacts_…` |
| any | down on a slot already active | every contact cancelled, then the down as above | as cancel | GAP |
| any | down with 32 contacts active | unchanged | ignored (debug) | GAP |
| client | motion | client | wl_touch motion through the transform of its down, across screens too | `touch_contacts_…` |
| UI | motion | UI | Core move, in its first screen's coordinates | VM `two_fingers` |
| client or UI | up | none | wl_touch up, or Core release | `touch_contacts_…` |
| ignored, or an unknown slot | motion, up | unchanged | — | `touch_contacts_…`, `touching_a_home_arrow_…` |
| any | the host's cancel; the nested window losing focus; a resize; a client contact's window hidden or unmapped or its surface gone (checked at each window sync) | none | Core cancels the UI's presses; each client contact's position is sent again, then wl_touch cancel, so a finger that hasn't moved is cancelled too | `touch_contacts_…` (cancel, Home hiding the client), `x11_popups_share_parent_scaling_keep_tooltips_passive_and_cancel_dismissed_contacts`; the nested focus loss and libinput's cancel: GAP |

A wl_touch frame goes out only when something was sent since the last one (`touching_a_home_arrow_…`
checks that none is left pending). Real touchscreens: the VM suite (`two_fingers`: a slide goes on while
another finger taps a tab) and the device.

### Keys and text input (input.rs, keyboard.rs)

A key from a keyboard passes the compositor's filter before the focused client sees it, on both hosts:

| Key | Effect | Test |
|---|---|---|
| F12 down, up, on a desktop host (nested) | `HomeHeld(true)`, `HomeHeld(false)` and `HomeTap`; not passed on. On the device it reaches the window as any key | GAP (by hand) |
| Ctrl+Alt+F1 to F12 | DRM switches to that VT; nested ignores it; not passed on | on the device |
| F11, F10 down, on a desktop host (nested) | `Device(WindowDown)`, `Device(WindowUp)`; not passed on | GAP |
| another key, with no keyboard focus in the state | to ClamShell's screens as the pad (`focus::desktop_key`: arrows, Enter, ...); not passed on | `desktop_keys_stand_for_the_pad` (the table) |
| another key | to the focused surface | the nested X11 focus checks |

Text input is Smithay's text-input-v3; the compositor is the seat's input method, so no input method
process is needed.

    inactive --the focused client enables and commits--> active [TextInput(true); the state raises the keyboard tab]
    active --disabled, or the active text input destroyed--> inactive [TextInput(false); the state goes back from the tab]
    any --the seat's keyboard focus changes--> [TextInput(false)]

The state's side: `a_text_field_brings_up_the_keyboard_and_back`,
`a_text_field_done_leaves_an_editor_on_the_keyboard_open`,
`a_text_field_doesnt_take_the_screen_from_an_open_editor`,
`a_keyboard_a_text_field_brought_up_isnt_saved_as_the_tab`.

When an on-screen key is typed (the UI's press machine, `ui/input/press.rs`): its Down shows it pressed as
the finger lands, and it is typed (`Activate`) at the lift for a tap, or once the finger has stayed on it
`KEY_HOLD` (150 ms), within `POINT_START`, for a hold; a finger moving past `POINT_START` before then points
and types nothing, and a held key never points. The pad's A (and a desktop's Enter) types a key as it goes
down. A modifier or Caps isn't typed: a tap latches, `LONG_PRESS` locks, as before. Tests (ui
`press::tests`): `a_tapped_key_is_typed_at_the_lift`, `a_drag_from_a_key_points_and_types_nothing`,
`a_held_key_is_typed_after_key_hold_and_held_until_the_lift`, `one_key_held_while_another_is_tapped`,
`a_modifier_held_still_locks_at_the_long_press`, `the_pads_a_types_a_key_as_it_goes_down`. `clamshell ctl
tap key` and `type` let each key go after its tap (`typing`).

An on-screen key goes to an open editor, the keymap's capture, or by `State::top()` the Library's find (its
list or a pick, not the edit mode, Device or Setup: nothing) or the window in front as
`Compositor::Key(stroke)`, held down until its `Up` gives `Compositor::KeyUp(key)`, each finger's key on its
own (up to `TYPED`, 4; one more lets go of the first); a repeat while held sends `Key` again (state
`a_key_typed_into_a_window_is_held_until_let_go`). `Server::stroke` carries it out:

- no client has the seat's keyboard: nothing;
- a printable character without Ctrl, Alt or Super, with a text input active: `commit_string` of the
  (shifted) character, then `done`, again for each repeat;
- otherwise: the modifiers down (Ctrl, Alt, Super, Shift), then the key, held as on a real keyboard: up at
  `KeyUp`, then the modifiers in reverse order, but no sooner than `KEY_HELD_AT_LEAST` (100 ms) after it went
  down, so a game that reads the keys' state once a frame sees a tap (a release waiting is a deadline of the
  loop's). The same key again while held is a repeat and sends nothing: the client repeats a held key from
  `wl_keyboard`'s repeat info. Pressed again while its release waits, it goes up first. The keys come from a
  keyboard source of their own, through the seat's one keymap, so a key held on a real keyboard stays held
  and the client is never sent another keymap; these keys skip the filter above, so an on-screen F12 reaches
  the client;
- a modifier alone, Caps, F13 and above, or a key with no keycode: nothing (debug).

Touching the bottom screen's UI keeps the client's keyboard focus. Tests (tests/keyboard_tests.rs):
`the_bottom_keyboards_strokes_reach_the_focused_client_as_keys` (modifier order, keys before enable, a
physical Shift kept, F12 delivered, one keymap), `an_on_screen_key_is_held_until_let_go_and_at_least_its_least_time`
(held between down and up, the least time, a repeat not pressed again, two keys at once), `a_text_field_opens_the_keyboard_and_takes_its_characters_as_text`
(commit strings and serials, focus kept on a touch of the bottom UI),
`a_text_field_deactivated_closes_the_keyboard_and_characters_are_keys_again` (keys after disable, the tab
given back), `home_takes_the_keyboard_from_a_text_field_and_closes_the_keyboard` (silence after Home). `tests/nested-compositor.py`: an X11 client receives whole strokes, a no-input
client none; the VM suite's `keyboard_points` types into foot.

The desktop's Enter goes the way the pad's A does, after the targets and modes are brought up to date,
each keeping its own source: a release ends its own source's press even if a mode came or went meanwhile
(views `enter_refreshes_targets_when_a_menu_opens_before_the_next_frame`,
`enter_releases_its_original_press_when_a_mode_appears`).

### Idle and inhibitors (idle.rs)

The state: the last input's time, whether an inhibitor is in effect, and the last report. An
idle-inhibit-v1 inhibitor is in effect while its surface has a buffer and its root (through subsurface and
popup parents) is a mapped, visible window. Each inhibitor counts on its own, kept as one entry per
surface with a count, so any number of them on a surface costs one entry to walk; those of dead surfaces
are dropped. It is checked each turn of the loop, and only changes go to the state's idle machine (Idle and
sleep, above); the loop sets no wake of its own for the 10 s, so quiet is reported at the first turn after
them.

    input --10 s (NOTIFY_AFTER) without input, no inhibitor in effect--> quiet [Idle(CompositorQuiet)]
    quiet --input from the host--> input [Idle(CompositorInput)]
    quiet --an inhibitor comes into effect--> input [Idle(CompositorInput)]
    inhibited --the last inhibitor in effect destroyed, hidden, unmapped or dead--> input, the 10 s counted from now

Tests: `quiet_input_and_inhibition_report_only_transitions_and_restart_the_timeout`,
`inhibitors_count_individually_and_only_mapped_visible_surfaces_keep_idle_off`, and the state's
`the_compositor_holds_idle_off_while_it_sees_input_or_an_app_asks`. The screens' power follows the state's
`Compositor::Outputs`: DRM turns them off and on
(`a_screen_turned_on_is_drawn_whole`); the nested host ignores it.

### The pad's activity watch (state/lib.rs, sync.rs; system/input/pad/)

The watch is armed while there is a top window without keyboard focus. Sync sends `PadActivity(watch)`
when it changes; the pad thread keeps the value and gives it to player 1's router of each run. Only
player 1's input counts.

    disarmed --keyboard focus leaves the top window--> armed [PadActivity(true)]
    armed (router) --route Game; a button down or an axis past ±4096, outside Home's chords--> disarmed in the router [PadActive]
    any --pad input on ClamShell's screens--> [PadActive]
    state: PadActive with the top window unfocused --> the top window focused [PadActivity(false)]; otherwise nothing

Tests: `game_activity_is_reported_once_per_keyboard_focus_loss`, `game_activity_is_an_axis_past_a_threshold`,
`pad_activity_returns_keyboard_focus_to_top_without_moving_windows`,
`keyboard_focus_is_independent_of_both_screens_selected_content`, and the randomized test (the watch is
"the top window unfocused" after every event). Arming again after the controller comes back: GAP.

### The gyro's stream (state/sync.rs; system/input/pad/mod.rs)

A gyro that streams wakes the device hundreds of times a second (the Thor's sensor hub at 200 Hz), so it
is open only while something uses it. The state wants it open while the screens are on and a player's
keymap in force maps the gyro to the pointer or a stick in any layer (`Keymap::uses_gyro`), player 1's
only while the game has the pad (`sync::gyro_wanted`). Which player the gyro goes with is the pad
thread's, so any player's keymap counts. Sync sends `Gyro(wanted)` when it changes, after the keymaps and
the route; the pad thread starts closed, and a restarted one is sent it again.

The pad thread opens it for a keymap (`Command::Gyro(true)`) or for a calibration in progress
(`CalibrateGyro` opens a closed gyro before asking its player's router), and closes it when neither uses
it, after each turn, logged once each ("pad: the gyro opened, for <why> (<source>)", "pad: the gyro
closed, not used"). Closing drops the source (the sensor hub's Drop stops its stream); opening looks for it
again as at a controller's coming.

    closed --Gyro(true), or CalibrateGyro--> open [found: logged; none found: logged, not looked for again until the controllers or the input devices change or it goes out of use]
    open --Gyro(false) with no calibration in progress, or the calibration ending with Gyro(false)--> closed [its player's router told: a stick it moved goes back, its next sample starts afresh]
    open --Sleep--> closed for sleep --Woke--> open again if still in use
    state: wanted --the Library in front (route Ui), the keymap no longer mapping it, the screens off--> not wanted [Gyro(false)]

Tests: `the_gyro_is_open_while_a_game_using_it_has_the_pad`, `a_keymap_without_the_gyro_leaves_it_closed`,
`the_gyro_in_another_layer_counts`, `a_restarted_pad_is_sent_the_gyro`, the randomized test (the gyro sent
is the one wanted after every event); system `the_gyro_closes_once_it_is_no_longer_wanted`,
`a_calibration_keeps_the_gyro_open_until_it_ends`, `a_gyro_calibration_without_a_gyro_is_answered`.
Opening a real source, and sleep: VM `gyro_sleep` (an evdev motion sensor); the sensor hub on the device.

### The controllers' rate while the screens are off (state/sync.rs; system/input/pad)

The Thor's controller MCU reports the pad 125 times a second, at rest too, and each report wakes a CPU:
with the screens off on battery, the device drew 411-525 mW with its driver bound against 340-369 mW
unbound, its CPU cluster in its deepest idle state 12-19% of the time against 77%. linux-thor's rsinput
has an `idle` attribute (thor-0009): at 1 the MCU reports every 50 ms. So the state wants the
controllers slow while the screens are off (stage Off or Asleep: by time, the Screens off button, the
lid), and a button still wakes the screens, at most 50 ms later. Sync sends `PadIdle(wanted)` when it
changes, after the screens' power and before `Sleep`, so going off and to sleep in one event the pad
isn't written to while the system suspends; a restarted pad thread is sent it again. The pad thread starts
at the full rate.

The pad thread keeps the rate (`Command::Idle`) and writes it to each controller taken that has the
attribute (`device::IdleRate`: `/sys/class/input/eventN/device/device/idle`, writable by the power group
through thor-system's udev rule), when it changes and as a controller is taken, so one left slow by an
earlier ClamShell runs at its full rate again. A failed write is logged at warn, with what it leaves.

    state: full --the screens off (Off, Asleep)--> slow [PadIdle(true)]
    state: slow --the screens back (input, the lid opened, Resumed)--> full [PadIdle(false)]
    state: any --Restarted(Pad)--> as wanted [PadIdle(wanted)]
    pad: Idle(idle) --> each controller with the attribute written; kept for those taken later
    pad: a controller taken --> the attribute written with the rate kept [the grab's log line says "slower with the screens off"]
    pad: a write fails --> warn ("it reports at its full rate with the screens off", or "it may report at its slow rate")

Tests: `the_controllers_report_slowly_while_the_screens_are_off`, `the_screens_go_off_before_the_device_sleeps`
(the order), `a_restarted_pad_is_sent_its_keymap_route_and_settings`, the randomized test (the rate sent is
the one wanted after every event); system `the_idle_attribute_is_found_on_the_input_devices_device_and_written`,
`the_idle_rate_is_kept_for_the_controllers_taken_later`. The MCU's rate, a button waking the screens while it
is slow, and the udev rule: on the device (`/proc/interrupts`' `qcom_geni_serial_uart2` count, about 19/s
with the screens off and 125/s on).

### Popup menus (popup.rs)

A menu belongs to its root toplevel and never becomes a window of the state. The state: at most one menu
(its window and grab chain). X11's menus are under X11.

| From | Event / condition | To | Effects |
|---|---|---|---|
| none | a grab on this seat, the root keyboard-focused and visible | menu | the pointer grab installed before the keyboard grab (replacing a parent's pointer grab releases its keyboard grab, so the other order would release the submenu's); keyboard focus to the popup |
| none | a grab on another seat, or the root unfocused or hidden | none | `popup_done` |
| none | the root missing or not a window of ours; a popup that can't be tracked or grabbed | none | client ended, logged |
| none | the seat holds another grab | none | chain dismissed |
| menu | a submenu's grab | menu | the same chain; focus to the submenu |
| menu | a submenu destroyed | menu | focus back to its parent popup |
| menu | the last popup destroyed | none | focus back to the toplevel |
| menu | a press (touch, or a first pointer button) outside the root window | none | dismissed, grabs released, then the press routed |
| menu | Home; keyboard focus to another window; the root hidden, unmapped or destroyed | none | dismissed, grabs released; Home still clears focus and shows the Library |

Tests (tests/popup_tests.rs; each checks one window in the state throughout and none while unmapped):
`opening_a_menu_releases_the_pointer_capture_and_takes_the_keyboard` (hit coordinates and focus, a menu
releasing a pointer lock), `a_touch_outside_a_menu_dismisses_it_and_gives_back_the_keyboard`,
`home_dismisses_a_menu_and_takes_the_keyboard_from_its_window`,
`a_submenu_destroyed_leaves_its_parent_menu_the_grab` (a submenu keeping its live keyboard grab, which pins
the order, and giving focus back to its parent), `unmapping_a_menus_window_dismisses_the_menu` (the parent
unmapped and mapped again). Another seat, a conflicting grab and focus moved to
another window: GAP.

### The cursor (cursor.rs)

    hidden --pointer motion (absolute or relative)--> visible [the loop woken at the 3 s deadline]
    visible --3 s without motion--> hidden
    visible --touch down, motion or up; the nested window losing focus--> hidden
    any --the state's shows_pointer (the second screen pointing, always in the touchpad tab, and on)--> visible, until it ends, whatever the motion and touches

A mouse and the pad mouse are the same relative motion: shown while they move and for 3 s after. While
pointing it shows throughout, so a finger lifted from the touchpad leaves it in sight.

It starts hidden. Its image (`effective_cursor`): none while the pointer is locked; the client's request
(wl_pointer.set_cursor or cursor-shape-v1: Named, a theme image; Hidden, nothing; Surface, the client's
cursor tree at its hotspot, with frame callbacks) while a client has pointer focus and the pointer is over a
window (or a button grab holds a visible one); the theme's default otherwise (ClamShell's UI, a window
Home hid), and for a dead cursor surface. A cursor surface whose import fails ends its client and the
default is drawn. Smithay ignores a request with an older enter serial. Theme images come from
`XCURSOR_THEME` at the size nearest `XCURSOR_SIZE` (24 by default), loaded once per icon; a missing icon
tries "default", then a built-in arrow (logged). Animation follows the frames' delays and wraps, skipping
zero-delay frames (all zero: the first frame). Both hosts draw it above everything with the same code; the
nested host hides its window's own cursor.

Tests: `motion_shows_the_cursor_and_touch_or_three_seconds_without_motion_hides_it`,
`cursor_animation_wraps_and_zero_delay_images_do_not_stall_it`,
`cursor_requests_keep_hotspots_ignore_old_serials_and_release_on_home` (named, hidden, a surface with its
hotspot, an old serial ignored, touch hiding it, a client's hidden cursor kept hidden while pointing,
Home, the cursor surface destroyed), `the_cursor_stays_shown_while_the_second_screen_points_whatever_the_touches`.
`tests/nested-compositor.py`, with a virtual pointer in its sway: the cursor drawn into the scene, the
damage at its old and new places, the themed cursor after leaving a client, hidden after 3 s and shown
again by motion.

Its images are prepared before a backend starts: every named shape read once at its nearest requested
size, a missing one replaced by the built-in image; drawing uses only prepared images and their uploaded
textures, never a theme lookup, and an unexpected missing shape uses a logged in-memory fallback
(`uncommon_shapes_are_prepared_before_drawing_and_keep_only_the_requested_size`,
`missing_prepared_images_have_a_builtin_fallback_without_any_file_lookup`; the nested test checks the
cursor's drawing, damage and hiding).

### Xdg activation (activation.rs)

A token is tracked only if it carries a serial of this seat no older than the keyboard's last enter, the
state's keyboard focus is a mapped window of the requesting client, which also has the seat's keyboard,
and its source surface, if any, is that client's. Otherwise the client still gets a token, which grants
nothing.

    tracked --5 s old--> removed at the next turn of the loop
    tracked --the seat's keyboard focus becomes none (Home, the Library)--> every token removed
    tracked --an activation request--> removed; if it was under 5 s old, the state has a keyboard focus and the surface is a window of the state: WindowEvent::Activate and a window sync

Activation follows the state's ordinary selection: it never moves a window between the screens, and Home
settled in the same dispatch wins. The token's app id is not used. A refusal is not a protocol error.

Tests (tests/activation_tests.rs): `a_token_needs_the_focused_clients_own_recent_input_serial` (missing
and old serials, another connection borrowing the serial), `home_voids_a_token_and_an_activation_in_flight`
(Home before the seat's sync at creation and at redemption), `a_token_activates_its_window_once` (success,
reuse), `an_expired_token_is_refused_and_dropped` (expiry before pruning),
`a_token_for_a_surface_of_no_window_does_nothing` (an unknown surface),
`activating_a_window_below_gives_it_the_keyboard_and_leaves_it_below`,
`a_token_for_a_window_unmapped_meanwhile_does_nothing` (an unmapped target); the state's activation tests
pin the effects.

### Relative pointer and constraints (pointer.rs)

The relative-pointer and pointer-constraints globals exist only when the host gives relative motion: DRM
does (libinput's mice, the virtual touchpad); the nested host doesn't, since winit in the pinned Smithay
gives absolute motion only.

- Relative motion, while captured or on DRM: a relative event to the surface with pointer focus, both
  deltas divided by the window's scale; the cursor moves by it unless locked, kept within a confinement.
- Relative motion on an absolute host, not captured: to the client only.
- Absolute motion: ignored while captured; otherwise it places the cursor.

Motion never changes the state. Capture is settled each frame:

    free --relative host, host focused, no menu (xdg or X11), the pointer over a live surface with pointer focus of the keyboard-focused window, a constraint whose region holds the pointer, the host takes the mode--> locked or confined [constraint activated]
    free --the host refuses the mode--> free [a fatal protocol error to that client, flushed; the session goes on]
    locked or confined --host focus lost, a menu opened, the surface dead, keyboard focus moved, the window hidden or unmapped, its geometry changed, the constraint destroyed or inactive, the region no longer holding the pointer--> free [constraint deactivated; a persistent one may activate again, a one-shot one not]
    captured --the host can't release it--> session ends (logged)

Locked, the cursor stays put and hidden; confined, a step outside keeps whichever axis stays inside.
Cursor position hints are not applied. DRM captures by itself and never refuses.

Tests (tests/pointer_tests.rs; each checks the exact sequence of host modes):
`a_relative_only_device_moves_the_free_cursor`, `a_locked_pointer_stays_put_and_its_motion_goes_to_the_window`
(scaled deltas, 100 events without a state revision, the cursor fixed and hidden),
`unmapping_ends_a_lock_and_a_persistent_lock_resumes_once_mapped_again`, `a_lock_destroyed_frees_the_hosts_pointer`,
`a_confined_pointer_stays_in_its_region_until_home`,
`a_confinement_resumes_with_the_keyboard_and_ends_when_its_region_leaves_the_pointer` (region commits),
`a_oneshot_lock_ends_with_the_hosts_focus_and_does_not_come_back`,
`a_capture_the_host_refuses_disconnects_its_client_not_the_session`,
`a_host_that_cannot_release_capture_ends_the_unusable_session`, and the popup test
`opening_a_menu_releases_the_pointer_capture_and_takes_the_keyboard` (a menu releases a lock). `tests/nested-compositor.py` checks that the nested host offers
no capture. A real mouse's relative motion: on the device.

- The free pointer's absolute position (the nested window's) is clipped to the scene both screens make,
  adjacent with no gap at their seam, on resize too. Relative motion (a mouse, the pad mouse, ClamShell's
  touchpad) keeps it on the top screen: the second screen is touched, and lies below the top one on the
  device but to its right in the scene, so a pointer there could only come back sideways; one put there
  by an absolute position comes back to the top screen's edge with the next relative motion. Nothing
  else puts the pointer on the second screen (no warp; touch doesn't move it), so a window moved there is
  touched, not pointed at. Relative motion goes to the client before the clipping, so a game gets
  the whole accelerated and raw deltas; a lock keeps its position, a confinement its region. Tests:
  `relative_motion_keeps_the_cursor_on_the_top_screen_and_brings_it_back_from_the_second`,
  `clipping_the_cursor_does_not_clip_relative_motion_sent_to_a_client`.

## Frames, buffers, screenshots and the clipboard (compositor/)

Two hosts show the scene: the DRM host (`drm/`) on the device's screens, and the nested host
(`nested.rs`), a winit window on a desktop that redraws at each of the desktop compositor's frames. The
protocol tests (`tests.rs`, `tests/*.rs`) run real clients over a socket pair against a `Server`;
`tests/nested-compositor.py` runs the nested host in a headless sway, with software rendering, or with
`--gpu` on GLES and hardware EGL (vkcube needed too).

### Frame pacing (pacing.rs, frames.rs, drm/)

Each window has its `Frames`: `fresh` (a new buffer committed to its root or desynchronised child and not yet shown), a
ring of the times of its last 256 frames shown, and, under a frame rate cap, when its next frame callback
is due. Each surface notes the commit drawn into the frame queued for its screen and the commit last
shown; the nested host notes both right after a submission, the DRM host the first when it queues and the
second at the flip.

The cap is the `FpsCap` setting of the window's running entry, when not 0 (`State::window_fps_cap`). A
capped launch gets `MESA_VK_WSI_PRESENT_MODE=fifo` and `vblank_mode=3`, so the game waits for the callbacks
the compositor paces (`a_windows_fps_cap_is_the_one_set_for_its_program`,
`a_capped_game_is_launched_presenting_in_fifo`).

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| shown | a new buffer committed to the window's root or desynchronised child | fresh | | `only_new_buffers_count_once_shown` |
| fresh | a screen shows the window's picture (DRM: its flip; nested: the submission) | shown | its time into the ring, once even when root and picture both show | `a_pictures_subsurface_new_buffers_are_its_frame_rate` (opaque child, direct scanout and root alongside child); root-picture presentation tests |
| shown | shown again with nothing new | shown | no frame counted | same |
| uncapped, mapped and visible | frame callbacks for its screen (DRM: after a flip, an idle answer, or held callbacks due; nested: each redraw) | | callbacks sent | the protocol tests; `tests/nested-compositor.py` |
| mapped, not shown (in the background, or on the second screen while it shows a tab) | any | | no callbacks, FIFO barriers held: a client presenting in FIFO or with swap interval 1 waits until it is shown again, and so does a program drawing all its windows from one thread, one of them hidden (open: review F35) | none: `Server::frame_callbacks` answers only windows placed |
| capped, any surface waiting for a callback or on a FIFO barrier | due within a quarter refresh | | sent; next due a cap's interval later, or from now if more than one behind | `a_cap_paces_frame_callbacks_on_the_screens_refreshes` (40 fps at 60 Hz: two refreshes, then one) |
| capped, waiting | not due yet | held | the loop woken when due | same; `held_callbacks_go_once_due_and_wake_the_loop_until_then` |
| FIFO barrier set | callbacks sent, the surface's commit queued but not shown | set | | `a_barrier_goes_once_its_frame_is_shown_and_a_timed_commit_at_its_time` |
| FIFO barrier set | callbacks sent, its commit shown or never drawn | released | barrier signalled; the client's held commits apply; DRM composes again at once | same; `commits_let_through_after_composing_are_composed_at_once` |
| timed commit (`wp_commit_timing`) | its time no later than when the frame being composed is shown | applied | | the barrier test |
| timed commit | later | held | DRM wakes a refresh before it, or at the next frame if within a refresh | same; `a_timed_commit_wakes_the_loop_a_refresh_before_it_or_at_the_next_frame` |
| timed commit of a capped window | any time | applied | the cap paces it instead | `a_capped_windows_timed_commit_goes_ahead_at_once` |
| capped, callbacks pending on its root, its children or both | one due turn | | one cap interval taken per callback turn for the whole window; every waiting surface released together | `callbacks_anywhere_in_the_window_share_its_cap` |

A frame is shown, on DRM, at the next refresh after the last flip of the screen pacing it, a refresh later
if a frame is already queued (`a_frame_is_shown_at_the_next_refresh_after_the_last_flip`); nested, a host
refresh from now. A DRM screen's refresh, and the refresh clients are told, is its mode's pixel clock over
its totals, not the kernel's whole hertz, so that 59.94 Hz isn't taken as 60
(`a_modes_period_and_refresh_come_from_its_clock_not_its_whole_hertz`).

Which screen paces a part of the scene's windows is one choice (`drm/external.rs` `pacer`): an external
display showing it while one is connected, else its panel. Only the pacing screen composes that part's
scene, sends its windows' frame callbacks (at its flips, idle answers and held callbacks), takes and gives
their presentation feedback, notes the commits it shows (for FIFO barriers), and lets timed commits through
by its next refresh; clients are told its refresh. Another screen showing the same part (the top panel
while mirrored) shows each frame composed once it is free, and nothing else
(`a_screen_that_doesnt_pace_only_shows_frames`,
`an_external_display_paces_the_top_screen_while_connected_else_the_top_panel_does`). While no screen
shows the second part (its panel broken or missing), the screen pacing the top part paces the second
part's windows too, which would otherwise wait for good for their frame callbacks, FIFO barriers and
timed commits (`the_top_pacer_paces_the_second_screens_windows_while_no_screen_shows_them`).

What changed is told per part of the scene, the top screen's and the second's (`drawing_demand::Visuals`,
`Server::surface_committed`): a surface's commit marks the part its window is shown on (with the window's
subsurfaces, popups and an X11 window's popups), none for a window not shown, the cursor's for the cursor's
surface, and both for any other surface or a window added or gone; what is shown, a window's
presentation and the UI's layers are compared part by part; a colour change marks both. A DRM screen
composes for its part's changes, for the cursor's on its part unless the cursor is on a plane of its own,
and when what is on its planes changed since it last composed; so a game drawing on the top screen leaves
the second screen idle, answering its own windows' commits (`a_commit_or_the_cursor_changes_only_the_part_it_is_drawn_on`).

### A DRM screen's frame (drm/mod.rs `step`, drm/turn.rs, frame_schedule.rs, draw_fence.rs, frame_timing.rs)

The loop sleeps until the earliest of: the UI's own deadline (`Core::deadline`), the cursor's hiding, frame callbacks held under a cap (`pacing.frames_due`), the X11
supervisor's (a restart's wait, a reply owed), and what `step` returns. Each turn, `step` does, in this
order (the order is the behaviour; `drm/turns_tests.rs` drives a screen through it with a fake presenter):

1. The seat away (another VT): only the clients' frame work and imports; no deadline.
2. Each screen's completed GPU drawings observed into its schedule (`Schedule::observe`); no hardware
   clock or no observation means the schedule is reset (composed at once, the full budget).
3. Which screen paces which part (`pacing_decide`), the screens' power and the top panel's refresh
   (`outputs`).
4. Timed commits (`wp_commit_timing`) let through for each pacing screen's next frame; the loop wakes a
   refresh before the next one held, or at the next frame if within a refresh (`timed_wake`).
5. The server's frame work, pointer capture and dmabuf imports, every turn.
6. Overlays and the UI recorded; a state change seen while recording wakes the loop at once; what goes
   on the planes and what each screen shows decided (`layers_decide`, `shows_decide`).
7. What changed, per part (`Visuals::observe`): a screen is to compose for its part's changes, the
   cursor's unless the cursor has a plane, and what went on or off its planes.
8. Each screen free and composed for is composed when its composition's deadline comes
   (`Screen::composition_due`, the table below), at once for a screenshot or without a hardware clock;
   the deadline otherwise wakes the loop.
9. The histogram's sample and readback, a screenshot drawn and read once the GPU is done
   (`capture_due`), and buffers unused for a while dropped (`Trims`), each with its own wake.
10. A frame without its flip for 1 s is lost: the screen's buffers reset, drawn again (`flip_due`).
11. Each screen's turn: a cursor move alone while a frame is in flight goes at once (`move_now`); then
    `screen_turn`: held callbacks sent when due, and what it commits (`Does`): the frame drawn, its own
    buffer, a window's buffer, its planes again, or an idle answer.
12. Commits let through after composing (a FIFO barrier the cap let go) are composed at once
    (`after_compose`).

Each DRM screen's states, turn by turn (`drm/turn.rs` `screen_turn` decides what it commits, as one pure value, `Does`):

    pending --any turn--> pending [no callbacks, frame or wake]                     a_queued_frame_waits_for_its_flip_without_turning_the_loop
    pending --flip--> idle [frame shown, feedback, frame callbacks]                 on the device; the VM suite draws through it
    pending --no flip for 1 s--> dirty [buffers reset, warn]                        no unit test (the presenter's `flip_due`); on the device
    idle --its part of the scene changed, screen on--> composition waiting [planned: see the deadlines below]   frame_schedule `cold_drawings_start_immediately_then_leave_measured_room_before_the_target`
    composition waiting --its deadline--> drawn [composed; nothing changed: no frame, the plan dropped]   same
    drawn --screen_turn--> pending [the frame committed with its in-fence, commits answered]   a_changed_screen_shows_a_frame_if_on_and_an_idle_one_answers_at_most_once_a_refresh
    idle --commits unanswered, a refresh since the last answer--> idle [frame callbacks]       same
    drawing --the GPU done--> pending [the frame committed]                         a_screen_commits_what_it_shows_and_its_planes_whenever_free
    free, showing its own buffers --any turn--> pending if its view changed [its own buffer committed]   same
    idle, showing a window's buffer --its part changed--> pending [the window's buffer committed]   same
    free --only its overlay or cursor planes changed, no composition waiting--> pending [the frame shown committed again with them]   same
    composition waiting --its planes changed--> composition waiting [nothing: its commit, before the same flip, carries them]   same; turns_tests `the_cursor_moving_while_a_composition_waits_goes_with_it_and_the_game_is_shown`
    on --the state turns it off--> off [nothing pending]                            a_screen_turned_on_is_drawn_whole
    off --the state turns it on--> dirty [buffers reset]                            same
    both off --turn--> both off [no compose unless a screenshot waits; dmabuf imports still run]   no unit test
    following --its part changed, free--> pending [the frame shown; no feedback, no callbacks]   a_screen_that_doesnt_pace_only_shows_frames
    any --the seat resumed (back from another VT)--> dirty [pending cleared, buffers reset, the whole scene drawn]   on the device

Composition deadlines (`frame_schedule::Schedule`, one per screen, learning independently):

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| any | fewer than four GPU observations, or no hardware clock | | composed at once, the full refresh as its budget | frame_schedule `cold_drawings_start_immediately_then_leave_measured_room_before_the_target` |
| learned | its part changed | composition waiting | planned for the predicted next flip less the budget: the most of its last 32 drawings, plus a quarter (at least 1/64 of a refresh) and the wakeup lateness seen, at most a refresh | same |
| composition waiting | more damage | composition waiting | the same target, the freshest content when it is drawn; a larger budget may bring the wake forward, never later | `an_increased_cost_advances_an_armed_wakeup_without_postponing_its_target` |
| any | a slow drawing | | the budget raised at once; it falls only once the sample ages out of the window | `a_slow_drawing_increases_the_budget_at_once_and_ages_out_only_after_a_window` |
| pending | a flip more than half a refresh after the target | | a miss: back to the full-refresh warm-up, lateness headroom raised; a late arrival is drawn at once, without skipping a refresh | `wakeup_delay_and_missed_flips_make_future_drawings_more_conservative` |
| composition waiting | the screen commits anything else for that flip (its own buffer, a window's) | idle | the plan dropped, made again for the flip after once free, so its frame on time is no miss | `a_plan_superseded_by_another_commit_plans_for_the_next_flip_and_is_no_miss`; drm `a_commit_of_anything_but_the_composed_frame_supersedes_the_composition_planned` |
| composition waiting | its planes changed | composition waiting | nothing: the composition's commit carries them before the same flip | `a_screen_commits_what_it_shows_and_its_planes_whenever_free`; turns_tests `the_cursor_moving_while_a_composition_waits_goes_with_it_and_the_game_is_shown` |
| any | mode change, power reset, lost flip, resume, empty damage, cancellation | idle | learning and phase reset, or the plan dropped with no submission; no pending drawing means no deadline | `outputs_are_independent_and_cancellation_leaves_no_deadline`, `randomized_turns_keep_budgets_bounded_and_reset_and_cancel_drop_pending_work` (10,000 turns) |
| any | the VM's virtual DRM, composed as on the device | | real flips, completion samples, learned budgets and no timer while idle | VM `frame_schedule`; `screen_changes`, `external_display` (reset and mirroring); direct scanout: VM `scanout` |

Direct scanout and the screens' own buffers bypass the schedule; screenshots draw at once. Imports,
input and the state go on while a drawing waits, and its frame callbacks wait with it. Physical Adreno
timing and input-to-photon gains are device measurements.

GPU drawings and their timing:

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| drawn | a native fence exported | queued | the frame queued to KMS with that fence, no wait | draw_fence `native_fences_are_handed_to_kms_without_waiting_for_readiness` |
| drawn | no native fence, not ready | pending drawing | tried again a quarter refresh later (at least 1 ms), no blocking wait, redraw or idle polling; another screen goes on | `an_unfinished_frame_never_waits_or_prevents_another_screen_progressing` |
| pending drawing | ready | queued | | same |
| pending drawing | the screen's presentation, mode or power changes | discarded | | `abandoning_a_frame_clears_its_wait_without_querying_or_waiting` |
| queued | the KMS submission succeeds | | the drawing's captured commit counter recorded as answered (later commits are not acknowledged by it); a failed submission restores its feedback and leaves the screen dirty | drm `a_failed_commits_feedback_goes_to_the_frame_drawn_again`; VM `screen_changes`, `pad_windows` |
| a drawing | submitted | observed | the CPU time recorded, the exported fence armed on the screen's one reusable fence source | frame_timing `a_reusable_fence_source_wakes_once_per_drawing_and_never_waits` |
| observed | the fence readable (or already complete) | | one completion sample, queueing and wakeup delay included, the fd unregistered; cancelled by a reset, a late completion yields nothing; no fence: GPU timing unavailable, never a CPU estimate | `completion_includes_queue_and_wakeup_delay_and_is_consumed_once` |

`drm frame timing` and `nested frame timing` debug lines give CPU microseconds and the elapsed time to
the GPU's completion as observed (a conservative duration, not the GPU's execution time); `drm flip
timing` gives each flip's screen, whether composed, its time and whether the hardware clock gave it.
None of it schedules a wake.

### The nested host's frame (nested.rs, drawing_demand.rs)

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| idle | the UI's recording, a client's commit, placement, the cursor or a colour changed | drawing pending | drawn at the host's next refresh; changes before it share one drawing; a cursor image request with another hotspot counts | drawing_demand `idle_never_requests_a_frame_and_changes_coalesce_until_submission`, `visual_facts_change_once_and_repeated_turns_stay_idle`; the nested test's idle count |
| drawing pending | submitted | waiting for the host's frame callback | no further frame asked by itself; caps, timed commits, cursor animation, histogram readbacks and resource expiry keep their own deadlines; imports and window facts are handled without drawing | same |
| waiting for the host | more damage or exposure | waiting | the damage kept, no EGL submission | `tests/nested-compositor.py` (a hidden workspace: submissions stop, clipboard round trips still answered) |
| waiting for the host | its frame callback | idle | the damage drawn at the next refresh allowed; the host's event queue wakes the loop through its waker; an obscured host may withhold callbacks for good without stopping clients, timers or the watchdog | same (exposure resumes drawing); KWin by hand past its 30 s watchdog |

The frame rate: at each turn of the server, for the mapped window in front on the top screen, the rate
from the mean spacing of the frames shown in the last second (two or more), and that spacing, go to the
state as `Reading::Frames` when they change, every 500 ms while frames come, and as none once none came
for a second, so the FPS tile shows no game rather than 0 (`the_rate_is_the_last_seconds_frames_and_their_spacing`,
`only_new_buffers_count_once_shown`, `the_ring_keeps_the_newest_frames`,
`the_top_windows_new_buffers_shown_are_its_frame_rate`, `the_frame_rate_is_kept_apart_from_the_metrics`).
From the spacing, the rate is right from a window's second frame, as when the screens come back on. While
the top screen is off nothing is sent, so the last rate stays shown; for a second after it is on again
(`Outputs{top: true}`), a rate is sent once there is one but none is not
(`the_frame_rate_stays_while_the_top_screen_is_off_and_just_after`; the screens' wake itself on the device). `tests/picture-scaling.py`, where Wine is installed,
changes a Wine-on-Wayland Vulkan game's mode through the FIFO path and checks that its window survives.

### External display (drm/external.rs)

An external display is any connected connector that isn't one of the profile's two panels (a monitor on
USB-C's DisplayPort alt mode). The connectors are looked at at start, at each udev change of the GPU
(Smithay's `UdevBackend`) and when the seat is back; one external display is shown at a time.

    none --a connector connected, not a panel nor failed, the seat ours--> probing [its modes probed on a thread of its own]
    probing --any change--> probing [looked at again once the probe answers: the kernel holds the connectors' lock meanwhile]
    probing --the probe answers--> mirroring [a mode chosen; a free CRTC, a surface and buffers; the top screen's encoding in sRGB made; logged]
    probing --the probe fails, or no mode or CRTC, or the surface fails--> none [warn; the connector failed: not probed again until it is unplugged]
    probing --unplugged as it was probed--> none [logged]
    mirroring --another connected--> mirroring [logged, left dark]
    mirroring --its connector no longer connected--> none [its feedback discarded, its screen dropped (its CRTC off); logged]
    any --a change while the seat is away--> unchanged; looked at again when the seat is back

The mode (`external_mode`): of the top screen's size (1920x1080 on the Thor), progressive, at 120 Hz, else
60, else its highest rate, the preferred among equals; shown one to one. Without one, its preferred mode,
else its first, with the picture fitted in the middle with bars (`fit`), logged
(`an_external_display_shows_1080p_at_120_else_60_else_its_highest`,
`without_1080p_an_external_display_shows_its_preferred_mode_fitted`). Which connector is probed, and a
failed one left until it is unplugged: `a_display_that_failed_is_probed_again_only_once_unplugged`; the
probe on its thread and the display shown: the VM's `external_display`.

While mirroring:

| What | Test |
|---|---|
| the external display paces the top screen's windows and composes its scene; the second screen is unchanged | `an_external_display_paces_the_top_screen_while_connected_else_the_top_panel_does` |
| the top panel follows: each frame composed once it is free; set to the external display's rate where it has a mode at it, else the Refresh setting's | `a_screen_that_doesnt_pace_only_shows_frames`, `the_top_panel_takes_the_external_displays_rate_where_it_has_it` |
| the top panel's own buffers, a window's buffer and drawing a window straight are off: the scene is composed every frame; logged once each way | `a_mirrored_screen_and_its_mirror_compose_whatever_is_on_them` |
| the top panel's overlay and cursor are off their planes, composed into the scene, so the external display's picture carries them | `a_mirrored_screens_overlay_and_cursor_are_composed_into_the_mirrored_picture` |
| the external display is on and off as the top screen is | no unit test |
| unplugged: the top panel paces again, its next frame drawn whole, its own buffers and planes back | the VM suite's `external_display` |

The VM suite's `external_display` forces the VM's third output connected and disconnected through its
connector's sysfs status, each followed by the GPU's change event (which the kernel sends for a monitor's
hotplug but not for a forced status, so udevadm sends it), and compares the external display's picture with the main
screen's and looks for the cursor in it. The display's EDID read and the DisplayPort link are checked on
the device.

### Buffers and dmabuf imports (dmabuf.rs, handlers.rs)

Both hosts offer dmabuf as their renderer allows:

| Renderer | Offered |
|---|---|
| no dmabuf formats | no global |
| a software EGL device | no global: its import formats don't promise that native allocations can be sampled, and a deferred import can fail inside Mesa after EGL accepted it |
| a render device, feedback built | version 4 with default feedback: the main device and its format table, higher-precision formats kept, no scanout tranche |
| no render device, or the feedback failed to build (logged) | version 3 with the format list |

The DRM host also offers `linux-drm-syncobj-v1` when the GPU can wait on a timeline point through an
eventfd, and logs that only implicit fences are used otherwise. A commit with a new dmabuf waits until the
buffer is ready: its acquire point signalled, or without one its implicit fence readable; if the wait
can't be set up, a warning is logged and the commit applies at once (nested `--gpu` exercises the implicit
fences; explicit sync is checked on the device).

    create --fewer than 64 imports pending for the client--> queued
    create --64 pending--> rejected [warn; invalid_format ends the client]                     no unit test
    queued --the next compose (nested redraw; DRM compose, or each turn with both screens off), import succeeds--> created [created sent once]
    queued --import fails (the format is one offered: the failure is ours or the driver's)--> failed [warn; the client stays and may try another modifier or shared memory]
    queued --the server dropped--> failed                                                      no unit test

Tests: `an_accepted_import_completes_once_and_an_empty_frame_has_no_import_work` (a renderer boundary that
succeeds: one buffer created, version 3 without a device, no work on an empty queue);
`a_dmabuf_that_fails_to_import_is_failed_and_its_client_stays` (version 3's modifier events and version 4's
feedback with a 10-bit format, the main device and the format table; one call at a failing boundary; the
requesting client told `failed` and still connected; a healthy window's later title applies). `tests/nested-compositor.py` checks that the
software host offers no `zwp_linux_dmabuf_v1`, and with `--gpu` that the EGL client and vkcube create
dmabufs and vkcube gets its feedback; a real GPU import is checked only there.

### Presentation feedback (pacing.rs)

`wp_presentation` uses CLOCK_MONOTONIC. A feedback request belongs to the surface's next commit.

    committed --the window's screen showed the surface (nested submission or DRM flip), window mapped and visible--> presented [its screen as the output; sent once]
    committed --window hidden or covered, or the surface not in the frame's render states--> committed (kept)
    committed --a newer commit with feedback--> discarded
    committed --surface destroyed--> discarded
    queued --the DRM commit of its frame failed--> committed (back on its surface, for the frame drawn again; a newer commit meanwhile discards it)

Drawing alone completes nothing; a failed nested submission ends the host before any feedback is sent.

| Host | Time | Refresh | Sequence | Flags |
|---|---|---|---|---|
| nested | the monotonic clock just after a successful swap (winit gives no display time) | unknown | 0 | none |
| DRM | the flip event's time (the clock's if the event has none) | the screen's frame interval | the flip's | vsync, hw_clock, hw_completion |

Test: `feedback_follows_submission_visibility_superseding_and_surface_destruction` (the nested form: clock
id, exact times, the output for a toplevel and its synchronised subsurface, nothing with no render states,
completion once, held at Home and completed on activation, superseded and destroyed feedback discarded); `a_failed_commits_feedback_goes_to_the_frame_drawn_again`.
`tests/nested-compositor.py` runs `examples/feedback-client` on both hosts' modes: a frame with a new buffer
and an unchanged one get ordered monotonic feedback with refresh 0, sequence 0 and no flags. The DRM flip's
feedback is checked on the device.

### Screenshots (server.rs, colour/render.rs; system/display/screenshot.rs)

The screenshot key (Home+R1, or `clamshell ctl screenshot`) gives `Effect::Compositor(Screenshot)`, which
the compositor keeps.

    idle --Screenshot--> requested
    requested --Screenshot--> requested (one capture)
    requested --the next nested redraw, or the next DRM compose (with both screens off too)--> idle [capture to Handles::save_screenshot]

The capture renders the composed scene of both screens through an sRGB output pass into an 8-bit RGBA
texture and reads it back with the top row first; the nested host then begins an empty frame to restore
its window's EGL target before the swap. A failed readback is passed on as the error (and logged by the
nested host). The system worker writes `~/Pictures/Screenshots/clamshell-YYYYMMDD-HHMMSS.png` (UTC),
making the folder if needed, and answers `Event::Screenshot(Ok(path))` or `Err(reason)`; the state shows
"Screenshot saved" or "Screenshot failed".

Tests: `a_screenshot_is_asked_for_and_its_result_shown`,
`screenshots_are_consumed_by_the_host_instead_of_the_parent_capture_tool` (coalescing, and the effect kept
by the host), `captured_pixels_are_saved_with_their_size_and_row_order`,
`invalid_captures_and_unwritable_folders_return_errors`, `timestamps_are_utc_dates`.
`tests/nested-compositor.py` saves one in an isolated home, checks it is a whole 1580×540 PNG, and that
clients still draw afterwards (which catches a lost EGL window binding). The DRM capture is checked on the
device.

### The clipboard (handlers.rs, windows.rs; system/session/clipboard.rs)

Smithay keeps the data-device, primary-selection and ext-data-control objects and the transfers between
them. The client with keyboard focus gets the clipboard and primary offers; with no surface focused, both
are cleared. The keeper is a system thread, an `ext_data_control` client connected to the compositor's
socket by its path, which keeps the last text copied, offers it itself while the clipboard is its, and
saves it in `$XDG_RUNTIME_DIR/clamshell/compositor/<socket>/clipboard` (mode 0600, gone at reboot); the
process's environment is not changed. Who may read the clipboard is in `security.md`.

    start --saved text up to 1 MiB--> kept [Reading::Clipboard; offered if the clipboard is empty]
    any --a text offer (the best of five text types, no x-kde-passwordManagerHint), read up to 1 MiB, UTF-8, different--> kept [file written, Reading::Clipboard, the primary selection set to it]
    any --a text offer over 1 MiB or not UTF-8--> unchanged
    kept --a non-text or password manager's offer--> none [file removed, Reading::Clipboard(None)]
    kept --clipboard emptied (its program quit)--> kept [its own offer becomes the clipboard]
    own offer --cancelled (replaced)--> kept [own offer dropped]

`clamshell --clipboard get|set` connects through `WAYLAND_DISPLAY`; `set` offers its text until it is
taken, at most 5 s.

Tests: `the_best_text_type_is_taken_and_a_password_managers_copy_is_none`,
`a_copied_text_is_kept_up_to_its_limit_and_only_as_utf8`. `tests/nested-compositor.py` checks the command's
set and get, the text kept after its source quits, the saved file under `compositor/<socket>/`, the desktop's
clipboard unchanged, foot's OSC 52 copy through wl_data_device, the primary selection read back by foot,
and the copy outliving foot; the offers following keyboard focus have no unit test, and foot's copy and
paste there depend on them. The VM suite's `clipboard` check runs on the DRM host. The X11 side is under
X11.

### Real clients (tests/nested-compositor.py, tests/ui-scale.py)

`examples/egl-client`, a winit Wayland EGL client that clears to one colour, beside foot: on top, moved
below and back, ended with exit 0 by `clamshell ctl window close` (Home+B), foot left on top. With `--gpu`,
`vkcube --wsi wayland`: changing frames on top, still presenting with SMAA on (its edges blended), below
after the resize, and back on top, and exit 0 on close. Home, the clipboard and the window event ring are
checked after both. Screenshots and the clients' `WAYLAND_DEBUG` logs stay in the directory it prints.

`tests/ui-scale.py` runs `examples/fractional-client`, which draws a 1-pixel checker at the scale it is
told, with the UI scale at 1.5 for All: configured to 640×360 on the 960×540 top screen and told 1.5 (and
2), it covers the screen pixel for pixel, and the pointer at the screen's middle is at (320, 180) on it.
The tile stepped to 1.75 reaches it at once (548×308, drawn 959×539, pixel for pixel); moved down, it is
configured to the second screen's area over 1.75, which 1.75 doesn't divide, and still shown pixel for
pixel.

The harness's waits give each screenshot or control probe only what is left of their deadline; a probe
past it is killed and reaped, and the error names the wait, so the session is torn down; a predicate true
only after the deadline counts as failed. Outside waits, a probe has 10 s. `tests/nested_env_test.py`
stalls each kind of probe and runs at every commit; CI's 15-minute limit is the last stop.

## X11 (compositor/x11/)

Xwayland runs on demand behind one display socket, and ClamShell is its window manager over a private
connection. Managed X11 windows reach the state as the same facts as Wayland ones; menus, tooltips and
selections stay in the adapter. `tests/nested-compositor.py` drives real X11 clients (`examples/x11-client`,
`x11-selection`, `x11-copy`) on the software and GPU hosts; its checks are named here by what they say. Test
files: mod `x11/mod.rs`, transport `x11/transport.rs`, wm `x11/wm/`, properties `x11/properties.rs`,
popup `tests/x11_popup_tests.rs`, send `x11/selection/send/tests.rs`, receive
`x11/selection/receive/transfer/tests.rs`.

### Xwayland (x11/mod.rs, x11/socket.rs)

One reserved display socket (`/tmp/.X11-unix/X<n>` and its lock file, the first free n below 128; a lock
whose owner is dead is taken over, any other taken slot skipped) and at most one Xwayland. The display is
given to launches as DISPLAY, and on the device to the user manager and the bus too; the compositor's own
environment is not changed. The compositor never accepts an X11 connection: Xwayland gets the listener
(`-listenfd`) and accepts it. Its environment holds only PATH, XDG_RUNTIME_DIR and WAYLAND_SOCKET, and its
four private descriptors (Wayland socket, WM socket, display number pipe, listener) are passed only in the
child's exec setup (`private_descriptors_are_inherited_only_by_the_selected_child`).

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| dormant | the listener readable | starting | spawn Xwayland; insert its Wayland client | mod `dormant_xwayland_has_no_child_or_deadline_and_a_connection_wakes_its_listener`; nested "Wayland-only use leaves Xwayland dormant", "X11 client rendered on top" |
| starting | spawn fails | dormant | a failure (below) | mod `xwayland_failing_soon_after_starting_waits_longer_each_time_then_is_given_up` |
| starting | display number (30 s, `HUNG`, as a cold start from the SD card during a launch can be slow; at most 16 bytes), X11 setup, atoms, X-Resource 1.2, Composite | connected | the hidden owner window; SubstructureRedirect on the root; Composite redirect; WM_S0 and _NET_WM_CM_S0 claimed; the RandR mode sizes sent once (`Reading::XwaylandModes`; no RandR is logged) | every nested X11 check depends on it |
| starting or connected | a transport error; a reply, focus time or selection time past its deadline; BadAccess (another WM); the WM_S0 anchor naming another owner; an extension missing | stopping | logged; its windows closed in the state; the selection bridge cleared; its Wayland client ended; SIGKILL | the transport tests below; wm `outstanding_deadlines_stale_replies_and_menu_ownership_follow_window_lifetimes` (a reply's deadline) |
| any | pidfd readable, the child gone | dormant | reaped without waiting; its windows closed; its client ended; the listener armed again; a non-zero exit is a failure (below) | nested "crashed Xwayland is reaped through pidfd readiness", "crash recovery waits for another X11 connection" |
| dormant after a failure | the next X11 connection | starting | after a wait as a system thread's restart: none, then from 250 ms doubling to 5 s while each run fails within 30 s of its start; none again after a calmer run. The first failure of a run is a warning, its repeats debug lines | mod `xwayland_failing_soon_after_starting_waits_longer_each_time_then_is_given_up` |
| dormant | the fifth failure in a row, each within 30 s of its start | given up | a warning; Xwayland isn't started again until ClamShell is | same |
| given up | an X11 connection | given up | accepted and closed at once, so the client gets an error rather than waiting | mod `xwayland_given_up_refuses_x11_connections` |
| dormant after an exit | the next X11 connection | starting | the replacement on the same display | nested "another client starts a replacement Xwayland", "Xwayland starts again on demand", "Wayland survives Xwayland restart" |
| any | the compositor ends | — | the child killed and reaped on a thread of its own; only this instance's socket and lock removed | mod `dormant_…` |

Dormant, or connected and idle, it has no deadline and no periodic wake (nested "Wayland still moves while
idle Xwayland is stopped": an idle Xwayland under SIGSTOP is not restarted).

### The X11 transport (x11/transport.rs)

The WM's connection is a non-blocking socket; x11rb supplies the wire types and sequence tracking, never
I/O. Readiness of the socket, the display pipe, the listener and the pidfd are event loop sources; what
the window manager asks for in a turn is written at the end of it (wm `requests_of_a_turn_are_written_in_it`),
and write interest is there only while bytes the socket didn't take wait. The child is looked at (`try_wait`) and the socket
read only in a turn after one of Xwayland's sources fired (mod `a_source_firing_is_noted_for_the_turn`,
transport `the_socket_is_read_only_when_readable`); the deadlines are checked and the window manager's
settle runs at every turn. Each turn does at most 64 writes, 64 setup reads, 64 packet reads
of up to 4096 bytes and 64 events. Packets and the outgoing queue are capped at 1 MiB, a packet's length
checked before its payload is read. Partial setup, packets and writes keep their bytes. Deadlines, each
`HUNG` (30 s, as a game loading can hold the X server for seconds): setup; a queue that started waiting
must empty; each request with a reply must be processed, whoever asked (the WM or the clipboard bridge,
which keep only what a reply is for). A request is processed once any packet carries its sequence number
or a later one. At most 256 of the WM's replies are outstanding: property queries wait for room, any
other request past that stops Xwayland.

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| handshake | partial setup | handshake | bytes kept | every transport test's fixture |
| handshake | 30 s without setup, or EOF | stopping | | transport `setup_timeout_eof_and_oversized_packets_end_only_the_connection` |
| connected | a packet over 1 MiB | stopping | nothing allocated | same |
| connected | a partial reply | connected | polled once whole | transport `partial_replies_are_polled_and_idle_connections_never_probe` |
| connected | a request with a reply unprocessed for 30 s | stopping | earlier, nothing: a slow reply is waited for | transport `a_slow_reply_is_waited_for_until_xwayland_is_taken_to_be_hung`; send `late_atom_replies_cannot_restore_an_old_generation_and_missing_answers_are_waited_for_until_hung` |
| connected, idle | turns | connected | no traffic, no deadline | same |
| writing | the peer not reading | writing | WouldBlock keeps the bytes; past 1 MiB refused; 30 s: stopping | transport `full_write_buffers_keep_the_queue_bounded_and_still_return_to_the_loop` |
| connected | an event another client sent (SendEvent) other than a ClientMessage or SelectionNotify | connected | dropped, logged at debug: a forged DestroyNotify, CreateNotify or MapRequest changes nothing; a ClientMessage carrying WL_SURFACE_SERIAL is taken only from Xwayland itself | transport `events_other_clients_send_are_passed_on_only_where_the_protocol_has_them`; wm `a_window_is_paired_with_the_surface_committed_with_its_serial` |
| connected | 32,768 requests since the last reply | anchoring | GetSelectionOwner(WM_S0), so the 16-bit sequence can't wrap unanchored; the reply must name the WM | transport `sequence_anchors_follow_actual_traffic_across_wire_wrap`; the owner check: GAP |

### X11 windows (x11/wm/, x11/properties.rs, x11/shell.rs)

The WM follows the root's children it didn't create, at most 128; the client of one more is ended
(KillClient). Each gets a model id never used again, so a late reply for a destroyed window can't change
one that took its XID. Override-redirect windows are menus (below); input-only windows are mapped as asked
and never reach the state. The facts of the others: app id, WM_CLASS's class; title, _NET_WM_NAME (UTF-8),
else WM_NAME (Latin-1); parent, WM_TRANSIENT_FOR while that window is open; limits, WM_NORMAL_HINTS' sizes;
role, from the first of _NET_WM_WINDOW_TYPE's types that is normal, dialog, splash or utility, and dialog
for WM_TRANSIENT_FOR without one of them (`the_first_known_window_type_wins_normal_among_them`);
process, X-Resource's client PID, never _NET_WM_PID or Xwayland's own credentials (the unit and processes
follow from it as for Wayland). Properties are read up to 4 KiB, their type and format checked; one absent
or malformed clears its fact.

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| — | CreateNotify on the root | known | PropertyChange selected; no queries | wm `outstanding_…` |
| — | ReparentNotify into the root | known | as CreateNotify; its size asked for (GetGeometry; ReparentNotify carries none), one more answer it waits for; a size the client asks for before the answer wins | wm `reparenting_finds_and_forgets_top_level_windows` |
| known or placed | ReparentNotify into another window | removed | Closed if open | same |
| known | MapRequest | querying | attributes, ten properties (_NET_WM_STATE only here: ours to set once mapped), the PID (waiting for room under the 256) | same |
| querying | every reply, then its process identified (asked for once the rest are in; `a_window_opens_once_its_process_is_identified`) | placed | Opened; ConfigureWindow (the presentation's geometry; _NET_WM_STATE maximized, fullscreen if it asks, or empty when centred; WM_STATE Normal); MapWindow; then focus | wm `placement_is_configured_before_mapping_and_focus_waits_for_the_servers_time` (the request order), `an_unchanged_window_sends_no_x11_requests` (nothing again when unchanged) |
| querying or placed | an error reply to its query | removed | Closed if open | GAP |
| placed | WL_SURFACE_SERIAL (two 32-bit halves) and the surface committed with that serial through `xwayland_shell_v1` | drawable | the surface bound once; drawn, hit and paced as a Wayland one. A serial is never reused, unlike a surface's id; serial 0 is a protocol error | wm `a_window_is_paired_with_the_surface_committed_with_its_serial`; `a_committed_serial_pairs_its_surface_once_and_only_xwayland_sees_the_shell` |
| placed | PropertyNotify of a property it reads | placed | the property read again (once more if it changes meanwhile); changes held to the frame, then compared with the state's facts and sent as Changed and Title (one batch when both), with the colour of its bound surface | wm `x11_title_changes_reach_the_state_once_per_frame`, `x11_facts_deferred_to_the_frame_settle_with_their_title`, `an_x11_window_reports_its_surfaces_colour`; nested "X11 property changes enter the ordinary window-event ring" |
| placed | a _NET_WM_STATE message adding, removing or toggling FULLSCREEN | placed | _NET_WM_STATE fullscreen or maximized (a filling window) | wm `a_window_is_maximized_and_fullscreen_when_it_asks` |
| placed | ConfigureRequest | placed | the size asked for kept and configured again; position and stacking ignored | GAP |
| placed, fullscreen | _XWAYLAND_RANDR_EMU_MONITOR_RECTS gives a mode's size | placed | configured at that size; Xwayland scales it to the screen | GAP |
| placed | the state closes it | placed | WM_DELETE_WINDOW if offered, else KillClient | nested "X11 client receives WM_DELETE_WINDOW"; KillClient: GAP |
| placed or drawable | UnmapNotify | known | Closed; the surface detached; its menus dismissed | nested "unmapping X11 restores the Wayland client" |
| known, was open | MapRequest | placed | Opened with the same id | nested "the same X11 window maps again" |
| any | DestroyNotify | removed | Closed if open; menus dismissed | GAP |

The facts: properties `property_fixtures_translate_to_the_same_protocol_neutral_facts`
(`fixtures/x11-properties.json`) and `focus_protocols_and_input_hints_are_validated_and_removed`; nested
"XRes reports the app, not Xwayland", "fixed-size X11 content is centred on black", "X11 transient maps
before its parent", "a transient stays centred even before its parent maps".

### X11 focus (x11/wm/settle.rs)

X11's focus follows the state's keyboard focus among open X11 windows, and is None when a Wayland window or
nothing has it. The server ignores a focus request older than the last focus change, which an active client
may have made itself, so each change takes a fresh server time
([ICCCM](https://xorg.freedesktop.org/releases/current/doc/xorg-docs/icccm/icccm.html#input_focus), 2.1 for
the append).

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| settled | the keyboard focus changes | stamping | an empty append to _THOR_TIMESTAMP on the hidden window | wm `placement_…` |
| stamping | its PropertyNotify (time t) | settled | SetInputFocus (the window if WM_HINTS' input is true or absent, else None) at t; WM_TAKE_FOCUS at t if offered; _NET_ACTIVE_WINDOW | same (passive, locally active, globally active and no-input; the same nonzero t in both; a new time per change) |
| stamping | no PropertyNotify within 30 s | stopping | | GAP |
| stamping | the focus back where X11 has it before t comes | settled | t dropped | GAP |
| settled | the focused window's WM_HINTS or WM_PROTOCOLS read again | stamping | focus sent again | GAP |
| any | _NET_ACTIVE_WINDOW for an open window | any | Activate if it is the focused window's process's (X-Resource's PID); else refused, logged. The message's "requestor's active window" isn't trusted: any client can write it, the focused window's id being public | wm `only_the_focused_program_activates_a_window` |

Nested: "active X11 client receives a timestamped focus offer" (the fixture fails on time 0), each focus
model's policy and key strokes, "no-input clients receive no keys", "Home removes X11 keyboard focus",
"remapping restores X11 keyboard focus", "touching the bottom parent restores its keyboard focus".

### X11 menus and tooltips (x11/wm/menus.rs, popup.rs, surface.rs)

Override-redirect windows are drawn as popups of a managed parent and never reach the state; a tooltip
(_NET_WM_WINDOW_TYPE_TOOLTIP) takes no input. A menu's process is never identified: it is shown by its
process id alone, so a process whose read is stuck holds up none of its menus; one promoted to a managed
window asks for its process then, and opens once it is identified
(`a_menu_doesnt_wait_for_its_process_and_a_promoted_one_does`). The owner is found by following WM_TRANSIENT_FOR through
mapped override-redirect ancestors to a managed window; without it, the focused managed window (for a
tooltip, the one under the pointer, else the focused one) with the same X-Resource PID. A missing or
unmapped ancestor, or a cycle (the walk is bounded by the number of windows), gives no owner. A shown
popup's owner stays until it unmaps. Popups draw and hit-test with their parent's scale and screen clip.
While a popup that takes input is shown, pointer capture is released and not granted (GAP). A touch on a
popup that is detached cancels the touch sequence.

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| known | MapNotify, its replies in, a buffer, its owner open and visible (and focused, for a menu) | shown | attached where it is relative to the parent | wm `outstanding_…` (the same PID, the owner under the pointer, a fixed owner, an ancestor unmapped, cycles); nested "X11 menu is drawn over its parent", "X11 menu receives local pointer coordinates", "X11 submenu is drawn above the parent menu", "a parentless menu belongs to the focused client with the same XRes PID", "a menu can extend to its screen edge", "menu pixels cannot cross into the other screen", "X11 menu stays local to a bottom-screen parent", "X11 tooltip is drawn" |
| known | MapNotify without an owner | known | UnmapWindow | wm `outstanding_…` (no owner); the unmap: GAP |
| shown menu | a press outside its window's popups | dismissed | detached; UnmapWindow | popup `x11_popups_share_parent_scaling_keep_tooltips_passive_and_cancel_dismissed_contacts`; nested "an outside press dismisses the X11 menu chain" |
| shown menu | its parent loses the keyboard | dismissed | the same | nested "Home dismisses a menu even while its bottom parent remains visible" |
| shown | the parent's geometry changes, or it is hidden | dismissed | the same | popup `x11_popups_…`; nested "moving a parent dismisses its old menu" |
| shown | an ancestor menu or the parent unmapped or destroyed | dismissed | the same | nested "unmapping a menu dismisses its submenu" |
| shown | its surface destroyed | dismissed | the same | nested "destroying X11 popups removes their pixels" |
| shown tooltip | a press, a focus change | shown | input goes through to the parent | popup `x11_popups_…`; nested "X11 tooltip does not intercept pointer input" |

### Wayland selections to X11 (x11/selection/mod.rs, send.rs)

The seat's selection callbacks keep, for CLIPBOARD and PRIMARY each, a revision and up to 64 MIME types of
at most 255 bytes (longer names dropped); nothing reaches the state. An offer imported from X11 is never
exported back. UTF8_STRING, TEXT and STRING are offered when the source has text/plain;charset=utf-8 or
text/plain. Replies (the transport's deadline) and the timestamp have 30 s; a miss stops Xwayland.

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| any | a new seat revision, not imported | preparing | the selection's transfers cancelled; an empty selection releases ownership at its acquisition time; InternAtom for each type | send `late_atom_replies_cannot_restore_an_old_generation_and_missing_answers_are_waited_for_until_hung`, `clearing_a_source_releases_ownership_at_its_acquisition_time_and_removes_read_watches` |
| preparing | an atom reply of an older revision | preparing | ignored | send `late_atom_replies_…` |
| preparing | every atom, at least one format | awaiting time | TIMESTAMP replaced on the hidden window | send `server_timestamp_precedes_ownership_and_stale_clears_cannot_cancel_a_new_offer` |
| awaiting time | its PropertyNotify, the same revision | owned | SetSelectionOwner at that time | same |
| awaiting time | a time asked for an older revision | preparing | asked again | same |
| owned | SelectionClear at or after the acquisition time | lost | transfers cancelled; formats forgotten; an unchanged revision never claims it again | same; nested "a new X11 owner is never reclaimed without a new Wayland copy" |
| owned | a TARGETS or TIMESTAMP request | owned | the property, then SelectionNotify | nested |
| owned | a stale revision, an unknown target (MULTIPLE too), the source refusing, the requestor's property busy, 8 transfers running | owned | SelectionNotify None | send `unsupported_duplicate_excess_stale_and_missing_source_requests_are_refused`; nested "unsupported targets are refused" |
| owned | a request whose requestor is none, the root or one of our windows | owned | ignored and logged: no event mask, property or SelectionNotify (on the root, our mask would replace the WM's substructure redirection) | send `requests_into_the_root_or_our_windows_are_ignored` |
| owned | a supported request (property None means the target) | reading | the source into a non-blocking pipe; the requestor watched; 5 s deadline | nested "None property falls back to the requested target" |
| reading | EOF under 16 KiB | done | ChangeProperty, then SelectionNotify; pipe closed | send `small_and_empty_transfers_set_the_property_before_notifying_and_close_the_pipe` |
| reading | 16 KiB buffered | incremental | INCR, SelectionNotify | send `incr_waits_for_each_delete_keeps_one_bounded_chunk_and_finishes_with_zero_length` |
| incremental | PropertyNotify Delete | permitted | deadline renewed | same |
| permitted | data buffered | incremental | one ChangeProperty of up to 16 KiB | same |
| permitted | EOF, nothing buffered | done | a zero-length property | same |
| reading or incremental | 5 s without progress, a read error, the revision replaced, SelectionClear, Xwayland stopped | cancelled | before INCR SelectionNotify None; after it nothing (never a false end) | send `timeout_and_replacement_cancel_only_their_transfers_without_a_fake_incr_eof`; nested "a reader that stops acknowledging times out", "a timed-out transfer does not stop the clipboard" |
| any | the requestor destroyed | removed | | nested "a dead requestor does not disrupt another reader" |

A transfer reads at most four times 4 KiB per turn, and has a read watch only while its buffer has room and
the pipe hasn't ended. STRING is UTF-8 turned into Latin-1, with `?` for what can't be written; a scalar
split between reads (up to 3 bytes) is kept and counts in the 16 KiB (send
`latin1_translation_preserves_split_scalars_and_bounds_incomplete_input`,
`split_invalid_utf8_at_a_chunk_boundary_cannot_exceed_the_payload_budget`). Nested: X11 reads the
Wayland clipboard and primary selection, slow INCR reads of both, a UTF-8 scalar across an INCR chunk's
edge, STRING in Latin-1, the desktop's clipboard untouched.

### X11 selections to Wayland (x11/selection/receive.rs, receive/transfer.rs)

Once connected, the adapter asks for XFixes 2 (without it, logged, nothing is imported), subscribes to
CLIPBOARD's and PRIMARY's owner changes, and asks each's owner once; nothing polls. Each owner change starts
a generation, which requests and replies carry, so an older one can't change a newer one. Each conversion
has a fresh input-only requestor and `_THOR_SELECTION`; when the resource ids run out, the conversion
that found none is dropped (logged) and XC-MISC is asked once for a range of those no longer in use (the
destroyed requestors), which the next conversions take (receive
`used_up_resource_ids_are_refreshed_through_xc_misc`). Replies have the transport's 30 s (a miss stops
Xwayland), at most 256 outstanding; a conversion's own 5 s without progress ends only it.

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| any | the owner becomes an X11 client (notified, or the first reply for the current generation) | discovering | the selection's conversions cancelled; ConvertSelection(TARGETS) at the owner's time; the seat's offer kept meanwhile | receive `replacement_owner_cancels_old_requests_without_publishing_an_empty_selection_between_offers`, `conversion_and_mailbox_limits_close_only_new_readers_and_old_owner_snapshots_are_ignored` |
| discovering | TARGETS read (up to 4 KiB, INCR allowed) | naming | UTF8_STRING, else STRING (Latin-1), as text/plain;charset=utf-8 and text/plain; GetAtomName for up to 62 others | receive `offers_wait_for_names_are_tagged_and_do_not_echo_or_clear_newer_wayland_selections` |
| naming | every name | offered | names up to 255 bytes with a `/` (or x-kde-passwordManagerHint) kept; the seat's selection set, with its generation | same; nested "Wayland reads an X11-owned clipboard" |
| discovering or naming | no usable format | none | this selection's imported offer cleared | GAP |
| discovering, naming or offered | the Wayland selection changes | none | conversions cancelled; Wayland's selection kept | GAP |
| offered | the owner none, or the WM itself | none | the seat's selection cleared only if still this offer | receive `replacement_owner_…` |
| offered | the export's turn | offered | never exported back | receive `offers_wait_…`; nested "the imported offer is not echoed back as a new X11 owner" |
| offered | Xwayland stops | none | only this offer cleared; waiting readers closed | receive `offers_wait_…`, `conversion_and_mailbox_…`; nested "keeper survives destruction of the imported X11 offer", "a replacement adapter imports a fresh X11 generation" |
| offered | a reader for a live type and generation, fewer than 8 waiting and 8 running (both selections together) | converting | ConvertSelection; otherwise the reader's fd closed | receive `conversion_and_mailbox_…` |
| converting | SelectionNotify for its selection, target and property | reading | GetProperty of a slice (16 KiB; Latin-1 8 KiB) | receive `incr_deletes_only_after_backpressure_and_all_property_slices_have_drained` |
| converting | refused, or not what was asked | done | requestor destroyed, pipe closed | receive `refusal_timeout_dead_reader_and_late_reply_do_not_affect_a_replacement`; nested "a refused or malformed transfer closes only its reader" |
| reading | INCR at offset 0 | chunk | DeleteProperty | receive `incr_deletes_…` |
| reading | a wrong type or format, too large, a malformed INCR | done | | receive `normal_latin1_empty_and_invalid_properties_finish_only_their_own_conversion`; a malformed INCR: GAP |
| reading | a valid value | draining | Latin-1 turned into UTF-8 | same |
| draining | the pipe full | draining | a write watch; no reads, no DeleteProperty | receive `incr_deletes_…` |
| draining | all written, more in the property | reading | GetProperty at the next offset | same; nested "large ordinary X11 properties are sliced without early deletion" |
| draining | all of an INCR chunk written | chunk | DeleteProperty | same |
| chunk | PropertyNotify NewValue | reading | | same |
| draining | a whole property done, or a zero-length INCR chunk | done | DeleteProperty, the requestor destroyed, pipe closed | same |
| any | 5 s without progress, the reader gone, the owner changed, a newer Wayland selection | done | | receive `refusal_timeout_…`; nested "a stalled Wayland reader is cancelled", "a failed reader does not disrupt another transfer" |

Nested also: large CLIPBOARD and PRIMARY imports through INCR, arbitrary MIME bytes under the pipe's
backpressure, a new owner replacing one whose TARGETS were pending, an old owner dying without clearing its
replacement, Latin-1 STRING into UTF-8, the keeper keeping the text after the X11 owner quits, X11's copies
kept from the desktop's clipboard.

## Device facts (crates/device, system/profile.rs, compositor/drm/)

What a profile holds and why is in `device-profiles.md`. This part is how the profile is chosen, which
wins between what is detected and the profile's hints, and the machines that depend on them.

### Identification (device/lib.rs `DeviceProfile::identify`, system/profile.rs, fan/main.rs)

Every `clamshell` command and `clamshell-fan` identify the device once, at start, by the same pure
function; `State` gets the profile in `Init` (`State::profile`).

| Transition | Test |
|---|---|
| `start --CLAMSHELL_DEVICE thor, vm, vm-hdr or generic--> that profile` (detection skipped) | device `identity_uses_exact_compatible_entries_dmi_and_an_explicit_override` |
| `start --the device tree's compatible has the whole entry "ayn,thor"--> thor` (a longer entry such as `ayn,thor-other` doesn't match) | same |
| `start --DMI's sys_vendor "QEMU" or product_name "QEMU Virtual Machine"--> vm` | same |
| `start --otherwise--> generic` | same; system `kernel_identity_is_read_from_the_supplied_root_and_unknown_overrides_fail` |
| `start --an unknown CLAMSHELL_DEVICE--> exit [the error names it]` | both |
| `start --an identity file missing--> read as empty`; unreadable otherwise: ClamShell logs it and reads it as empty, the fan daemon exits 1 | the system test (missing files); the fan daemon: GAP |
| `generic --clamshell --drm--> exit [no connector for the top screen]`, as for a named connector absent or not connected (`drm/mod.rs` `choose`) | GAP; the VM suite runs the DRM session with the vm profile |

### What is detected, and the profile's hints

What the hardware reports wins; the profile's value is used only when nothing is reported; with neither,
the fact stays unknown and its UI is dimmed, not hidden.

| Fact | Precedence | Test |
|---|---|---|
| the screens (`drm/mod.rs` `choose`) | the connector the profile names; the mode the kernel set, else the preferred one, else the first; turned by the profile's rotation | the VM suite (Virtual-1 and -2); on the device (DSI-2, DSI-1) |
| an external display (`drm/external.rs`) | any other connector connected; its mode by `external_mode`, never turned | compositor `external` tests; the VM suite (Virtual-3) |
| each screen's size in millimetres (`screens.rs` `shown_millimetres`), and from it the second screen's density, the virtual touchpad's resolution (`Panel::pixels_per_mm`) | the connector's millimetres, else the profile's (the Thor's bottom panel only, 65 by 75), turned as the screen is; else none, and no virtual touchpad; nested, the profile's only. The density is the longer side's, pixels taken as square | compositor `a_panels_millimetres_are_its_connectors_else_the_profiles_turned_as_shown`, state `a_panels_density_is_its_longer_sides_taking_pixels_as_square`; VM `touchpad` |
| a backlight's label (`levels` `backlight_label`) | the backlights found; one named as the profile's top or bottom hint reads "Top screen" or "Bottom screen", any other its kernel name | levels `the_thors_backlights_by_their_screens` |
| an absolute input device's screen (`drm/input_areas.rs` `screen_of`) | the profile's entry for it; else, for a touchscreen, the profile's catch-all; else the top screen | compositor `an_input_device_is_on_the_screen_the_profile_names_it_on` |
| the auxiliary button (`system/input/pad/device.rs`) | an evdev device of the profile's name and key, looked for when a controller opens; its presses become the auxiliary role; without the hint, none | device `physical_back_codes_are_normalised_and_missing_auxiliary_controls_stay_absent`; VM `pad_guide` |
| Back | the profile's physical code becomes the Back role, in events and on resynchronisation, and is kept off the virtual pad | system `control_normalisation_preserves_other_keys_and_axis_codes`, device `physical_back_codes_…` |
| X and Y | the controller's driver read from its sysfs link; a driver in the profile's `letter_code_drivers` swaps them | device `button_conventions_are_facts_about_the_detected_driver`, system `x_and_y_swap_between_letters_and_places` |
| the built-in controller (`Controls::builtin_driver`) | the controller whose sysfs driver is the profile's (`rsinput` on the Thor); the gyro and the AYN button go with it, to whichever player it is given; without it there (or without the fact), with the first controller, and the sensor hub only then with any (`place_extras`) | on the device; VM `pad_guide`, `gyro_sleep` (the first controller) |
| motion (`pad/mod.rs` `place_extras`, `find_motion`) | one gyro, for the built-in controller if it is there, else the first controller: its evdev motion sensor (by unique id where both have one, else by name or physical path; `a_motion_sensor_pairs_with_its_controller`), else the profile's sensor hub (QRTR service, rate, clock, axes; datagrams only from our node's name service and the hub where it is announced, `datagrams_count_only_from_the_name_service_and_the_hub`) where that controller may have it, else none; looked for only while it is in use (see "The gyro's stream"), and then again after waking and when its controller goes; its samples go to that controller's player | device `only_the_physical_profile_claims_a_sensor_hub`, sensor hub `the_thors_frame_is_turned_a_quarter`; VM `gyro_sleep` (evdev); the hub on the device |
| the panels' colour (`drm/`, `nested.rs`) | DRM: the profile's description of each screen; nested: the host's, once its colour management answers, else sRGB | device `panel_facts_preserve_the_documented_headroom_without_claiming_a_ten_bit_link`, `tests/device_profiles.rs` `panel_queries_follow_the_selected_profile`; which one is used: GAP |
| the canvas (`src/session.rs`, `server.rs` `resize`) | DRM: the screens' modes, turned; nested: the profile's preview size; a host resize keeps the screens' width ratio, at least 4×4 and 2 px a screen | compositor `requested_preview_geometry_sets_the_initial_canvas_and_resize_ratio` |

### Refresh calibration without the profile's entry (system/display/refresh.rs)

The Device view's Refresh row is under Device view. Without `refresh_calibration` in the profile:

| Transition | Test |
|---|---|
| the row reads Unavailable, dimmed, still tappable | GAP (the snapshots use the Thor's profile) |
| `Idle --tap--> Running [CalibrateRefresh, the bottom screen off]`; no program is started, and `RefreshCalibrated(Err)` answers it: `Done(Err)` | refresh `a_profile_without_calibration_reports_unavailable_without_running_a_tool`, device `the_refresh_calibration_runs_once_at_a_time_and_says_how_it_went` |
| `thor-panel-calibration` takes its facts from `clamshell device panel` (rates, attributes, step, tolerances) and exits saying there is no panel to calibrate when they are null | `panel_queries_follow_the_selected_profile`; the frame length search on the device |
| a frame_len_120 that leaves 2 by 4 tints the panel (`tints_at_2_mod_4`, github.com/armada-os/armada/issues/874): the measuring's steps of 4 never reach one; one it starts from, or a saved one it keeps, is written and saved as the multiple of 4 below, said on stderr; `/usr/lib/thor/panel-calibration` applies a saved one the same way, logged as a warning | device `the_refresh_calibration_steps_never_reach_a_tinting_value`, `panel_queries_follow_the_selected_profile`; package-recovery `PanelCalibrationTool`, `test_a_tinting_frame_len_120_is_applied_as_the_multiple_of_4_below_and_logged` |

### Charging (system/power/tuning.rs)

The tuning thread chooses how to hold the limit once, at start, and finds each power supply's attributes
and the OEM switches again at each settings application and every 30 s while the Charge limit is under
100.

| Transition | Test |
|---|---|
| `start --CLAMSHELL_CHARGE_LIMIT current, threshold or firmware--> that way` | `detected_controls_take_precedence_unless_the_profile_records_a_firmware_quirk` |
| `start --the profile's prefer_current (the Thor: its firmware ignores the threshold)--> current`; otherwise `detected` | same |
| `detected --the supply has charge_control_end_threshold--> threshold [the limit as end threshold, current at its most]`; `--the threshold gone--> current` | same |
| `current`: current 0 at or over the limit, the most again 5 below; the threshold is left alone unless a limit (1-99) is left there, which is lifted to 100 | `a_charge_limit_holds_at_the_limit_and_charges_again_five_below`, `the_end_threshold_is_written_only_to_hold_a_limit_or_lift_one` |
| a threshold write that fails other than for access (the Thor's firmware times out, ETIMEDOUT) → warned once that the firmware doesn't take a charge limit as its end threshold, not as missing write access | same |
| `firmware --both switches there (named by the profile), limit 80--> [the 80 % switch on, charging on, current not held]`; switches missing or another limit: held as current | `firmware_switches_require_both_detected_attributes_and_use_the_supplied_names` |
| `any --Bypass (0)--> [current 0, threshold 100; with the firmware's switches, charging off]` | same |
| `any --the session ends--> [limit 100: threshold 100, current at its most, switches reset]` | same |

Whether the firmware honours a write is checked on the device. On the Thor (2026-11-12): the threshold
reads 0 and its writes time out; 0 written to `constant_charge_current` with the charger in took the
battery's current from +689 mA to 0 at once, so the limit and Bypass are held by the current there.

### Stick lights (system/lights.rs, device/lights.rs)

The lights thread writes each `Effect::Lights` it is sent (the latest of those waiting) to the LEDs the
profile's `lights` names: per LED, `multi_intensity` the colour at full brightness in the profile's
channel order (the Thor's blue, green, red), then `brightness` the percent of its `max_brightness`, at
least 1 while lit; off is all zeros. The power group may write them (thor-system's `73-thor-power.rules`).

| Transition | Test |
|---|---|
| `--Lights([left, right])--> [each stick's LEDs written]` | `a_colour_is_written_in_the_devices_channel_order_and_its_brightness_scaled_to_the_leds`, `the_leds_are_written_and_left_off_at_the_end`; device `the_thors_channels_are_written_blue_green_red`; the colours on the device |
| no lights in the profile (a desktop, the VM) `--Lights--> nothing`, said once at info | `missing_leds_are_a_logged_failure` |
| the profile's LEDs missing or not writable `--Lights--> nothing written`, the first failure a warning, then debug until a write succeeds | same |
| `--ClamShell ends (Handles dropped)--> [every LED off]`, and nothing written after | `the_leds_are_written_and_left_off_at_the_end` |
| suspend turns the LEDs off (Armada's kernel); `Resumed` sends them again (state, `the_lights_in_force_are_sent_when_they_change`) | on the device |

### Display modes and the Refresh tile (state/presentation/modes.rs, state/apply/settings_tab.rs, compositor/drm/)

`DisplayModes` holds at most 32 sorted, unique rates (1 to 1000 Hz) and the rate at start; the profile gives
none.

| Transition | Test |
|---|---|
| `unknown --Reading::DisplayModes at the DRM host's start (the top connector's rates at its current size, the start rate)--> known`; nested sends none and stays unknown | `rates_are_bounded_sorted_deduplicated_and_never_invented`; the DRM report: the VM suite, the device |
| `any --DisplayModes--> replaced`; the saved Refresh unchanged; effects only if the rate wanted changes | `refresh_taps_follow_announced_modes_and_reports_never_change_saved_choices`; the randomized test; `allocations_per_event` |
| Refresh tap: 0 ("as is"), then each rate: `--tap--> the next`; `--a value not listed, or no rates--> 0` [Save(Settings); Apply and Compositor::Refresh when they change] | `refresh_taps_follow_…` |
| the rate wanted: a running calibration's, else the last launch's settings until its window shows, else those in force; Refresh 0 under a frame cap the start rate isn't a multiple of: the highest rate the cap divides (the tile says "for the cap") | `a_cap_as_is_gets_a_rate_it_divides`, `what_the_outside_starts_without_goes_out_at_the_first_event`; the randomized test |
| the compositor: `Refresh(0)`, the start mode; `Refresh(hz)`, the nearest mode of the top screen's size | compositor `the_mode_for_a_refresh_is_the_nearest_or_the_screens_own` |
| no rates: the tile dimmed, still tappable | GAP |

### The fan daemon without a policy (fan/main.rs, packages/clamshell/clamshell-fan.service)

| Transition | Test |
|---|---|
| `start --the profile has no fan--> exit 0` (with `--safe` too); `Restart=on-failure` leaves it stopped | device `unsupported_profiles_do_not_invent_a_curve_and_known_curves_are_ordered`; the exit itself: GAP |
| `start --identification fails--> exit 1`, restarted every 2 s | GAP |
| `start --a policy--> running` on the profile's hwmon and curves | `waits_for_the_fan_then_takes_it_and_sets_it`, `a_different_board_policy_changes_interpolation_and_fallback_without_device_checks`, `stopping_leaves_it_at_the_safe_speed`; on the device |

The Fan tile is dimmed when the profile has no fan (GAP).

## Session ownership (clamshell/src/instance.rs)

Before loading saved state, opening the control pipe or starting threads, the session takes an exclusive,
non-blocking lock on `session.lock` in ClamShell's runtime folder (`Paths::own_runtime`,
`$XDG_RUNTIME_DIR/clamshell`), held until it exits and closed on exec. One-shot commands (`ctl`,
`--launch-env`, ...) don't take it. The file is never removed: one inode, so two processes can't lock
different files at the same path.

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| unowned | a session starts | owned | the state loaded, the compositor started | `another_session_is_refused_until_the_owner_exits` |
| owned | a second session, nested or DRM | owned | the second says so and exits; the first goes on | same; `tests/nested-compositor.py` (both kinds refused, the first still usable) |
| owned | the owner exits or crashes | unowned | the kernel releases the lock | same |
| any | another runtime folder | | independent sessions (the nested test's, the VM's) | `separate_runtime_directories_are_independent` |
| unowned | no runtime folder, or one that can't be used | unowned | an error, and exit: no other folder | `missing_or_unusable_runtime_is_an_error_without_a_fallback` |

Two sessions reading one control pipe could have shared its commands between two views; the lock
prevents the second reader.

## The device's packages (packages/; tools/tests/package-recovery.py)

The boot files (thor-boot):

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| slot A selected | an update | slot B prepared | the inactive slot filled; the selected one never written meanwhile; a slot being filled is named by no entry (the previous kernel's entry removed and synced first) | `BootRecovery` |
| B prepared | complete and synced (the slot's, KERNEL's and EFI's renames synced to the card before the entry's: FAT orders no metadata writes) | B selected | the entry renamed: the commit point; the roles swap | `BootRecovery.test_the_files_the_entry_names_reach_the_card_before_its_rename` |
| any | a failure before the entry's rename | A selected | the slot left intact; a retry replaces the inactive slot | `BootRecovery` (failures injected before and after each rename, the real boot-image packer, repeated alternation) |
| B selected | the slot left records its kernel | B selected | `thor-prev.conf` names it ("…, previous kernel"), `/var/lib/thor/boot-releases` both releases | `test_the_slot_left_is_a_second_entry_and_its_kernel_is_kept`, `test_a_slot_that_records_no_kernel_makes_no_previous_entry`, `test_a_failed_update_leaves_no_entry_naming_the_slot_it_was_filling` |
| any | a second thor-boot, or thor-firstboot editing the entry | waits | `/run/thor-boot.lock` | `test_a_second_run_waits_for_the_first`, `SwapRecovery.test_the_entry_is_edited_under_thor_boots_lock` |
| ABL path | an update | | one complete `/KERNEL`, the newest kernel only | `BootRecovery` |

A real power cut on FAT, and booting the previous entry, are device checks.

Kernel modules (thor-modules): before an update the running and installed kernels' trees are copied
(`keep`); after it each copy goes back where the update removed its tree, else is dropped (`restore`,
thor-boot's first step); at boot, copies left are restored, then each tree neither the running kernel's
nor owned by a package is removed (`clean`), and any other failure of pacman removes nothing and fails
the unit. Test: `Modules` (`test_clean_keeps_the_card_slots_kernels` among them).

| From | Event / condition | To | Effects | Test |
|---|---|---|---|---|
| first boot, no swap | enough free space | swap made | the file valid, fstab reconciled atomically, activated (not twice), resume configured, marked done | `SwapRecovery` |
| any | activation, the resume offset or the boot's publication fails | not done | the marker left out; a retry does what is unfinished | same |
| first boot | not enough space | done | no swap on disk | same |
| sensor registry missing or empty | generated and validated in a temporary folder, synced, renamed | published | a failure leaves no partial registry and can retry; a complete one keeps its learned data; unknown non-empty data is refused and kept | `RegistryRecovery` |

## Interactions

| From | Route | To | Test |
|---|---|---|---|
| the Library play, Continue, Open in, Pin | queued `Event::Entry` | session, dock | the Library tests |
| launch of a group / a built-in | `Session::launch` returns what to do instead | the Library, Device view | `a_group_started_…`, device tests |
| plays ended | settle fills a reused buffer, then `library_view.record_play` | the Library | tests `a_launchs_start_and_end…`; the Library `a_play_recorded_keeps_library_views_place_and_focus` |
| a game starting | settle returns it | bottom (`unwake`) | `dark_for_a_game_…` |
| notices | `&mut NoticeSlot` | bottom | per area |
| settings in force | parameters to launch and background; sync Apply | session, system | settings tests |
| refresh rate | sync `Refresh(hz)`: a launch's rate from its launch, the settings in force's when applied, whichever came last (a refresh calibration's while it runs); sent when it changes | compositor | tests `the_refresh_rate_follows_a_launch_at_once_then_the_settings_in_force` |
| screens' power | sync `Outputs{top, bottom}`: top is the screens on (idle), bottom the second screen as set (and off while a refresh calibration runs); sent when either changes. The compositor turns the screens off and on (DRM); how it is carried out is checked on the device | compositor | tests `the_screens_power_is_sent_when_it_changes`, idle and screen tests |
| program in force | settle → pad mouse; sync Apply, Keymap, PadRoute (keymap before route: the pad thread takes the game's keymap before it has the pad) | pad, system | `a_game_coming_in_front_gets_its_settings_then_its_keymap_then_the_pad`, `a_keymap_and_route_changed_in_one_event_are_sent_keymap_first` |
| front, tab, listening, dock move | `reconcile_pad` | pad | pad tests |
| windows down, program, battery, refresh, editor | `power()` for the bottom screen | bottom | screen tests |
| idle stage | sync: dim and Outputs; status watch | levels, system | idle test |
| tabs | sync watches; `left_tab` closes the dock menu, releases levels, resets the time page, closes the Power tab's menu, drops a Restart or Shut down waiting for its second tap | dock, levels, status | per tab; `leaving_the_tab_resets_it_to_its_main_page` |
| profile (keymap) chosen/deleted/made own | queued `Event::Profile(kind, ProfileEvent)` → prefs, the kind's setting | settings | keymap tests |
| device view, files, keymaps naming | queued `EditOnKeyboard` / editors | bottom | per area |
| Library read | problems notice, the Library reload (with it the runners paused together), runner keymaps, dock pins, FetchFirst | bottom, session, keymap, settings, dock | tests `new_library_problems_are_said_once`, `a_library_read_updates_the_runners_paused_together`, `a_library_read_while_fetching_asks_for_library_views_view_first_again`; the Library `listings_outlive_…`, `a_library_read_keeps_what_is_typed`; settings `a_runner_gets_its_keymap_once`; dock `pins_of_entries_gone_…` |
| Power tab quit | queued `Event::Entry` | session | `a_rows_menu_quits_…` |
| any event | settle `follow_lists` | every scroll | `a_list_changed_by_any_event_…` |
| Power tab Restart / Shut down | queued `Event::Entry(id, Quit)` per running entry, then settle `follow_power` | session | `programs_close_before_the_power_goes_off` |
| Tools' Sleep, Restart, Shut down | `Session::launch` returns `Instead::Power` → `State::on_power` | power | `the_tools_entries_go_the_same_way` |
| battery warning | `Sys::battery_warning` returns it, `State::notify` takes it | notifications | status battery tests |
| critical notification | `State::notify`: `idle.own_input`, `Bottom::light` | idle, bottom | notification tests |
| bottom screen lit | settle step 15 reads `bottom_lit()` after idle and power | notifications | `a_notification_waits_for_the_bottom_screen_…` |

Effects answered by events: Launch → Units / LaunchFailed; Adopt → Units; EndRun / EndProcesses → Units,
Windows, Tray; Close → Windows; Tray Activate → Windows; FindIcon → Icon; CalibrateController →
Calibration; CalibrateRefresh → RefreshCalibrated; CalibrateGyro → GyroCalibrated; Account → AccountChanged and
Account; AskAwake → KeptAwake; Sleep → Busy or Resumed; Power → PowerFailed, Resumed (Sleep), or the session's end; Screenshot → Screenshot; PadRoute(Listen) →
Listened; Watch → readings. Freeze, RunnerCommand, Enqueue, saves, NotificationClosed and ActionInvoked
are not answered.

## Invariants (for the randomized event-sequence test)

After every event (checked by `random.rs`, `random_event_sequences_keep_the_invariants`):

1. **Settle and sync converge:** settling and syncing again (checked every 32nd event, the comparison
   being of the whole state) changes nothing, sends nothing and queues nothing; running sync again
   emits nothing.
2. **What was sent mirrors the state:** the last PadRoute is `pad().route()`; each player's last Keymap (up to the count) is its
   keymap in force; Status is watched iff the screens are on; Account iff the UI is up and the account is
   unread or unreadable, or the Device view or Setup is in front with the screens on; the last Apply is the entry waited for to come in front and its settings, else `(program, in_force)`; the last Outputs is (screens on, bottom on);
   the last Refresh is the calibration's rate while it runs, else the rate of the settings applied,
   at the modes known.
   Once ClamShell set a brightness level, the last Brightness is that level, or a third of it (at
   least 1) while dimmed. The last SizeTouchpad is the second screen's layout, or None while its
   pixels or millimetres aren't known.
   At most one tab's watch is on, and it is the open tab's (or the battery's, for the dock's menu).
   Once the UI is up, the last Lights is `lights_shown()`. The last save of the settings, keymaps,
   curves, light sets and window rules, once one was sent, is what the state holds (except while a
   slider is held, which saves when let go).
3. **Pad route:** consistent with claimant, listening, dock move and overview; reconciling again changes nothing;
   the focus ring shows only when the route is Ui, or after a hold on the Library's selected entry opened its
   actions with the pad elsewhere, until the next touch hides it (the ring is what shows the actions are
   open, S24 in the history notes; the focus may move meanwhile, as when the Device view opens).
4. **Session:** live window ids and running ids unique; at most one selected top window and one window placed
   below; remembered selections belong to their top groups; keyboard focus is absent or names
   a live window that is shown (`Session::shown`, on either screen), except focus the compositor reported
   (`WindowEvent::KeyboardFocus`), which may be anywhere until the session moves it; at most one launch
   waiting per entry, besides launches of a launcher's entry that hand it a game (`launchers::headless`),
   which the running launcher takes over; no launch waiting with its unit listed in
   units; Ours ⇒ a unit of it is listed; Found ⇒ not, except in the event that found it (an earlier
   instance's scope may still be listed; the next event's `follow_units` makes it Ours); program in force
   is running and is the selected top
   window's owner when it has one; quitting ⇒ running and not paused; paused ⇒ Ours; suspended ⇒ paused;
   at most one selection per group; every window has a group once the event is settled, except one of
   a program still starting (its app id launching). Stacks: the top screen's window is the topmost of its
   stack; the bottom screen's window is a stack root; `has_other_top_window` is true exactly when stepping
   would change the top window's root (the group in front has another top-level window, and the top
   window's root is one of them). Each window recorded as sent down is open and recorded once, and one
   recorded with a rule is a stack's root (Up finds it by the root). The front intent
   (session/intent.rs) has a deadline not passed and no further than the longest wait, and waits for a
   launch starting or listed, or an entry that runs; once its launcher is due in front
   (`LAUNCHER_SHOWN_AFTER`), the launcher has no window on the top screen left behind.
5. **Dock:** ids unique; every running entry is on it; every item is pinned, running or being moved.
6. **The Library:** the cursor within the list (the selected entry is worked out as the one at it); the collection index in
   range; every entry listed matches the filter.
7. **Lists:** every scroll offset within its ends.
8. **Bottom:** dimmed ⇒ no windows shown; the chosen tab differs from the tab only on Keyboard; the editor
   shown is the shown tab's; the Touchpad tab ⇒ pointing.
9. **Profiles:** the open keymap screen's keymap exists; its layer exists; every player's keymap, the
   tone curve and the lights chosen at any level exist (0 being Default or Off).
10. **Settings:** no empty override; no global-only setting in overrides.
11. **Effect stream across events:** Freeze alternates per slice, starting frozen, while a unit of it is
    listed (a slice whose units are all gone is gone, and starts thawed again), except after the freezer
    is started again (`Event::Restarted`), when every slice is sent as it should be; each slice of ours is
    frozen as last sent exactly while its entry is paused; no second EndRun (not
    forced) for a key until it is quit again or launched; at most one RecordPlay per entry per event, and
    only for an entry that ran before it; no Launch for an entry already launching (one given up in the
    same event may be launched again, as a Steam game whose window is there is).
12. **Notifications:** at most 32 held; ids unique; none past its time; a time runs only while the bottom screen is lit;
    every NotificationClosed names one held before the event and gone after it, once; an ActionInvoked
    names one held with an action and is followed at once by its NotificationClosed.
13. **Setup:** no Launch while the account holds programs (unread, unreadable or without a password);
    while Setup is needed, it is in front; an account that failed to read has a read again due, within
    60 s, and only it.
14. **Controllers:** each listed once; the count last sent in `Players` is the state's, and each
    controller's player is the one last sent for it, or player 1 if none was (the pad thread's default).
15. **The power key:** a release that sleeps (`Power(Sleep)`) follows a press on lit screens, held under
    1 s, 3 s or more after the last `Resumed`.

The generator draws events valid for the current state: taps, holds and presses on the targets shown
(the Library's only while the Library is in front, the Device view's while it is open, the tab's), Focus only while
the route is Ui, the Library's pad events only while the pad is on the Library, a touch's HideFocus before its press,
Listened only while listening, notifications sent (any urgency, timeout and action), closed by their
program, tapped and dismissed (mostly ones held), and results only after their requests (a unit or
LaunchFailed after Launch, a unit ending after EndRun or by itself, windows closing after Close or by
themselves, the calibrations', account's and screenshot's answers, Busy or Resumed after Sleep, a refusal or a wake after Power), the power key down and up (a press, a hold, a long press's 6 s), the
controllers connecting, going and their rows stepped, the account read early in most runs (late in some, holding programs meanwhile; no helper and failed reads
among those drawn later), apps' file chooser requests (asked by a window's process or none, from a
folder or none; open, save or save several) and their closing, and the library read again by a rescan or
after a write. A small model of the
compositor and systemd follows the effects (focus, moves, windows down). The library holds a Steam game
(ff6) and Steam, a Heroic game (launched through Heroic) and Heroic, a Lutris game and Lutris, an app
handed over to another program (desktop:firefox), an enqueue runner's album, a browsed file, a group (the
series), the Device tool, and any program may open several windows, now and then a dialog of one already there in its program; stray windows, a landed Steam game's
or app's window, windows marked with a launcher's game mark (`WindowFacts::game`, in Steam's scope, a unit
of ours or none), a launcher's windows while one of its games launches or is waited for (a dialog
promotes its group; another window opens behind and comes in front once the game has waited 30 s), and a stray program's tray icon come and go; a closing window is often the one opened last. Clocks advance mostly
by 0-3 s, sometimes by up to 400 s, and now and then by 15-25 minutes to sleep.

It runs 8 fixed seeds × 4000 events with the other tests (about 1.5 s in the debug build). More seeds:
`RANDOM_SEEDS=2000 cargo test -p clamshell-state --release random` runs seeds 1 to 2000,
`RANDOM_SEED=x` one seed, and `RANDOM_EVENTS=n` sets the events per seed. A failure prints the seed, the
event's number, its effects and the 20 events before it. 3000 seeds × 5000 events passed after the fixes
of S50 and S51 (history notes), and again with launcher marks, launcher dialogs and the focus and stack
invariants, after fixing the keyboard left on a window displaced from below, a found program's Move
taking another program's dialog, and a reader's restart losing the off of a tab left in the same event.
