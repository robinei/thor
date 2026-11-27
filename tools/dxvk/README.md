# DXVK for Dark Souls: Prepare to Die Edition

A 32-bit DXVK 3.2 `d3d9.dll` with one patch, for Dark Souls PTDE (Steam 211420) on the Thor: x86 under
FEX, Proton Experimental, Turnip. It is per game and set up by hand, not a package.

## The patch

`0001-d3d9-async-readback-and-wait-log.patch`, against DXVK v3.2. A port of the GPD Win's
(`~/Code/gpdwin/devices/gpd-win1/dxvk/`, 2026-10-12), changed so that it never shows the game memory the
GPU may still be writing.

The stall: every frame, Dark Souls renders the scene's luminance to a 16x16 R32F target, copies it into a
new SYSTEMMEM surface with `GetRenderTargetData`, and locks that surface read-only at once. DXVK then waits
until the GPU has finished the frame, so the CPU and GPU take turns. On the Thor that gave about 40 fps with
the GPU about 80% busy.

With `DXVK_GPD_ASYNC_READBACK=1`, the lock doesn't wait:

- Each such copy also goes into the next of 4 small buffers kept on the **source** render target. The source
  persists across frames; the destination surface is new every frame.
- A read-only lock of the destination gets the newest of the source's copies that the GPU has finished,
  memcpy'd into CPU memory of the destination's own, which the GPU never writes. Eye adaptation is a frame or
  two late.
- It waits only once per source, before any copy of it has finished.
- Eligible: a SYSTEMMEM destination, one subresource, up to 64x64, the source's size and format. A lock
  without READONLY, a CPU write or another GPU write into the destination, or a copy already pushed out of
  the 4 takes DXVK's normal path.

The wait log: with `DXVK_LOG_LEVEL=warn` (or `PROTON_LOG` set), the first 40 GPU waits over 1 ms in the D3D9
lock and readback paths, a 5 s summary per kind, and a one-shot line and 5 s count for each readback path
taken (`GPD async readback: ...`). Silent at Proton's default log level.

Steps on the way (2026-11-27), each tested on the Thor:

1. Plain port (the GPD's behaviour: the lock reads the destination's own buffer without waiting): GPU
   near 100%, but short black flashes. The game read a new surface the GPU hadn't written yet.
2. A ring and shadow per destination: no flashes, but every lock waited, since the destination is new every
   frame (the log: `readback ring created (new surface)` once per frame).
3. The ring on the source (this patch): 60 fps (DSfix's cap) with the GPU at 680 MHz; in steady state every
   lock is served from a finished copy, no waits.

Plain DXVK 3.2 instead of Proton's own changed nothing (about 40 fps). Ph42oN's gplasync gains little on
Turnip, which has the graphics pipeline library: plain 3.2 already fast-links new pipelines without a stall.

## Building

`tools/dxvk/build.sh [control|patched|patched-gplasync]` on the desktop (podman, no sudo; a few minutes).
Output in `~/.cache/thor-dxvk/<variant>/x32/d3d9.dll`. The build that was tested (mingw-w64-gcc 16.2.0,
meson 1.12.1, glslang 1.4.363):

    46a7e4a32bcbb470a00dc88431c01b1984f873e663ed47284fd0b20c7c1821ee  patched/x32/d3d9.dll

A rebuild differs from it only in the PE header's link timestamp and checksum and one more timestamp
(5 bytes), so its sha256 differs too.

## Dark Souls on the Thor

In the game's `DATA/` folder (`~/.local/share/Steam/steamapps/common/Dark Souls Prepare to Die Edition/DATA/`):

- `d3d9.dll`: the patched build. Only a `d3d9.dll` next to the exe takes over from Proton's DXVK. Remove it
  to go back.
- DSfix 2.4 (Nexus; zip sha256 `9566ef64192aed61443241cbd440c2c5114b91f0c4018ef802147d9f718bedd1`):
  `DINPUT8.dll`, `DSfixKeys.ini`, `dsfix/`, and `DSfix.ini` (the original kept as `DSfix.ini.orig`; CRLF line
  endings) changed in: `unlockFPS 1` (`FPSlimit` is 60 already), `aaQuality 1` (SMAA), `filteringOverride 2`,
  `skipIntro 1`, `disableCursor 1`. The rest as shipped: render 1920x1080 (native), `dofOverrideResolution 540`,
  `dofBlurAmount 1`, SSAO off, vsync off, borderless off. At 60 fps the game's physics can misbehave (ladders,
  jumps); Backspace toggles DSfix's 30 fps limit.

Steam launch options:

    WINEDLLOVERRIDES="dinput8=n,b;d3d9=n" DXVK_GPD_ASYNC_READBACK=1 %command%

ClamShell: the game's GPU cap at 680 MHz (at 550 MHz it is GPU-bound below 60).

The game uses fex-guest's x86 Turnip whatever ClamShell's Vulkan driver setting says. It hung the GPU on
Mesa main of 2026-10-30 (two decoded dumps: draws with depth write, LRZ and an alpha-test kill shader);
fine since the bump to 2026-11-27.
