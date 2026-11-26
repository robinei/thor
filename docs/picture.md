# Picture: curves, anti-aliasing, upscaling, sharpening, frame generation

How a game's picture is changed on its way to the screen, as one design: what the user sees and sets,
and how the compositor and the launch do it. The tone curve (`docs/history/compositor-mvp.md`, phase 2h) is the
first part of it and is done; the rest follows the order in "Phases" below.

## Three layers

1. **In the game, through OptiScaler** (Proton games with an upscaler of their own: DLSS 2+, FSR 2+,
   XeSS). OptiScaler is a DLL loaded next to the game (`WINEDLLOVERRIDES`; Proton-CachyOS 11 does it with
   `PROTON_USE_OPTISCALER=1`, copying nothing into the game's folder). It takes the game's upscaler calls
   and runs another upscaler, and can add frame generation (FSR's or XeSS's), with the game's motion
   vectors and depth, before its HUD. It is the best quality there is, where it works. **Whether it works
   on the Adreno is unknown**: FSR 4 needs RDNA 3 or 4; FSR 3.1's upscaler and frame generation are DX12
   compute through VKD3D, which Turnip can run in principle, but no one reports it, and VKD3D is the
   Adreno 740's weak spot. So it is a test on the device first (Phases).
2. **In the compositor, for any window** (native, Proton, emulators, Android): the colour profile and the
   clarity settings. It sees only the finished picture, HUD included, with no depth and no motion vectors, so it does what
   needs neither: the curve, anti-aliasing (SMAA), scaling (FSR 1's upscale or a plain filter),
   sharpening.
3. **Frame generation:** OptiScaler's, where layer 1 works. Generating frames in the compositor without
   motion vectors (as Lossless Scaling does; `lsfg-vk` brings it to Linux as a Vulkan layer) is left open:
   it costs the GPU most when it has least to spare, and adds latency.

Not done: ReShade itself. Its compiler and presets would be a large C++ dependency, and its best-known
effects (ambient occlusion, depth of field) need the depth buffer, which only layer 1 sees. The few
effects worth having are written for our shaders instead.

## What the user sees

Every setting is a tile in the settings grid (five columns, four rows), as the others are: a tap steps to
the next value, a long press opens the tile's menu (below). No screens in between.

- **Colour** (the tone curve tile): the curve profile, as now: a game's own, Default colours, the named ones. Tapping
  steps through them; the menu is the picker, with the edit screen (the plot and the curve's rows: black
  point, contrast, SDR white, highlights from, highlights to (a share of the screen's room above white,
  so a curve means the same on any screen), saturation), and below them the program's HDR content peak,
  a setting of its own rather than the curve's. A LUT for colour grading, if it comes, is part of this
  profile.
- **Clarity**, five ordinary settings, each a tile, with the All / runner / game levels every setting
  has (Integer set once on a pixel-art emulator's runner, 1280×720 on one heavy game, the rest inherited):
  - Resolution, the screen as the game sees it: Native (1920×1080 on the Thor), 1600×900, 1280×720,
    960×540, 640×360; on another screen the same fractions of it (⅚, ⅔, ½, ⅓). The tile shows the size.
  - Scaling, whenever the game's picture is smaller than the screen, whoever chose its size: Bilinear,
    FSR (a CRT look, if it comes, is one more).
  - Size, for a program's main windows (not its dialogs or popups): Default (a game's fitted in its
    picture's shape, any other program's at its own size, a window of a fixed size other than one its
    screen told it centred), Fit, Integer and Stretch, these three whatever the window's size. Integer
    shows the picture at the largest whole multiple of its buffer that fits, centred and nearest-neighbour
    whatever Scaling says (which it dims), so every pixel is a square of whole screen pixels; nearest at
    any other factor makes pixels of uneven width, which shimmer. ½ and ⅓ (960×540, 640×360 on the Thor)
    fill the screen; a game's own 640×480 shows at 2× between bars. Stretch fills the screen, its shape
    aside. A picture of another shape than its window (a mode stretched over the screen, or Wine's between
    its own bars) is fitted in its own shape at the other sizes. An X11 game's window fixed at one of
    Xwayland's modes (Wine switching mode under X11) counts as at a size its screen told it.
  - Anti-aliasing: Off, FXAA, SMAA. FXAA is one pass and softer (it smooths fine detail and text along
    with edges); SMAA finds edges by their patterns and leaves detail, in three passes.
  - Sharpen: Off, 25, 50, 75, 100 %. CAS, or FSR's own sharpening (RCAS) when Scaling is FSR, so it is
    never sharpened twice.
  Defaults: Native, Bilinear, Off, Off.
- **In game** (Proton games), two more tiles, once layer 1 is known to work on the device: Upscaler (the
  game's own, FSR 3.1, XeSS) and Frame generation (Off, FSR, XeSS).

**A tile's menu** (a long press, or holding A): every value of the setting, to pick one directly, and
Reset to the level below ("Reset to All's: Native") when this level overrides it. A profile tile's
menu is its picker (with New, and each profile's Edit, Rename, Duplicate, Delete), with the same Reset.
Reset for a whole level stays its own tile.

Tiles that do nothing for this game are dimmed with why, never hidden (Scaling with the picture at the
screen's size); so are rows of the
curve's edit screen (the curve's peak for an HDR game). No combination is refused: SMAA before Integer
blurs pixel edges, and the levels are where the sensible combinations are kept. One rule keeps the layers
from fighting: **with an upscaler in the game (In game's Upscaler, or the game's own temporal one), the
compositor's anti-aliasing and scaling are off** and dimmed ("the game upscales"); sharpening stays,
for those who want more.

The FPS tile and the HUD count frames shown, generated ones included; with frame generation on they say
so ("60 fps, 30 rendered"). The frame rate cap applies to frames shown.

## How it is done

**Layer 2, per window: SMAA when on, then one final pass, with one pass more only for FSR with
sharpening.**

1. SMAA at the game's own resolution: three passes (edges, blend weights, blending) with its two lookup
   textures. Fixed shaders, compiled once.
2. The final pass, into the scene at the size the window is shown at: it samples the game's picture
   (Nearest or Bilinear, as the texture is sampled; FSR 1's EASU, which reads the source around each
   pixel; CAS in its scaling mode, which sharpens and scales at once), then decodes, applies the curve
   and converts to the scene, as the input shader does now. EASU works on the signal (gamma or PQ), as
   it is before decoding.
3. Only with FSR and sharpening: RCAS reads the upscaled pixels around each pixel, so EASU writes to a
   texture first and the final pass sharpens what it reads from it.

The anti-aliasing comes first so that the upscale doesn't enlarge jagged edges (AMD's own advice for
FSR 1); sharpening once.

Passes before the final one, by what is set, each the fewest it can be:

| Set | Passes before the final one |
|---|---|
| Sharpening (CAS), Integer, Bilinear, FSR unsharpened | none: all in the final pass |
| FSR shown one to one | none: it upscales nothing, so it is sampled as it is and sharpened by CAS |
| FXAA or SMAA's blending, shown one to one or at Integer, unsharpened | FXAA none; SMAA two (edges, weights), its blending in the final pass at the texel's centre |
| FXAA with Bilinear, FSR or sharpening after it | one, at the game's resolution |
| SMAA with Bilinear, FSR or sharpening after it | three, at the game's resolution |
| FSR with sharpening | one more, EASU at the screen's resolution; RCAS in the final pass |

Fusing further costs more than it saves: SMAA's blending or FXAA inside EASU would be done for each of
EASU's 12 reads at the screen's resolution, where now it is done once per game pixel; EASU inside RCAS
would be done five times per pixel, so AMD's own FSR 1 is two passes. Before scaling or sharpening the
anti-aliased picture is read around each pixel, so it has to be in a texture. Textures between passes
are bytes for SDR, half floats for HDR; SMAA's blending in the final pass binds its weights to a second
texture unit around Smithay's draw (see Smithay below), and the window is then drawn whole each time
its buffer changes, as the blending reaches past what the client damaged. A stage switched off costs nothing: no pass, no texture. Intermediate textures
exist only for windows that need them, kept between frames, sized to the game's buffer.

**Shaders:** a variant is compiled for what changes the structure (the kind of the surface's transfer
function, how the final pass samples, and whether it sharpens); everything a slider moves is a uniform, so
moving one never compiles. What a client chooses freely in its colour description (its primaries, its
luminances, a power law's exponent) is a uniform too (`render::decode_uniforms`), so the final pass has a
few programs whatever clients describe, and no client can make the compositor compile one per commit.
Branches on uniforms are fine (every pixel takes the same one). Shader compiles stutter on the Adreno,
so variants are compiled when a window maps or a profile changes, never during play, and cached.

**Resolution:** the game sees the chosen resolution as its screen. A client is known by its process
when it connects (its unit: a launch's service, or the scope a found program was moved into; or Steam's
`SteamAppId` for a process Steam started), read on a thread of its own before the client is taken in, so
that its first request is already answered as its game's (reading a process's environment can wait on
the process). A game's client
is told, when it binds the top output, that resolution as the output's current mode, so a game that
picks from the display modes (most Proton games, through Wine's Wayland driver) finds it as the largest
and fills it in fullscreen. It is told once: a change applies the next time the game starts, since Wine
lays its monitors out by their modes and a live change moves them under the game's window. The shared
mode is the screen's and never changes. A game sees only the top output (Wine would make the second
screen a monitor the game may open on), unless it shows a window on the second screen by a rule, as a
dual-screen emulator does. A window fixed at a size a resolution gives the screen fills it, as Wine
shows a game. The game may still choose less itself: Wine and Xwayland then send a smaller buffer scaled
by a viewport, and Scaling and the passes take it as they take any picture smaller than shown.
X11 games through Xwayland, one client for all of them, see the screen's size.

**Layer 1:** ClamShell writes the game's `OptiScaler.ini` from its settings and starts it with
Proton-CachyOS's `PROTON_USE_OPTISCALER=1`. No files are put into the game's folder.

**What replaces what:** `Setting::Upscale` (gamescope's FSR and integer modes, never implemented) goes;
Resolution and Scaling replace it. The curve profiles stay as they are, as the colour.

**Licences:** FSR 1 (EASU, RCAS) and CAS are MIT; SMAA is MIT with its lookup textures; the filters are
ours.

## UI scale

The Thor's top screen is about 6 inches at 1920×1080, some 370 pixels per inch; a desktop program at
scale 1 shows its text and controls at about a third of their size on a desktop monitor. The UI scale
draws programs other than games larger by Wayland's fractional scaling.

**The setting** (`Setting::UiScale`, file key `uiscale`): Auto (the default), 1, 1.25, 1.5, 1.75, 2, at
every level, as the other tiles are. Auto is the screen's own scale, a fact of the device profile
(`Screen::ui_scale`): 1.5 on the Thor's top screen (a desktop of 1280×720), 1.75 on its second (1240×1080
at 419 pixels per inch, denser than the top: about the same size there), 1 on the VM and nested on a
desktop. A chosen value is the same on both screens. A game's windows are always at 1, whatever the
setting says: a game's size on the screen is its Resolution's, which goes on as before; the tile is dimmed
"no effect" on a game's levels and reads "UI auto 1×" there, "UI auto 1.5×" elsewhere (the top screen's).
A window no launch runs (a program started from a terminal) takes All's.

**The mechanism** (`compositor/src/ui_scale.rs`, `geometry.rs`): the state gives each window its scale
(`State::window_ui_scale`: its program's setting on the screen the window is on). The compositor

- tells each of the window's surfaces, its subsurfaces and popups with it, the scale as their preferred
  fractional scale (wp_fractional_scale_v1), and the whole scale above it as their preferred buffer scale
  (wl_surface version 6, so `wl_compositor` is offered at 6), for a client without fractional scaling.
  Each is sent only when it changes. A surface made before its window is known (a client may ask for its
  scale before it gives the surface a role) is told its client's entry's scale on the top screen (`State::process_ui_scale`, by the
  process the client was identified as), and its window's once it is part of one;
- configures the window in its own size: its area divided by the scale, rounded down (1280×720 at 1.5 on
  the top screen; 1097×617 at 1.75), with the bounds the same;
- shows it at the scale (a Native window's `Geometry` scale is at most the UI scale instead of at most 1;
  fitted down if larger, as before). A client that draws for the scale gives a buffer of its size times
  the scale, rounded, in a viewport of its size, and its pixels are shown one to one: at 1.75, 1097 wide
  is shown 1919.75 wide and drawn to whole pixels, the buffer's 1920. One that draws at the whole scale
  above (2 for 1.5) is drawn down from it; one that knows neither is drawn up from scale 1, blurred but at
  the right size;
- gives input in the window's coordinates through the same `Geometry`: a touch or the pointer at the top
  screen's middle is at (640, 360) in a window at 1.5.

The picture passes count a window drawn for its scale as shown one to one (`Geometry::one_to_one` takes the
buffer's size and the surface's), so FSR and anti-aliasing in the final pass behave as at scale 1. Direct
scanout works as before for a buffer in a viewport; one with a buffer scale other than 1 is composed.

**When it applies:** at once, as the other settings in force do. A change of the setting, or the window
moved to the other screen, gives the window a new scale with the state's revision: its surfaces are told
it before the configure with its new size, and until the client draws again its old buffer is shown at
the new scale.

**Not done:** X11 windows (Xwayland, one client for all of them) stay at 1; Steam has a UI scale of its own.
The cursor a client sets is drawn at its surface's size, so it is no larger at a UI scale.

**Tests:** state `a_windows_ui_scale_is_its_screens_unless_set_and_a_games_is_one`,
`the_ui_scale_tile_applies_at_once_and_does_nothing_for_a_game`; geometry
`a_window_at_a_ui_scale_is_configured_to_its_area_over_the_scale_and_shown_at_it`,
`at_a_scale_that_doesnt_divide_the_screen_a_buffer_drawn_for_it_is_shown_one_to_one`,
`a_dialog_at_a_ui_scale_is_centred_at_it_and_one_too_large_fitted_down`; the compositor's
`a_window_at_a_ui_scale_is_configured_by_it_shown_at_it_and_follows_a_change` (a real client with a
subsurface and a popup: the scales told, the configure, the geometry, a touch and the pointer, the setting
changed) and `a_games_window_is_at_one_whatever_its_ui_scale`; `tests/ui-scale.py`, nested, with
`examples/fractional-client` drawing a 1-pixel checker: at 1.5 and, after the tile, 1.75 it covers the
top screen pixel for pixel, the pointer lands at its own middle, and moved to the second screen (where
1.75 doesn't divide the area) it is still shown pixel for pixel. GTK 4 and foot were looked at by eye,
nested at 1.5: sharp, at one and a half times their size. On the device: whether 1.5 and 1.75 are the
right sizes, and the apps people use (Firefox, Qt 6).

## The headroom mode

The Thor's panels take no HDR signal (no PQ, no metadata; an 8-bit DSI link with DSC), so HDR is done
as on phones: while HDR content is in front on the top screen, its backlight is driven above what the
brightness sets and everything on it is drawn that much dimmer, so that SDR white looks as before and
HDR highlights have room above it. The panel's light goes with the backlight's raw value (measured on
the top panel: white at raw 1300 matched grey at linear 1300/4096 with the backlight at 4096), so a
ratio of raw values is a ratio of light. The bottom screen takes no part.

**When:** a window whose content has light above white (`ColourDescription::above_white`: PQ, linear
light, or a description declaring a peak above its white) is in front on the top screen, and the screens
are on (`State::headroom_wanted`). The state sends it with the brightness (`Effect::Brightness{headroom}`),
and the mode ends when that no longer holds (another window or ClamShell's own app in front, the colour
turned SDR, the window closed, the screens off).

**How far** (the brightness thread, `system/display/brightness.rs`): `user` is the top's raw value at
the level times its share (along the curve of `raw`), and the mode sets `available`, `user` times the cap
(4) and at most the maximum, so H = `available / user`. Below 1.2 the mode is off (logged): at a
brightness near the top there is no room. It is on while it is wanted and has the room, so a brightness
lowered while it is wanted brings it in (in steps, as below) and one raised to the top takes it out. A
brightness slid within the mode changes `user` and so H; the backlight stays at its value.

**Steps:** into the mode and out, the thread steps the backlight from where it is to where it goes in
even ratios, 25 steps over 400 ms, and reports each (`Reading::Headroom{user, set, available}`) before
writing it. The compositor draws the top screen at `user / set` of the panel's light, so that `set` times
that is `user` at every step: white stays where the brightness put it. A write that fails is warned of
and the backlight read back and reported as it is, so the picture is never dimmed for a backlight that
didn't rise. Entering and leaving are logged at info with H and the raw values.

**Drawing** (the DRM host, `drm::headroom`): the top screen's encoding is its panel's description with
its reference white at 1/S (`ColourDescription::with_headroom`, S = `set / user`), which the final pass
takes as a uniform (`render::encode_uniform`: the light's scaling to the signal, S here), so no step
compiles a program. Everything on the top screen goes through it: the UI, overlays, SDR windows at 1/S,
and an HDR surface's compression into the screen (`curve_uniforms`' headroom) works within S, as do the
curves (`colour::State::screen_headroom`). While S is above 1 the final pass dithers its signal to 8-bit
levels (`shaders::encoding`: each pixel rounded up or down by a noise fixed to the pixel, which keeps the
average and leaves exact levels as they are), as SDR drawn at a fraction of an 8-bit signal bands. The
drawn description's peak is rounded to the nit, so its scale is within 0.25 % of the backlight's.

**Direct scanout** is off for the top screen while S is above 1 (`Screen::scaled`): neither ClamShell's
own buffers (their colour is the CRTC's, unscaled) nor a window's buffer on a plane (its LUTs are made
for one description) nor the overlay and cursor planes. A window alone is still drawn straight onto the
screen in one pass, which takes the encoding's uniform. Scaling the plane LUTs per step was the
alternative: 17^3 nodes made again and committed at every step, and the CRTC's for the UI, for a mode that
is on only while a video or game plays.

**Clients** are told the most room the mode gives, its cap, whatever the brightness and whether or not
it is on: the top output's description and the preferred one are its panel's with white at 203 nits and
the peak at 203 times the cap (812 at 4; an HDR desktop monitor as KWin describes it), so that a player
tone-maps to it before it sends PQ, which then brings the mode. It doesn't follow the brightness: a
player reads it as it starts (mpv does), and one started at the top brightness, told no room, tone-mapped
everything to white and kept doing so after the brightness was lowered (on the device). What is above
the room there is now is compressed into it by the final pass (`curve_uniforms`' headroom). mpv takes it
as `target-peak=auto` (the package's mpv.conf, its `hdr-out` profile: PQ for HDR video, SDR video sent as
SDR so that it brings no mode).

**Timing:** a step is reported, the state passes it on, and the compositor composes the top screen at
once and commits it for the next refresh (at most a refresh, 8 to 17 ms, plus the composition). The
backlight goes through logind (about a millisecond) and the panel's DCS command on the DSI link, so the
thread writes it a lead (8 ms) after the report, about when the picture flips. A step a frame off its
picture shows white off by one step's ratio (H^(1/25): 6 % at H 4) for a frame. Tuned by the environment
(`CLAMSHELL_HEADROOM_CAP`, `_RAMP_MS`, `_STEP_MS`, `_LEAD_MS`; a cap below 1.2 turns the mode off),
which ClamShell reads at start: on the device, a drop-in for the user's `clamshell.service`
(`systemctl --user edit clamshell.service`, `[Service]` `Environment=CLAMSHELL_HEADROOM_LEAD_MS=12`),
then `systemctl --user restart clamshell.service`.

**Tests:** H from the level, share, cap and the least room (system
`the_headroom_is_the_cap_within_the_panels_maximum_and_none_below_the_least`); the ramp keeping white
(`a_ramp_keeps_white_where_the_brightness_puts_it`, `the_headroom_mode_steps_the_top_backlight_and_reports_each_step`,
`the_thread_runs_the_ramp_to_its_end`); when it is wanted (state, `docs/state-machines.md`, "The headroom
mode"); the descriptions told and drawn (`the_top_panel_is_told_the_modes_room_and_drawn_at_its_scale`,
state `a_screen_with_headroom_keeps_its_light_with_white_at_a_fraction`); the scaling and dithering on the
GPU against the CPU's encoding (`a_screen_drawn_at_a_fraction_of_its_light_is_dithered_to_its_levels`);
no scanout while scaled (`a_screen_whose_light_is_scaled_composes`). On the device: whether a step's
backlight and its frame meet (no flash entering or leaving), the panel's peak, banding, and heat.

Not done: an SDR game with an HDR curve (inverse tone mapping) brings no mode, so on the Thor its curve
still has no room; the bottom screen's white matched to the top's (the gameplan's HDR item).

## Smithay

Where Smithay (the commit `clamshell/crates/compositor/Cargo.toml` pins, 1ca7f76 when this was last checked) is
in the way, worth contributing upstream:

- Texture programs take one texture. Fusing a pass that reads a second texture (SMAA's weights) needs
  raw GL around Smithay's draw: the texture bound to unit 1 before, unbound after, its sampler uniform
  set to unit 1 on every draw of the program (left at unit 0 beside an external texture it is a GL
  error). Upstream: textures as uniforms of custom programs (`UniformValue::Texture`), bound to units
  after the first by the renderer.
- Texture programs are GLSL ES 1.00 (`#version 100`, `texture2D`, no `textureLod` or offsets, no
  integer maths). SMAA needs ES 3.00, so its passes are raw GL in their own framebuffer with their own
  external-texture variant. Upstream: custom programs with a chosen version, the renderer's external and
  debug variants made for it too.
- A frame can't draw into a texture other than its target, so each pass is a frame of its own on its
  texture. Not a cost in itself; noted for when passes are batched.

## Phases

1. **On the desktop, nested and on the VM:** the four clarity tiles on a 5×4 grid (done); the tiles'
   menus, with profile tiles stepping through their profiles on a tap (done); then CAS, Nearest and
   Bilinear in the final pass (done), Resolution (done: vkcube at ½ with Nearest measured as exact 2× in
   the VM), EASU (done, in the final pass), RCAS (done: with Sharpen, EASU goes into a texture kept per
   window, `colour::chain`, and the final pass sharpens it), SMAA (done: the reference implementation's
   three passes, vendored in `colour/smaa/`, as ES 3 programs in Smithay's context, first in the chain;
   they read the game's buffer as it is, an ordinary texture or an external one, copying it only when its
   client turned it; SMAA's picture is in bytes for SDR and half floats for HDR; in the VM it nearly triples
   the share of in-between tones across vkcube's edges), in that order. A window whose passes fail is shown
   without them, logged once; one whose pass's program couldn't be made takes no textures
   (`a_window_whose_pass_failed_takes_no_textures`). Not yet tried: an external buffer through SMAA (none in the VM). SMAA's blending
   in the final pass (done) when shown one to one or Nearest and unsharpened: in the VM vkcube's edges
   have 56 to 59 % in-between tones, 49 % at 960×540 Nearest counted on game pixels. FXAA
   (done): in the final pass when the window is shown one to one and not sharpened after it, else one pass
   in the chain at the game's resolution; in the VM it gives 81 % in-between tones across vkcube's
   edges, SMAA 49 %, none 24 %. Each tested headless against
   reference images computed on the CPU (the shaders' arithmetic mirrored, as the curve's is), and by
   eye nested with a game. Then, found with Big Walk under Proton's Wayland driver and since tested by
   `tests/picture-scaling.py` (done): the passes run on the window's picture, the topmost surface covering at
   least half as much as the largest (Wine draws a game in a subsurface, between its own bars at a mode of
   another shape), whose colour is also the window's and whose place is what is fitted; a buffer a viewport
   scales counts as scaled; a game is told its Resolution when its client connects and sees only the top
   screen (a change applies at its next start, which the tile says); Nearest became Nearest+Integer,
   then the Size tile's Integer; a mode stretched over the screen keeps its shape. The harness launches test games as games in a nested
   session and checks every picture: `pattern-game` as Wine shows a game, SDR, PQ and linear light;
   `sdl-pattern` on Wayland and X11, switching modes; `wine-pattern` under Wine with DXVK, on Wayland and
   X11, and HDR10 on Wayland. Scaling, anti-aliasing and sharpening compare PQ's signal for linear light. The tone curve's edit screen plots the picture's histogram.
2. **On the device (phase 4 of the compositor plan):** each stage's GPU time on the Adreno at 1080p and
   at ⅔; which combinations are affordable. OptiScaler with a DX12 game through VKD3D on Turnip: does FSR
   3.1's upscaler run, at what cost, and frame generation, at what latency. The In game tiles follow only
   if it does.
3. **Later, if wanted:** a CRT shader for standalone emulators (RetroArch has its own); a LUT for colour
   grading; frame generation in the compositor, if measurements leave room.
