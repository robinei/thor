# Steam's in-game overlay under ClamShell

Research from 2026-11-12; nothing is built. On the Thor, Shift+Tab and Guide open no overlay in a game
started from Steam's gamepad interface. This note records how gamescope makes the overlay work, what
ClamShell would need to do the same, and the cheaper checks to make first. It is option D in
`docs/steam-android-plan.md` 1.1 ("a gamescope imitation"), which the plan rejected; this is what it would
take if revisited.

Sources: gamescope at `865a71c4` (2026-11-09), `src/steamcompmgr.cpp` and `src/main.cpp` (line numbers
below are from that commit); `strings` of the x86 Steam client's `steamui.so`, `steamclient.so`,
`steamwebhelper`, `libcef.so` and `gameoverlayrenderer.so`, and its `steamui/sp.js`.

## Two overlays

- Under gamescope, Steam draws the gamepad overlay as an X11 window of its own and gamescope layers it over
  the game.
- Otherwise Steam renders the same UI (window type `OverlayGamepadUI`) off screen and draws it inside the
  game through `gameoverlayrenderer.so`, injected into the game's process. The UI branches on
  `IN_GAMESCOPE` (sp.js, a page flag the client sets). Under FEX the injected library must be the game's
  architecture and talk to the ARM client: unproven on the Thor.

What makes Steam set `IN_GAMESCOPE` is not documented. The likely trigger is `GAMESCOPE_WAYLAND_DISPLAY`
in its environment plus a Wayland connection offering `gamescope_control` (steamui.so and steamclient.so
log "wayland: skipping init because GAMESCOPE_WAYLAND_DISPLAY is not set" and then bind
`gamescope_control`, `gamescope_action_binding`, `gamescope_pipewire`, `gamescope_input_method`).
`gameoverlayrenderer.so` reads the same variable, probably to stand down under gamescope. `-silent` forces
Steam's desktop interface ("ComputeStartupMode: forcing desktopui via -silent"), which ClamShell's cold
launch uses.

## What gamescope does

Set by Steam on its own windows:

- `STEAM_OVERLAY`=1 marks the overlay window (read in `map_win`, l.5993, and on PropertyNotify, l.7261).
  One as wide as the root, or with `STEAM_INPUT_FOCUS` set, is the interactive overlay (the one with the
  highest opacity wins, `DetermineAndApplyFocus`, l.4805); any other is the notification (toast) window.
- `_NET_WM_WINDOW_OPACITY` shows and hides it: the window stays mapped, opacity 0 hides it. The layer is
  painted at `opacity/OPAQUE` (l.2805) and only while above 0 (l.3457, l.8233).
- `STEAM_INPUT_FOCUS`: 0 no input; 1 keyboard, pointer and touch (l.5397); 2 pointer and touch, the
  keyboard staying with the game (l.4892, l.5464; the on-screen keyboard).
- `STEAM_GAME`: 769 on Steam's own windows (`window_is_steam`, l.1322), the appid on a game's (probably
  set by `gameoverlayrenderer.so`; inferred). gamescope trusts it only with `-e` (l.5971).
- `GAMESCOPECTRL_BASELAYER_APPID` / `_WINDOW` on the root: Steam's request for the base layer, e.g. 769 to
  bring Steam up (l.7206, l.4535).

Set by gamescope on the root: `GAMESCOPE_FOCUSABLE_APPS`, `GAMESCOPE_FOCUSABLE_WINDOWS` (X11 window,
appid, pid; l.5336), `GAMESCOPE_FOCUSED_APP`, `_FOCUSED_APP_GFX`, `_FOCUSED_WINDOW` (l.5636), and
`GAMESCOPE_PID`, `GAMESCOPE_XWAYLAND_SERVER_ID` and feature atoms (l.9576; no Steam binary references the
server id). Environment: `GAMESCOPE_WAYLAND_DISPLAY`, `XDG_CURRENT_DESKTOP=gamescope`, and with `-e` the
`STEAM_GAMESCOPE_*` variables (main.cpp l.605, l.1095). Not needed: `GAMESCOPE_EXTERNAL_OVERLAY`
(mangoapp; ClamShell's HUD covers it), `STEAM_BIGPICTURE` (legacy), `STEAM_NOTIFICATION` (unread);
`SteamDeck`, `-steamos3`, `-steampal` switch on Deck behaviour (updates, Wi-Fi) and are best avoided.

Layers, bottom to top: the game, mangoapp, Steam's overlay (premultiplied alpha at its opacity), the
notification at its own position (no input), the cursor. Composition is forced while an overlay shows;
while it has input focus it gets the Wayland keyboard and pointer focus. The gamepad is not the
compositor's: Steam Input reads it; Guide opens the overlay, Guide+A the Quick Access Menu (the same
window). With a keyboard Steam registers hotkeys through `gamescope_action_binding`.

