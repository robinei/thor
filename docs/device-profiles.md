# Device profiles

How ClamShell keeps what is specific to one device in one place, so that another dual-screen clamshell
can be added without conditionals spread through the code. Implemented after the compositor's phase 2,
in small steps. ClamShell keeps assuming two screens, a top and a bottom one.

## Rules

1. **Detect first.** What the hardware announces stays detected at runtime: the outputs' modes, refresh and
   physical dimensions, backlights, the gamepad by its capabilities and its stick ranges, force feedback, the battery,
   cpufreq clusters, the GPU's devfreq, thermal zones, hwmon, the power key and lid. A profile holds only
   what can't be detected. Reported or measured facts take precedence over profile hints; unknown
   values stay unknown rather than receiving nominal desktop or VM defaults.
2. **One place maps the device to its facts, in code.** A `DeviceProfile` is a struct of typed facts,
   built by one constructor per device (`DeviceProfile::thor()`, `DeviceProfile::vm()`,
   `DeviceProfile::generic()`, and `DeviceProfile::vm_hdr()`, the VM with the Thor's panels' colour, only
   when forced). Facts can point at tables in code: the keymap screen's control layout, the fan curves,
   the sensor hub's axis matrix.
3. **The device is identified once.** At start, from the device tree's `compatible` (DMI on x86, or
   `CLAMSHELL_DEVICE` to force one), mapped to a constructor by one match. That is the only place in the
   codebase that checks which device it runs on.
4. **Everything else reads facts.** Each part receives the facts it uses: the pad thread its controls and
   gyro, the state its layout, choice lists and capabilities (through `Init`), the fan daemon its curves.
   Code asks "is there a fan curve?", never "is this a Thor?". A missing capability dims its UI, as
   elsewhere.
5. **Package scripts ask the binary** (`clamshell device panel`) for the facts they need instead of repeating them. The
   compositor reads the profile directly.
6. **No file format yet.** A profile becomes data in a file only if outside profiles are ever wanted; the
   same struct could then be deserialised, without changing its readers.
7. **Two screens.** A profile always names a top and a bottom screen. A single-screen device would later
   make the bottom optional; nothing is built for it now.

## Where it lives

`crates/device`, a leaf crate with no dependencies and no I/O: identification takes the `compatible`
string the callers read (the system crate and the fan daemon). The state crate depends on it,
and through it the UI; the system crate, the compositor and the fan daemon depend on it directly. It is
its own crate because the fan daemon, a separate service, needs its curves from it, and the state crate
already depends on the fan crate (its mode protocol).

## What moved into it

From the inventory of 2026-10-24 (paths under `clamshell/` unless noted), with where each fact was then:

| Fact | Where it was |
|---|---|
| The screens' connectors: top DSI-2, bottom DSI-1 (VM: Virtual-1, Virtual-2), both turned 90° | `src/config.rs:47` default `DSI-1`; `packages/thor-session/.../thor-outputs`; `packages/thor-system/.../thor-panel-calibration` |
| The touchscreen of each screen (`top_touchscreen`, `bottom_touchscreen`) | `thor-outputs` |
| Backlight per screen (`ae96000.dsi.0` top, `ae94000.dsi.0` bottom) | `crates/state/src/levels/mod.rs:91-97` |
| Each backlight's lowest raw value that shows anything (`backlight_minimum`; the bottom's 200 of 65535, measured on the device: nothing at 100), the levels spread from it to the maximum | new with the bottom screen black at its lowest level (2026-11-12) |
| The bottom panel's size in millimetres (65 by 75, from its 16.5 px/mm), used only when its connector gives none | `crates/system/src/wiring/mod.rs:52`, then as a density |
| Each screen's UI scale for programs other than games (`ui_scale`: the top's 150 %, the bottom's 175 %, 100 % on the VM and nested), the UI scale setting's Auto (`docs/picture.md`, "UI scale") | new with the UI scale (2026-11-26) |
| Top panel refresh calibration (ICNA3520 frame lengths; frame_len_120 values that leave 2 by 4 tint the panel, Armada #874) and its Device view row | `crates/system/src/display/refresh.rs`, `thor-panel-calibration` |
| Each panel's colour: primaries and white point, transfer function (gamma 2.2), peak, frame-average and black luminance, the link's bit depth (8 today: dither when compositing in 10), HDR capable or not, and where SDR white is shown (`sdr_white`: none, at the peak, until the panel is driven brighter for HDR, phase 4h of `docs/history/compositor-mvp.md`). The top panel's from gamescope's profile (R 0.680/0.320, G 0.265/0.690, B 0.150/0.060, D65; 650/650/0.002 nits); a panel without one is sRGB at gamma 2.2, SDR. Nested on a desktop the host's description is used instead | `docs/history/compositor-mvp.md`, phases 2h and 4h |
| The AYN key (`gpio-keys-ayn`, `KEY_F24`), Back (`BTN_BACK`) | `crates/system/src/input/pad/device.rs:36`, `remap/mod.rs:203-209` |
| The X/Y swap by driver (`rsinput`, `xpad`) | `crates/system/src/input/pad/device.rs:145-166` |
| The built-in controller's driver (`rsinput`), which the gyro and the AYN key go with | new with several controllers (2026-10-29) |
| The stick lights' LEDs (`multi-led{l,r}{1-4}`) and their channel order (blue, green, red, from ROCKNIX's `analog_sticks_ledcontrol`) | new with the Lights setting (2026-10-29) |
| The gyro: Qualcomm sensor hub, QMI service 400, 200 Hz, axis matrix | `crates/system/src/input/pad/sensor_hub/mod.rs` |
| The keymap screen's control layout and the legends that differ by pad (face buttons, shoulders, stick clicks, triggers); Select, Start, AYN and Back are named the same on every pad (`keymap::Button::label`) | `crates/views/src/keymaps/pad.rs`, `words.rs:77-91` |
| The fan: hwmon `pwmfan`, its curves, the thermal zones it answers to (`zones`) | `crates/fan/src/main.rs:26`, `curve.rs` |
| The charge switches (`retroid_*`) and the default hold method | `crates/system/src/power/tuning.rs` |
| Refresh choices from announced modes; frame-cap convenience values are UI policy, and upscale choices are relative sizes | `crates/state/src/settings/mod.rs:313-318` |
| The nested window's and snapshots' screen sizes (the Thor's, halved for nested) | `src/session.rs:75-77`, `src/dev/snapshot.rs:47-53`, `crates/compositor/src/server.rs` |

What stays in per-device packages, as now: the kernel and its patches, the device tree, firmware, the
sound profiles (UCM), the motion sensors' services, udev rules, sleep settings, the boot layout and
command line, the self-test.

The steps that moved these facts into the profile are in `docs/history/device-profiles-steps.md`.
