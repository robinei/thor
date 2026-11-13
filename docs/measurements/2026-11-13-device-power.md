# The Thor's power, idle and with the screens on (2026-11-13)

Measured on the device, on battery, with `power_now` averaged over 30–60 s (readings scatter by about
±60 mW). Kernel linux-thor pkgrel 9–10 (7.2.6-thor-664da8c), ClamShell from master of the day.

## Screens off

| State | Power |
|---|---|
| Before this work | 850–920 mW |
| ath12k station power save on, TWT off for a power-saving station (pkgrel 7) | 420–525 mW |
| The controller MCU slowed to 50 ms reports while the screens are off (pkgrel 9) | 370–480 mW, cluster deep idle ~65–71 % |

The MCU's UART stream (125/s) kept the CPU cluster out of its deepest idle state; with it slowed the
cluster reaches it most of the time. With the controller unbound altogether: 340–370 mW.

## Screens on, nothing moving

| State | Power |
|---|---|
| Both screens on, low brightness, top at 120 Hz | ~950–1045 mW |
| The same, top at 60 Hz | ~1020 mW (no difference) |
| Bottom screen off (Home+Start), top on | ~830 mW |

- The top panel (icna3520) is in DSI command mode: a still picture sends nothing, so its refresh rate
  costs nothing while nothing moves.
- The bottom screen costs 120–200 mW, most of it the panel's own emission.
- With the screens on the cluster never reaches deep idle: the controller reports every ~7 ms.

## Why the display engine never suspends with a screen on

The msm driver's DRM device is the DPU's (`msm_drv_probe(&pdev->dev, ...)` in `dpu_kms.c`), and
`dpu_crtc_enable` takes a runtime-PM reference on it (`pm_runtime_get_sync(crtc->dev->dev)`) that
`dpu_crtc_disable` drops. A command-mode encoder's idle power collapse (`DPU_ENC_RC_EVENT_ENTER_IDLE`,
`_dpu_encoder_resource_disable`) drops only its own reference, so the DPU stays active while any CRTC is
enabled. Seen with the `rpm` trace events: with only the top screen on and its encoder idle, the DPU's
usage count stays at 1. This is upstream's design, not one of our patches.

## Bottom panel (CH13726A) in command mode: does not work

Tried with a test kernel (branch `bottom-cmd`, `panel_ddic_ch13726a.cmd=1`: mode flags without
`MIPI_DSI_MODE_VIDEO`, with LPM; tear on, column/page address, pixel format 0x77 after `F0 50`, `B9 00`).
The DPU set up a command-mode encoder for DSI0; the panel's TE arrived on gpio86 and frames completed
without timeouts, but the panel showed black, with brief garbage. It probably needs a vendor register to
take command-mode input; none is published. Given the rule above, command mode would have saved only the
bottom link's and scanout's share (tens of mW), not the DPU, so it was dropped. Lower refresh in video
mode (the same test kernel's `refresh=`) was not tried.