## What ClamShell would do

- **X11 adapter** (`x11/properties.rs`, `wm/`): read `STEAM_OVERLAY`, `STEAM_INPUT_FOCUS`,
  `_NET_WM_WINDOW_OPACITY`, `STEAM_GAME` on every change (14 properties still fit the refresh mask), and
  turn them into a neutral fact, `WindowFacts.overlay: Some(Overlay { shown, takes_input })`, accepted
  only from Steam's processes (else any X11 client could draw a prompt over a game). Write
  `GAMESCOPE_FOCUSED_APP`, `_FOCUSED_APP_GFX`, `GAMESCOPE_FOCUSABLE_APPS`, `_FOCUSABLE_WINDOWS`,
  `_FOCUSED_WINDOW` on the root from the state's front window (its `steam:<appid>` entry; works for
  Wayland games too). `GAMESCOPECTRL_BASELAYER_*` logged and ignored at first.
- **State**: an overlay window belongs to no group and never comes in front, onto the dock, into the
  overview or the window list; configured to the top screen's size; stacked after the front window while
  shown and the front is a game; keyboard focus while it takes input (1 or 2 as above), given back when it
  hides. Home still shows the Library. This fits the rule that launches show only the game: the overlay
  shows only when Steam makes it visible, after the user pressed Guide.
- **Scene**: a window layer with an alpha factor over the game, under ClamShell's overlay (HUD, notices)
  and the cursor; `lone_window` already refuses a second window, so direct scanout stops while it shows.
  Keep the game's dmabuf feedback unchanged so it doesn't reallocate per toggle. Top screen only.
- **Pad**: with Steam's Xbox support off (the default), the game and Steam both read ClamShell's virtual
  pad, so the game also gets the overlay's navigation. Either document turning Steam Input on (plan option
  F), or route the player to a second virtual pad games ignore (`SDL_GAMECONTROLLER_IGNORE_DEVICES`,
  already set by the launch hook) while the overlay takes input.
- **Steam's environment**, only if needed: `GAMESCOPE_WAYLAND_DISPLAY` in Steam's launch environment and a
  `gamescope_control` stub global on ClamShell's display.

## Order of work

0. On the device: whether the injected overlay already works (its library mapped in the running game's
   process; Guide on an ARM64EC game; the Quick Access Menu outside gamescope, Steam issue #13544). If it
   does, nothing needs building.
1. Desktop experiment (1–2 days): record real gamescope (`gamescope -e -- steam -gamepadui`, `xwininfo
   -root -tree`, `xprop -spy` on the root and Steam's windows, Guide and Guide+A) as fixtures; then run
   Steam in the nested session with `GAMESCOPE_WAYLAND_DISPLAY` set, with and without a `gamescope_control`
   stub, without `-steamos3`; find the least that makes `STEAM_OVERLAY` windows appear and whether
   `-silent` blocks it. Decide here.
2. X11 adapter and fixtures (~1 day). 3. Root focus properties (~0.5–1 day). 4. State rules, tests,
   `state-machines.md` (~2–3 days). 5. Scene layer and scanout fallback (~1–2 days). 6. The
   `gamescope_control` stub, if step 1 needs it (~1–2 days). 7. A fake overlay client
   (`crates/compositor/examples/x11-overlay.rs`) and a nested-compositor case, including spoofing from a
   non-Steam process (~1 day). 8. The real overlay on the device.

About 1.5–2.5 weeks, gated by steps 0 and 1.

## Risks and open questions

- Steam's behaviour here is undocumented and may change with any client update; keep the fixtures and
  recheck after updates.
- X11 only on Steam's side (fine: its overlay is an Xwayland window); Steam's on-screen keyboard
  (`gamescope_input_method`) not covered.
- Cost on the Thor: `steamwebhelper` (CEF on Turnip/Zink) renders while the overlay shows, and ClamShell
  composites at the game's rate; whether CEF draws at opacity 0 is unknown.
- Open: what exactly sets `IN_GAMESCOPE` and whether it overrides `-silent`; whether Steam acts on Guide
  from ClamShell's virtual Xbox pad with Xbox support off; toasts (hide, show, or ClamShell notices);
  `BASELAYER` requests (ignore, or show Steam); the Xwayland root's size with two screens; pad routing.
