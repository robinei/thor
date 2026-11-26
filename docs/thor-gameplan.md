# Game plan: when the AYN Thor arrives

The device: AYN Thor Max (16 GB / 1 TB, Snapdragon 8 Gen 2 / SM8550, 6" top + 3.92" bottom OLED).
The goal: our own minimal Arch Linux ARM with ClamShell, booted from SD card first,
Android kept. Written 2026-10-14, before having the device; everything here is unverified on it.

## How the boot works

- **Stock: AYN's U-Boot with UEFI** (Kettle Linux's BOOT.md, BOOTLOADER.md and THOR.md, from the ABL
  disassembled and a Thor booted). The fastboot menu (hold Power and Volume down) has a default-boot
  switch, Android or **Loader**; Loader starts AYN's U-Boot (`loader_a`/`loader_b`, an Android boot image
  holding it), whose environment is `bootcmd=bootefi bootmgr` (AYNTechnologies/u-boot, branch
  `ayn-sm8550`, `board/qualcomm/ayn.env`): it boots `\EFI\BOOT\BOOTAA64.EFI`, from the SD card or internal
  storage (which first: not documented; see "Internal storage"). No `/KERNEL`, no extlinux. U-Boot's own device tree is the Odin
  2's (its SMBIOS says "AYN Odin 2"), so the EFI program must load the Thor's: ours is systemd-boot with
  a `devicetree` line (Kettle uses GRUB). **The switch needs an unlocked bootloader**: locked, the menu
  says "Unlocked bootloader required", and unlocking erases Android's data (ours came unlocked: day one,
  step 2). Which firmware has it isn't
  known (Kettle: "mentioned once, for firmware 355"; one report of a menu with Android/UEFI instead,
  as on the Odin 3; and Armada #884, 2026-11-11, a Thor Max whose OpenABL flash hadn't taken: the stock
  menu's Switch Boot Mode offered Android and UEFI, and UEFI went back to the bootloader on Armada's card,
  which has had no `BOOTAA64.EFI` since their PR #846). **This unit has it** (2026-11-11): its fastboot
  menu lists Emergency mode, Recovery mode, Restart bootloader, START, Power off and Switch Boot mode,
  which toggles between Android and UEFI, with no unlocking needed (the bootloader came unlocked). So the
  stock UEFI way is day one's first: AYN's U-Boot boots our card's `BOOTAA64.EFI`, systemd-boot with
  the entry's `devicetree` line, and no ABL is flashed. `loader.conf` has `timeout 0` (the image's, and
  thor-boot sets it on cards made before): systemd-boot's menu, with the previous kernel, only while a key
  is held at power-on, which needs a USB keyboard unless the device's own keys reach it.
- **Else OpenABL** (github.com/OpenHandheldCollective/OpenABL, v1.2 of 2026-10-24; where ROCKNIX's `next`,
  Armada and the community are moving; downloaded: `~/.cache/thor-vm/openabl/v1.2/abl_signed-SM8550.elf`,
  sha256 `2a2808d12f2d494ddd2c39093bbffa90bc43402050be1a87baf6a4c37c830163`, which the release's
  `.sha256` file and asset digest, Kettle's `packages/openabl/releases.tsv` and Armada's
  `packages/openabl-updater/legacy-releases.tsv` all give; v1.1, `cd97748b…b16848`, kept beside it in
  `~/.cache/thor-vm/openabl/`). Qualcomm's ABL with a menu and standard Linux boot: from internal storage,
  SD or USB it tries `Boot####` options, then Boot Loader Specification entries (`\loader\entries\*.conf`;
  ours `thor.conf`, and `thor-prev.conf` after an update; `loader.conf`'s `default thor.conf` first) and
  UKIs, then extlinux, then `\EFI\BOOT\BOOTAA64.EFI`, then (1.2, not after) an Android boot image
  (`/KERNEL`). It starts an entry's kernel itself, through its EFI stub, with the entry's initrd and
  `devicetree` (which takes precedence over its Device model): systemd-boot isn't involved. Device model
  from `.dtb` files in `\boot\grub`, `\dtbs` or `\dtb` (and their `qcom` folders); our card has none, so
  our entry's device tree is the one used (the model also sets its menu's Auto rotation and a developer
  option's panel lines, nothing we need). Display rotation, boot source, a verbose log on screen, EDL,
  device info in its menu; fastboot and Android (with verified boot) as before; settings in UEFI variables
  (1.2). 1.2 fixed the hang at the boot logo (#29: the stack canary cleaned by address before the MMU goes
  off, dad6370), hands XBL's unused memory to Linux and hands the display over as the device tree says
  (332f2b4), and no longer takes a BLS entry's raw kernel at `\KERNEL` for a boot image (3f19b4e: only a
  file starting `ANDROID!` is one; ours does). After 1.2, on main (unreleased): aa949d6 drops Android boot
  images (`\KERNEL`, `\boot\Image`, ...), so from the release after 1.2 our BLS entry is the only way
  OpenABL boots us (`/KERNEL` stays for ROCKNIX's ABL); 71c0040 moves its settings from UEFI variables to
  the last 4 KiB of `misc` (the Device model carried over); 9da0c8a honours `loader.conf`'s `timeout`
  (ours is 0: what OpenABL then shows, and how its Boot entries are reached, is unchecked) and
  `LoaderEntryOneShot`; 7bc320c stops a Linux boot with no Device model set when the drives hold `.dtb`
  files (ours don't). Read against 1.2's and main's sources (2026-11-11), our card needs nothing changed
  for it: the entries' keys (`title`, `linux`, `initrd`, `devicetree`, `options`), their `/` paths (taken
  as `\`), the `default` (matched against the file name with `.conf`, as systemd-boot does, so
  `thor-prev.conf` sorts after it) and the slots' `/thor-a/thor.dtb` device trees. Flashed to `abl_a` and
  `abl_b`: `fastboot flash` (unlocked), or from Android with `tools/device/abl-flash.sh` ("Run Script as Root";
  day one, step 4, through its one-line launcher; ROCKNIX's `next` ships an `openabl/` folder with its
  three `dd` scripts, which have the problems of step 4). Linux reaches its UEFI
  variables (bootctl,
  boot counting, BootNext) only with its kernel patch adding SM8550 to qcom_scm's QSEECOM allowlist
  (`Linux/0001-firmware-qcom-scm-allow-QSEECOM-on-OpenABL-s-platforms.patch`, tested on SM6115 only):
  Armada carries it (`0910`), so our kernel has it since we follow 664da8c; untried on a Thor.
- **Or ROCKNIX's ABL** v1.2 (in 20261001: `rocknix_abl/` on the image's FAT partition, with
  `backup_abl.sh`, `flash_abl.sh`, `restore_backup_abl.sh`: plain `dd` of `abl_a` and `abl_b` to and from
  `/sdcard/rocknix_abl/`, run as root through AYN Android's "Run Script as Root", Settings → Handheld
  Settings → Advanced). It finds the boot partition on internal storage, SD or USB; it
  boots `\EFI\BOOT\BOOTAA64.EFI` when there is one and `/KERNEL` only without (Kettle, citing ROCKNIX's
  developers), and fails on systemd-boot there: Armada's PR #846 (b350320, 2026-11-05) took systemd-boot
  off their card for that. Ours keeps `BOOTAA64.EFI`, as stock U-Boot needs it, so under ROCKNIX's ABL
  `EFI` on the card is renamed `EFI.disabled` (day one, step 6; thor-boot keeps it so). Its menu (hold Volume
  down at power-on): Boot mode Linux, Boot source SD card, and **Device model: AYN Thor**, which it needs
  before it boots anything (`no match found for DTB!` otherwise). The way back: `restore_backup_abl.sh`,
  or `fastboot flash abl_a`/`abl_b` with the backups; an ABL broken past fastboot needs EDL, with AYN's
  factory package (day one, step 3). **ROCKNIX's own updates and its install to internal storage
  re-flash both ABL slots** (`updateabl`), even over stock: boot ROCKNIX from SD only, never update or
  install it. Its `next` moved to OpenABL (above), so its next release will flash OpenABL instead.
- `/KERNEL` (ROCKNIX 20261001) is an Android boot image, header version 0, page size 2048: a gzip'd arm64
  `Image` with 14 device trees appended (AYN Thor, Odin 2 / Mini / Portal, gamepad nodes; the ABL picks
  the matching one), the initramfs built into the kernel (the ramdisk is 5 bytes), and the command line
  `boot=LABEL=ROCKNIX disk=LABEL=STORAGE quiet rootwait console=tty0 allow_mismatched_32bit_el0
  fw_devlink.strict=1 pcie_ports=compat irqaffinity=0-2 cgroup.memory=nokmem,nosocket nosoftlockup
  usbcore.interrupt_interval_override=045e:028e:2`. The kernel is built with the EFI stub (it starts
  with `MZ` and a PE header), so the same kernel boots through UEFI too; its Thor device tree is
  `ayn,thor` / `qcom,qcs8550` / `qcom,sm8550`.

## The hardware, as Kettle Linux found it

- Screens: top DSI-2, 1080x1920 at 120 Hz (ICNA3520); bottom DSI-1, 1080x1240 at 60 Hz only (CH13726A;
  Armada's panel patch `0057`, our DTB). Both natively portrait: the compositor turns each (the device
  profile's transform).
- Touch: ROCKNIX's and Kettle's device trees swap and invert the touchscreens' axes, and their
  `LIBINPUT_CALIBRATION_MATRIX` (`0 -1 1 1 0 0`, Kettle's `61-kettle-thor-touch.rules`) undoes it. Armada's
  device tree (ours) drops those properties, so the touchscreens report their panels' own portrait
  coordinates and need no matrix: wlroots turns touch with the output it is mapped to. Adding the matrix
  to our device tree would turn touch 90° wrong.
- Audio: card `AYN-Thor` (`ayn-AYNOdin2` under EFI: U-Boot reports the Odin 2's SMBIOS); UCM profiles
  (their `kettle-ucm-ayn`) and firmware `ayn/thor/*` incl. `AYN-Thor-tplg.bin`. The routes (Thorch's
  `ucm2/AYN/Thor/HiFi.conf`): speakers on PCM 0, with no hardware volume (software only); headphones on
  PCM 1 (`Headphone Jack`, which mutes the speakers); the internal mic on PCM 2 (DMIC3 through SWR_MIC7);
  DisplayPort's sound on `DP0 Jack`.
- Gamepad: InputPlumber (their `40-kettle-thor.yaml`); the AYN key as quick access. The kernel's rsinput
  driver registers "AYN Odin2 Gamepad", bus 0x0003, ids 2020:3001, phys `rsinput-gamepad/input0`; it is a
  serial device (serdev), so there is no hidraw node (Armada's `qcs8550-ayn-common.dtsi`, our DTB).
  Since Armada's patch `1301` the driver doesn't clip samples, so values can pass the range it reports.
- Gyro: the IMU is on the ADSP's sensor island, not on the gamepad and not an IIO device: Kettle reads it
  with libssc through hexagonrpcd and makes a uinput device of it, "Kettle Motion Sensors"
  (`packages/kettle-motion/kettle-motiond.c`), axes turned by the matrix `0,-1,0,1,0,0,0,0,1` (its
  `devices.conf`, tried in a game 2026-10-07). PB-OS (tested on a Thor, its faff51e) reads it without
  libssc: hexagonrpcd with its patches serves the ADSP's sensors process its files, and its pbos-motiond
  speaks the hub's QMI service (400) over QRTR. Ours is PB-OS's way: linux-thor's FastRPC patch and
  device tree nodes, thor-sensors (hexagonrpcd, the setup), thor-firmware's sensor configuration, and
  ClamShell reading the hub itself (`pad::sensor_hub`, no uinput device).
- Stick lights: `/sys/devices/platform/multi-led{l,r}{1-4}/leds/rgb:*/multi_intensity` and `power-led`
  (HTR3212); their channels are out of order (red is written `0 0 255`: ROCKNIX's `ledcontrol` and
  `battery_led_status`; its `analog_sticks_ledcontrol` writes blue, green, red). Armada's kernel turns
  them off in suspend. ClamShell's Lights setting sets the sticks' LEDs (the device profile's
  `StickLights`, `system/lights.rs`); it leaves `power-led` alone.
- Power: 4-18 W; at 5 W the three CPU clusters cap at 1344/1785/1977 MHz. The fan: Kettle reported a
  curve in the device tree, but in Armada's and ROCKNIX's device trees the thermal zones' trip points
  link to no cooling device (checked 2026-10-20 in our built DTB: only the GPU's throttling is linked), so
  the fan runs at the speed the kernel gives it at boot (70 of 255, ROCKNIX's patch 0500) until userspace
  sets it (Armada's armada-powerd, Thorch's thorch-fancontrol; ours: `clamshell-fan`). Its tachometer
  gives rpm in `fan1_input`; the device tree's `cooling-levels` stop at 150 of 255.
- Lid switch: sleep on close (`wakeup-event-action`); suspend (s2idle) verified.
- Backlights: top `ae96000.dsi.0`, bottom `ae94000.dsi.0` (Kettle's own kernel labels it `bottom-panel`).
- Battery: `power_supply` named `battery` (ROCKNIX's patch `0503`, in Armada's kernel; `qcom-battmgr-bat`
  without it); ClamShell and the udev rule find it by its type.
- USB-C display out: plugging in a DisplayPort monitor hard-freezes the device on Armada's 7.2.3 (Armada
  #529, open); PB-OS's Thor on Linux 7.2.8 shows DP working. linux-thor's 7.3.6 has 7.2.8's DP and DPU
  fixes and 7.4-rc1's to link training, and carries 7.4-rc1's to HPD (`upstream-0010`); untried on a
  Thor.
- The bottom screen draws about 0.7 W at idle. Wi-Fi and Bluetooth work.

## Our image and packages

The system is Arch Linux ARM plus the Thor's own packages (`packages/`), so that a device stays current
with `pacman -Syu` alone. The packages are built on the PC for aarch64 (`tools/repo/build.sh`: makepkg
with `CARCH=aarch64`; ClamShell cross-compiled with rustup's aarch64 target, clang and lld against a
sysroot of Arch Linux ARM's packages, `tools/repo/sysroot.sh`), signed with the
repository's key and indexed (`tools/repo/repo.sh index`, into `~/.cache/thor-vm/repo`), published as the GitHub release `packages`
(`tools/repo/repo.sh publish`, with `gh`), and read by the devices' pacman as `[thor]`
(`Server = https://github.com/robinei/thor/releases/download/packages`, before `[core]`). The image
(`tools/image/image.sh`, on the PC too: this PC's pacman installing Arch Linux ARM's aarch64 packages,
their install scripts and hooks run through qemu-user's binfmt; `tools/image/thor-image.sh` as root) is
those packages pacstrapped onto an SD card, plus the little that is per device; thor-firmware is built
with the others but kept out of the published repository. Nothing in either is anyone's in particular.

| Package | What |
|---|---|
| `thor` | the metapackage that is the whole system: the packages below, Turnip, Arch Linux ARM's keyring, the day-one checks' tools, what maintenance needs; an image is `base` and this (and thor-firmware) |
| `linux-thor` | Armada's kernel, built in its PKGBUILD as Arch Linux ARM's linux-aarch64 is (cross-compiled with LLVM on the PC): kernel.org's tarball (its signature checked against Linus Torvalds' and Greg Kroah-Hartman's keys, `keys/pgp`) and Armada's repository at a pinned commit (`_armada`; their 315 patches at 7c40e6764a45, 2026-11-22, made for their Linux 7.2.6, on Linux 7.3.6: those 7.3.6 has left out, those that don't apply or build there rebased, `rebased-*`; binder in their config), their series applied as their build does, our patches and config lines after; a release of its own per package version (`7.3.6-thor-7c40e67-1`: Armada's commit and pkgrel); modules, `Image` and the SM8550 device trees in `/usr/lib/modules/<release>`. Following Armada: `tools/repo/follow-armada.sh`. Its source package is published beside it (GPL-2.0) |
| `thor-system` | the boot: `thor-boot` puts the kernel (decompressed, an EFI program, in the selected `thor-a` or `thor-b` boot slot), the Thor's device tree, our initramfs (`/usr/lib/thor/mkinitcpio.conf`: systemd's, HOOKS systemd fsck, the module btrfs for a root on internal storage (the card's, UFS's and ext4's drivers are built in), and a shell, without which fsck.btrfs, a script, can't run; the root's check and the resume run as units and log to the journal, not the console) and the loader entry's command line (the root and the resume device set by PARTUUID, replacing the entry's: `root=` the root's partition, `rootflags=` fstab's options for / if it has a line for it, `resume=` fstab's first swap, a partition as fstab names it or the swap file by the root's partition and `resume_offset=<first block>`; the quiet boot's options added where it lacks them: `quiet loglevel=3 rd.udev.log_level=3 vt.global_cursor_default=0 systemd.show_status=error logo.nologo`; one the entry has with another value stays) on the root disk's EFI system partition (by its type: the card's partition 1, internal storage's 18) for systemd-boot (`EFI/BOOT/BOOTAA64.EFI`), and the same into `/KERNEL` for the ABL (`bootimg.py repack`: the gzip'd Image with the 14 device trees, ROCKNIX's header); a pacman hook runs it after updates of the kernel, systemd, mkinitcpio, kmod, util-linux, zstd. The first boot (`thor-firstboot.service`, once): grows the root partition and its ext4 to the card; makes `/swapfile`, 16 GiB (only if 8 GiB stay free beside it), in fstab; runs thor-boot, which puts `resume=PARTUUID=<the root's> resume_offset=<first block>` on the command line. The copy to internal storage (`thor-install`: see "Internal storage"). The kernel's console messages from critical up only, after boot too (`kernel.printk = 3 4 1 3`). The power group's write access to what ClamShell's settings set (cpufreq caps, CPUs' online, the GPU's devfreq cap, the battery's charge limit and charge current, the power key's wakeup; `73-thor-power.rules`); the sticks' range (`/usr/lib/modprobe.d/thor-rsinput.conf`); zram (zstd, priority 100, before the swap file) and swapping tuned for it (Armada's values); the SD card's scheduler (BFQ; the kernel's 128 KB readahead); PipeWire's buffers (Armada's, against crackling after sleep); sleep (logind: the power button does `sleep` = suspend-then-hibernate, else suspend; the lid ignored, ClamShell's; long press powers off; the power button is ClamShell's while it runs, through a `handle-power-key` lock; s2idle; `HibernateDelaySec=30min`); a log of each wake's cause (`/var/log/thor-wake.log`); the checks at each boot (`thor-selftest`: see "Day one"); the account helper `thor-account` (pkexec, polkit: the password and sshd, for ClamShell's Device view); the FEX guest's setup `fex-guest-setup` (pkexec, polkit: Valve's x86 libraries around `fex-guest`'s files, removed with it by a pacman hook); the check before each pacman transaction that stops one leaving our ffmpeg behind a newer one of another repository's (`thor-ffmpeg-check`: see "ffmpeg"); the touchscreens' hwdb entry, uinput for the input group, USB controller autosuspend; the thermal sensors' wakeup off; the fan's, battery's and gamepad's drivers loaded at boot; Wi-Fi scanning with the device's own address (NetworkManager); the lid heeded 5 s after boot or waking; Bluetooth off while asleep (if it was on); the TEO idle governor; the backlights' uevents kept from systemd |
| `thor-session` | tty1's autologin as `thor`, silent (no issue, hostname or prompt; `Type=simple`, not waiting for the rest of the boot), into ClamShell's compositor (`thor-session`, from `/etc/profile.d/thor-session.sh`, starts the user service `clamshell.service`, `clamshell --drm`; its readiness brings up `graphical-session.target` with udiskie; see process-control.md); foot's config (through `XDG_CONFIG_DIRS`, the user's own first); the home's starting files where missing, at each session start (`thor-home`: the starter `library.json` with its folders, the dock's first pins, mpv's and RetroArch's configs and RetroArch's menu theme, `.hushlogin`); Steam's starter (`steam`, `steam-setup`, `steam.desktop`); the Maintenance app (`thor-maintain`: Claude Code with the `/maintain` playbook in `~/.local/share/thor/maintenance`) |
| `clamshell` | ClamShell and the fan daemon `clamshell-fan` (a system service from early in boot: the fan's speed every 3 s from the mean of the three hottest CPU and GPU sensors, smoothed, on Armada's moderate curve with its ramp, by the mode ClamShell's Fan setting writes to `/run/clamshell-fan`; stopped or failed, `--safe` leaves it at half speed); the boot splash `clamshell-splash` (sysinit.target's: the logo on the top screen from msm's start to ClamShell's first frame, see `docs/architecture.md`); the power group (sysusers); `clamshell-android` |
| `turnip-devel` | the Adreno Turnip Vulkan driver from a pinned Mesa main, built without LLVM, installed beside the system's `vulkan-freedreno` with its manifest outside the loader's search path: the Vulkan driver setting's "Mesa newest" (runners.md) |
| `fex-guest` | Mesa for x86_64 and i686 (Turnip, freedreno and Zink through glvnd, GBM; no LLVM) from `turnip-devel`'s PKGBUILD and commit, in the guest tree of Valve's FEX-Emu Steam tool, `/usr/share/guestos/fex-mesa`, with its `graphics_provider.json`; Valve's x86 libraries around it are `deckard-mesa-linux-deps-x86_64`, pinned, downloaded on the device by thor-system's `fex-guest-setup` at Steam's first start (steam-android-plan.md 2.5) |
| `thor-ucm` | the Thor's ALSA UCM profiles, ROCKNIX's patch (`0005_Add-AYN-Thor`, pinned to their commit c445081a), new files beside `alsa-ucm-conf`'s; the same profile under the Odin 2's names the card gets under AYN's U-Boot |
| `thor-keyring` | the repository's signing key (`pacman-key --populate thor`); its private half on the publishing PC only (`~/.config/thor-repo/gnupg`) |
| `thor-sensors` | the motion sensors' services: hexagonrpcd (linux-msm's hexagonrpc with PB-OS's patches) serving the ADSP's sensors process its files (thor-firmware's sensor configuration, the registry sscregistrygen makes once in `/var/lib/thor-sensors`), Thor only; ClamShell then reads the gyro from the sensor hub. GPL-3.0: its source package published beside it |
| `dethrace` | not in `thor`: installed with `pacman -S dethrace`. Carmageddon reimplemented (github.com/robinei/dethrace and its BRender submodule, each pinned to a commit), cross-built with CMake; SDL 2 (sdl2-compat) and OpenGL through Mesa's Freedreno. The program, a starting config for the Thor in `/usr/share/dethrace/dethrace.ini` (copied to `~/.local/share/dethrace/`, `[Games] c1` set to the game's own files, which aren't in the package) and a desktop file, so the Library lists it among the games. GPL-3.0: its source package published beside it |
| `lba1-classic` | not in `thor`: installed with `pacman -S lba1-classic`. Little Big Adventure, Adeline's engine source as released for preservation, ported to SDL 3 (github.com/robinei/lba1-classic-community, branch sdl3-port, pinned to a commit), cross-built with CMake; SDL 3 and mpg123. The program and its texts in `/usr/lib/lba1-classic`, a launcher `lba1-classic` and a desktop file, so the Library lists it among the games. The game's own files aren't in the package: it finds the Steam release's in Steam's library, or takes a folder as argument or in `LBA_DATA`; saves in `~/.local/share/lba1-classic`. GPL-2.0: its source package published beside it |
| `ffmpeg` | Arch Linux ARM's ffmpeg rebuilt with one patch of ours, for 10-bit HEVC (HDR films) in the video decoder: see "ffmpeg" below. GPL-3.0: its source package (the PKGBUILDs and patches; FFmpeg's source is their signed tag) published beside it |
| `thor-firmware` | the Thor's firmware from ROCKNIX's SM8550 release (20261001: the GPU's zap shader, ADSP/CDSP, the audio topology, Wi-Fi and Bluetooth, the video decoder's): AYN's and Qualcomm's, for this device only, so never published: built with the others, installed by the image build from `~/.cache/thor-vm/repo/local`, rebuilt on the device by maintenance after a ROCKNIX release; and the motion sensors' configuration (Qualcomm's sensor JSON, AYN's `sns_tppe.so`) from PB-OS's repository at a pinned commit, in `/usr/share/thor/sensors` |

### ffmpeg

FFmpeg's v4l2m2m decoders take only NV12 from a V4L2 decoder, so the Thor's video decoder (Iris) can't
give them a 10-bit stream, and mpv decodes 10-bit HEVC in software (a 4K HDR film: 1.3 cores, 4.2 W,
against 0.24 cores and 2.7 W in hardware). `packages/ffmpeg/v4l2m2m-p010.patch` adds P010 (and the
format change after the source change event it needs). The package is Arch Linux ARM's PKGBUILD
(`PKGBUILD.alarm`, unchanged, with its files) read by ours, which sets the release to theirs with `.1`
(theirs 3: ours 3.1, newer than theirs and older than their next) and applies the patch after theirs;
their configure flags and dependencies are theirs. It is built natively in a root of Arch Linux ARM's on
the PC through qemu-user (`tools/repo/native.sh`, bubblewrap, no root): their compiler, their
makepkg.conf, their current libraries, nothing cross-compiled; about half an hour (`build.sh ffmpeg`;
not in the default list).

[thor] comes first in a device's pacman.conf, and pacman takes a package from the first repository that
has it, whatever its version: while [thor] has ffmpeg, devices keep ours, even once theirs is newer, and
when a library it links changes soname, `pacman -Syu` is refused ("breaks dependency"). So ours is in
[thor] only while it is of their current release: `repo.sh publish` takes it out first when theirs is
newer (or their repository can't be read), and devices then take theirs (losing 10-bit hardware
decoding, nothing else) with the next `pacman -Syu`. Between their release and ours (or our next
publish), a device with ours installed doesn't update around it: thor-system's pacman hook
(`20-thor-ffmpeg.hook`, `thor-ffmpeg-check`, before every transaction that installs or updates
packages, reading only the sync databases) stops the transaction while another repository's ffmpeg
is newer than [thor]'s, saying to try later or to take theirs (`sudo pacman -S extra/ffmpeg`, which it
lets through, as it does everything when ffmpeg isn't ours or isn't installed, or when the check
itself fails). pacman's own dependency check comes before hooks, so a soname change still shows as
pacman's "breaks dependency", with the same way out. thor-selftest says so too, and maintenance asks
the user which.

Following theirs: `tools/repo/follow-ffmpeg.sh`, by hand or every 6 hours (`tools/repo/follow-ffmpeg.sh
--timer` installs a systemd user timer on the PC: every 6 hours, so that devices wait hours, not a
day). When the repository lacks ours of their current release, it takes their PKGBUILD and files from
their PKGBUILDs repository at the commit of that release, commits that on the branch `follow-ffmpeg`
(its own worktree, `~/.cache/thor-vm/follow-ffmpeg`), builds, and checks the package on the Thor
(`tools/repo/test-ffmpeg.sh`: unpacked in /var/tmp, not installed, under the device's lock; 10-bit and
8-bit HEVC and 8-bit H.264 decoded by v4l2m2m and in software, every frame the same; when the Thor is
unreachable, a later run checks it). Checked, it is published by `repo.sh publish --only ffmpeg`, which
sends ffmpeg's files and the database only, and only when ffmpeg is all that differs between the
repository here and the release's database: builds here nobody has published yet never go out this
way; then publishing waits for you, and it says so. Any failure (our patch no longer applying, the
build, the check) takes ours out of the repository here, so the next publish leaves devices on theirs.
It never merges: it says (notify-send, `~/.cache/thor-vm/follow-ffmpeg.log`) when there is a
`follow-ffmpeg` to merge.

The package goes once FFmpeg has P010 for v4l2m2m and Arch Linux ARM ships that release: delete
`packages/ffmpeg`, `repo.sh remove ffmpeg`, publish (devices take theirs), and stop the timer
(`systemctl --user disable --now thor-follow-ffmpeg.timer`).

The repository's key: ed25519, made for this alone (fingerprint 6C4C5B7FB11D609B739FDAC30BB252FF8CA9B43F).
Its private half is only on the publishing PC (`~/.config/thor-repo/gnupg`, without a passphrase so that
publishing asks nothing): back that folder up, offline. If it is lost: a new key, a new thor-keyring
carrying it, published; devices can't trust that update by themselves (it is signed by a key they don't
know), so each one takes it by hand once (`sudo pacman-key --recv-keys`/`--lsign-key` of the new
fingerprint, or `pacman -U` of the new thor-keyring from the release), and images built afterwards carry
it. If it leaks: the same, and the old fingerprint in thor-keyring's `thor-revoked`, so that devices which
update stop trusting it.

A planned change of key (neither lost nor leaked) takes two publishes, as pacman checks every package's
signature before any install script runs: a thor-keyring and packages signed by a new key can't be taken in
one `pacman -Syu` ("unknown trust"). First a thor-keyring that holds both keys, signed by the old one; once
devices have updated (weeks), packages signed by the new key; later a thor-keyring without the old key. A
device that missed the first step takes `pacman -Sy thor-keyring` before `-Su` (maintain.md, step 2).

What the image adds:

| Part | Source |
|---|---|
| Bootloader | not in the image: stock U-Boot (UEFI; this unit has it), else OpenABL or, last, ROCKNIX's ABL, flashed once (see below) |
| FAT `ROCKNIX` (GPT name `system`, legacy-boot attribute, at 16 MiB, 512 MiB; an EFI system partition) | the loader's config and entry with our command line (`rw` + ROCKNIX's SM8550 parameters, `fbcon=rotate:1`, `psi=1 cgroup_disable=pressure`, `ufshcd_core.uic_cmd_timeout=3000`, `panic=30`; thor-boot sets `root=PARTUUID=` and adds the quiet boot's options), ROCKNIX's `/KERNEL` as the header thor-boot repacks; thor-boot then fills it |
| Root: ext4 `THOR_ROOT` | `pacstrap` from Arch Linux ARM's mirrors (unpinned) and the local `[thor]`: base, sudo, NetworkManager, OpenSSH, Xwayland, Mesa + `vulkan-freedreno`, PipeWire, Noto, vim, gptfdisk; RetroArch with cores for NES, SNES, N64, Game Boy, GBA, DS, Mega Drive, PlayStation and Dreamcast and XMB's assets, mpv, ffmpeg; evtest, alsa-utils; for maintenance pacman-contrib, base-devel, squashfs-tools, git, rsync; the Thor's packages (their dependencies bring foot, udiskie, zram-generator) |
| System | hostname `thor`, time zone UTC (`THOR_TIMEZONE` for another), locale (`THOR_LOCALE`, default `en_US.UTF-8`); from the packages: systemd-timesyncd, NetworkManager and Bluetooth on (their install scripts), sudo for wheel (`/etc/sudoers.d/10-thor-wheel`), UPower hibernating at 3 % (power off if it can't; `UPower.conf.d/50-thor.conf`); sshd installed but off; `[thor]` in pacman.conf, its database and packages signed (`SigLevel = Required`) |
| User | `thor` (groups wheel, video, input, audio, power), its account locked until a password is set in ClamShell's Device view; sudo for wheel with that password (one timestamp for all the user's processes only during a maintenance pass: thor-maintain); the session's packages name it |

The image: `~/.cache/thor-vm/thor-sd.img`, 12 GB. Its first build (2026-10-14, ROCKNIX 20261001,
kernel 7.2.0, before the packages: 2.5 GB used). Checked from the host and in the build machine: GPT with partition 1 an EFI system
partition (GPT name `system`, legacy-boot attribute, FAT label `ROCKNIX`) holding `KERNEL`,
`EFI/BOOT/BOOTAA64.EFI`, `thor-a/` and `thor-b/` (each kernel, device tree and initramfs), `loader/`; partition
2 `THOR_ROOT` with ROCKNIX's modules (7.2.0), its firmware (161 MB: `qcom/sm8550/a740_zap.mbn` for the
GPU, `AYN-Thor-tplg.bin` for audio, `ayn/`), its UCM profiles (`AYN/Thor`), no Arch kernel package, the
session and the program. Not booted anywhere: the first boot is on the device.

### Internal storage

`thor-install` (thor-system) copies the running system from the SD card to internal storage, beside
Android, with everything on it: the packages, the settings, Wi-Fi's networks, the calibrations and the
home (Steam and its games, saves). The card isn't written and still boots as before. Internal storage is
`/dev/sda`: 949 GiB of UFS, 4096-byte sectors, Android's GPT (up to 32 entries). thor-install finds it as
the disk other than the root's with a partition named `userdata`. Its layout afterwards, aligned to 1 MiB:

| Partition | What |
|---|---|
| 1–16 | Android's, unchanged (1 is `nvdata1`); `metadata` among them is cleared when userdata changes size |
| 17 `userdata` | Android's data, shrunk to 16 GiB (`--userdata GIB`), its start, type, unique GUID and name kept. Changing its size clears its start and `metadata`, so that Android formats both at its next start |
| 18 `thor-boot` | 512 MiB, EFI system partition, FAT32 `THOR-BOOT`: what the card's FAT partition holds (systemd-boot, the `thor-a`/`thor-b` slots, `/KERNEL`, the loader entry), filled by thor-boot |
| 19 `thor-swap` | 16 GiB, swap, which the system resumes from after hibernating (`resume=PARTUUID=`); no swap file |
| 20 `thor-root` | the rest, btrfs `thor-root`, mounted `noatime,compress=zstd:1`: subvolumes `@` (/) and `@home` (/home), so that snapshots are possible later (nothing takes them yet) |

The steps:

1. Boot from the card. Set a password and turn on Remote login (ClamShell's Device view), and ssh in
   from a PC (or log in on a second console with a USB keyboard): thor-install stops the session, so it
   refuses to run from a terminal in it.
2. `sudo thor-install`. It says what it will do (userdata's new size and whether Android's data is
   erased, the partitions it deletes and makes, the space for the root) and asks for `yes`. Then it
   stops the session (the first console's login and the users' services: ClamShell, games, Steam), which
   stays stopped; clears `metadata` and userdata's start and shrinks userdata (only if its size
   differs); deletes its own partitions from an earlier run and makes the three anew; formats them and
   makes the subvolumes; copies / and /home (`rsync -aHAXx --numeric-ids`, without `/swapfile`, the
   bring-up leftovers `/etc/sudoers.d/90-bringup`, `/etc/thor/no-session` and
   `/usr/bin/clamshell.packaged`, pacman's package cache and `/var/tmp`); writes the copy's fstab (/ and
   /home by PARTUUID with their subvolumes and options, the swap partition); marks its first boot done
   (`/var/lib/thor-firstboot`); copies the card's FAT partition to thor-boot and runs thor-boot in the
   copy (chrooted, with /dev, /proc, /sys and /run): the initramfs with btrfs, a slot, `/KERNEL` and the
   entry with `root=PARTUUID=<thor-root> rootflags=subvol=@,noatime,compress=zstd:1` and
   `resume=PARTUUID=<thor-swap>`.
3. Power off (`sudo poweroff`), take the card out, power on (Switch Boot mode at UEFI).

A second run keeps userdata if it has the size asked already, and Android's data with it. A partition
after userdata other than these three, a missing `metadata` partition, or a partition of the disk in use
(mounted or swap) is refused before anything changes. Tried (2026-11-26) in the package tests (sfdisk on
image files with 4096-byte sectors) and as root in the x86 test machine, on a 4096-byte-sector disk laid
out as Android's (hot-plugged over QMP): everything up to the boot, which the x86 machine can't try. Not
known yet: which disk U-Boot's `bootefi bootmgr` boots with the card and internal storage both bootable
(both have `\EFI\BOOT\BOOTAA64.EFI`); whether U-Boot's FAT driver reads a partition with 4096-byte
sectors; whether Android formats the cleared userdata and metadata by itself or needs its recovery's
factory reset.

What ROCKNIX's system showed (used by the build):

- Modules and part of the firmware are in a kernel overlay (`usr/lib/kernel-overlays/base/lib/...`);
  `usr/lib/firmware` is a link to `/run/kernel-overlays/firmware`, set up at run time.
- Its sway outputs are written at session start by `usr/lib/autostart/common/111-sway-init`: the transform
  from `/sys/class/graphics/fbcon/rotate` (1/2/3: 90/180/270), and for the Thor the touchscreens
  `0:0:top_touchscreen` on DSI-2 and `0:0:bottom_touchscreen` on DSI-1 (bottom one's events off unless
  something shows there). Our compositor takes the same from the device profile, but turns both panels 90°
  without reading fbcon (Armada's kernel config had no fbcon rotation until ours added it, so the file said 0;
  Kettle, Thorch and Armada all turn both panels by 90°).

Known issues and risks, to check first:

1. Our ramdisk is meant to be unpacked over the kernel's built-in initramfs, so our `/init` wins. If not,
   ROCKNIX's init runs, looks for its own `SYSTEM`, and the boot fails (ABL path only; the UEFI path
   passes our initramfs as the only one... unless the built-in one still unpacks first: same question).
   Our own kernel build (linux-thor) has no built-in initramfs, so there it doesn't arise.
2. Early storage: settled. sdhci-msm is built into ROCKNIX's kernel (its messages are in the Image), as
   are ext4 and f2fs.
3. Audio: ROCKNIX's Thor profiles (thor-ucm) are new files beside `alsa-ucm-conf`'s, which they
   include (its WCD938x and LPASS sequences), so an update of alsa-ucm-conf that changes those can change
   the Thor's sound: the self-test lists the card, sound itself is a day-one check. Under UEFI the card is
   named `ayn-AYNOdin2`; thor-ucm gives that name the Thor's profile (ROCKNIX's is the Odin 2's: no
   internal mic, the speakers' volumes unset).
4. Rotation: both panels turned 90° (the profile's `Clockwise90`, the panels' "right side up" orientation in
   the device tree), as Kettle, Thorch and Armada. ROCKNIX fixed a sideways bottom screen after 20261001
   (PR #3507: "Sway doesn't apply a transform to an output that is powered off"): check that the bottom's
   transform holds when it is turned off and on. Touch: no calibration matrix (see "The hardware": our
   device tree reports the panels' own coordinates); ROCKNIX's hwdb entry marks the touchscreens as not
   keyboards (they report `BTN_TOUCH`, which made wlroots count a keyboard in the seat). Tap all four
   corners of both screens first; if they land turned or mirrored, a udev rule with
   `LIBINPUT_CALIBRATION_MATRIX` by `ID_PATH` (`platform-a90000.i2c` top, `platform-98c000.i2c` bottom):
   `0 -1 1 1 0 0` turns +90°, `0 1 0 -1 0 1` −90°, `-1 0 1 0 -1 1` 180°. The top panel runs at 118.6 Hz
   uncalibrated: `thor-panel-calibration` once (see "Day one").
5. Gamepad: the kernel driver comes with ROCKNIX's modules; its userspace mapping (Thorch, Kettle:
   InputPlumber maps) doesn't. Check what evdev reports before relying on it.
6. Device trees: Thorch insists on exactly one Thor device tree in `/KERNEL`; we keep ROCKNIX's 14 (as
   ROCKNIX does). The UEFI path loads only the Thor's.
7. UEFI path: whether U-Boot passes our device tree through systemd-boot (its devicetree fixup) or
   insists on its own; Kettle uses GRUB, the fallback.
8. Hibernate, unverified: ROCKNIX's kernel has it (`CONFIG_HIBERNATION=y`, LZO compression; checked
   2026-10-15 in its embedded config). Not known: whether the Thor's firmware and drivers come back
   after a resume (the remote processors for audio, sensors, Wi-Fi; the GPU's zap shader; the panels);
   whether the ABL or U-Boot path matters; whether the RTC alarm wakes the Thor from suspend (without
   it suspend-then-hibernate never gets to hibernate); the first boot's growpart, swap file and command
   line rewrite were run in the aarch64 VM on 2026-10-20 (a copy of the image, enlarged to 40 GB, booted
   with the VM's kernel): partition 2 grown to the card and its ext4 resized online, a 16 GiB /swapfile
   in fstab, and `resume=LABEL=THOR_ROOT resume_offset=403456` (the file's first block, checked with
   debugfs) in the loader entry and in /KERNEL (thor-boot, with the initramfs rebuilt for 7.2.6-thor).
   Not run: resuming from it, nor anything that needs the Thor's own hardware. If the card is not up when
   the initramfs's resume runs (systemd waits up to 90 s for the card, its default for a device) the hibernated state is lost and the
   machine boots fresh. A resume that hangs costs one session, not a boot loop: the kernel resets the
   swap file's hibernate signature as soon as it finds the image (`swsusp_check`), before loading it.
9. The fan: `clamshell-fan` takes it (`pwm1_enable` 3) and sets it every 3 s; tried only on a copy of
   /sys (its tests). The sensors' types starting with `cpu` or `gpu` and the chip's name `pwmfan` are
   checked in our DTB. Check on the device that the fan stops below 50 °C (Auto; ours alone, Armada's
   never stops) and starts again cleanly at 55 °C (whether it spins up from 51/255, Armada's minimum),
   speeds up under load (sysinfo shows its rpm), and that Quiet and Max change it;
   `systemctl stop clamshell-fan` leaves it at half speed. How loud Auto is at a game's usual
   temperature, and whether the hottest sensors' mean lags a GPU spike too long.
10. Autologin without a password (a handheld's): whoever holds the device has the session. sudo and ssh
    need the password, which Setup asks for first, before anything of the user's runs; it can't be
    skipped (security.md, "The account, sudo and ssh"). The Device view changes it later.
11. The kernel image is 62 MB (ROCKNIX's 34 MB: Armada's config keeps BTF and debug symbols); Armada's
    boots from `/KERNEL` with the same config, so it fits the ABL's load window. If the `/KERNEL` path
    alone fails, this is the suspect: a build with `CONFIG_DEBUG_INFO_BTF=n` and `CONFIG_DEBUG_INFO=n`
    in `config.thor`.
12. Steam: the client isn't in the image (it is Valve's, downloaded into the user's home); its first
    start (`steam`, from the dock's pin or a Steam game) runs `steam-setup` in a terminal
    first (see "Steam" below). Its downloads and checksums were tried on 2026-10-20 (on the PC, into a
    scratch home); the client itself has never run here.

## Before the device arrives

- [x] Build the image and check it (done 2026-10-14; see above).
- [x] Settle 2: sdhci-msm is built in (checked 2026-10-14, strings in the Image; f2fs too).
- [ ] Rebuild nearer the time: a newer ROCKNIX release, current packages.
- [x] A kernel with binder, for Android (Waydroid). Since 2026-10-20 Armada's kernel (binder is in their
      config; since 2026-10-21 built by linux-thor's PKGBUILD); what follows is the ROCKNIX build it
      replaced. ROCKNIX's SM8550 config has
      `# CONFIG_ANDROID_BINDER_IPC is not set` (checked 2026-10-19, its `next` branch and tag 20261001),
      and the option is built-in only. Done 2026-10-19: a script of ours (thor-kernel.sh, gone since) built ROCKNIX's
      kernel from their git tag (default 20261001) on the PC with LLVM (3 minutes on 24 threads):
      Linux 7.2 from kernel.org, their 65 patches in their build's order (4 `mainline` and 6 `7.2` of
      the project, 55 of SM8550: panels, the Thor's RSInput gamepad and haptics, audio, GPU, fan),
      their device tree sources and the 14 SM8550 device trees of `config.xml`, their device config
      with their build's changes (CIFS and iSCSI off, wireless-regdb's `regulatory.db` built in). No
      out-of-tree modules (SM8550 has none). Ours: binder and binderfs on with no boot-time devices
      (`ANDROID_BINDER_DEVICES=""`; Waydroid makes them in binderfs), DMA-BUF heaps on
      (`/dev/dma_heap/system`, which Waydroid passes to Android's allocators), release `7.2.0-thor`, no
      built-in initramfs. Waydroid needs nothing more: no ashmem (without `/dev/ashmem` it sets
      `sys.use_memfd=true`), and PSI, namespaces, cgroups, veth, bridge and nftables NAT/masquerade
      (waydroid-net.sh's nft rules) are in ROCKNIX's config. (Armada's config, ours since, builds PSI but
      leaves it off, `CONFIG_PSI_DEFAULT_DISABLED`: our command line has `psi=1 cgroup_disable=pressure`,
      as Armada's.) Needs `bc` on the PC (the build computes the timer
      constants and the OIDs' encodings with it; built 2026-10-19 with a stand-in for those two, checked
      against their known values).
      Build its package, then the image: `tools/repo/build.sh linux-thor`, `tools/image/image.sh`.
      Checked on the PC: the config matches ROCKNIX's embedded one except for binder, DMA-BUF heaps,
      hostname, initramfs, release and compiler-dependent options (clang turns on BTI and the 32-bit
      vDSO); the same 275 modules; the Thor's device tree byte-identical to the one in ROCKNIX's
      `/KERNEL`; `/KERNEL` repacked with our kernel by `bootimg.py repack --kernel`, and split back to the
      same Image and device tree. An SD image with it: built 2026-10-20 (Armada's, 7.2.6-thor). Unverified until the device: that it boots at all (a clang build of a kernel
      ROCKNIX only builds with GCC), and the rest as for ROCKNIX's kernel; binderfs and Waydroid on it.
- [x] Find out what the stock Linux boot mode is. Done 2026-10-20 (see "How the boot works"): AYN's U-Boot
      through the fastboot menu's Loader switch, booting `BOOTAA64.EFI`; it needs an unlocked bootloader;
      which firmware has it is still unknown.
- [x] ROCKNIX's ABL steps and the way back, Thorch's and Pocknix's notes. Done 2026-10-20 (see "How the
      boot works"). Thorch and Pocknix don't flash an ABL: both expect ROCKNIX's already installed
      (Pocknix: v1.1.7 or newer; its Thor support not yet run on hardware).
- [ ] An SD card and a USB-C keyboard and Ethernet adapter. ROCKNIX's device tree masks SDR50/SDR104, so
      the slot runs at High Speed there (Kettle measured about 13 MB/s). Armada's, ours, lifts the mask
      but caps the clock at 37.5 MHz (`max-sd-hs-hz`), so a UHS card may negotiate SDR104 at that clock:
      untried on a Thor (Thorch reverted UHS as unstable; Armada #564 is a card failing, probably a
      Kingston). Any decent A1/A2 card; at these speeds a hibernate image of a few GB takes minutes to
      write, and games load slowly from SD. USB-C is
      dual-role and the kernel has hub, HID and USB Ethernet drivers; a hub with both on a Thor isn't
      reported anywhere. Without a keyboard: ROCKNIX's USB network gadget (169.254.170.2) on the
      known-good image. No serial console is known.
- [x] A known-good image to compare against: ROCKNIX 20261001's SD image, downloaded and checked
      (`~/.cache/thor-vm/rocknix/ROCKNIX-SM8550.aarch64-20261001.img.gz`, sha256
      `2314561e75bc8dbbc91a7dd5aac719d49ed98d07428d8d0967797a79c0b3b16f`). Pocknix v0.4.0 for comparison if
      needed (10 GB: https://pocknix.shuuri.net/images/pocknix-sm8550-20260912-sd.img.zst, sha256
      `c67f3697511a46a04e7e70663b6055c45c00b688462ea0fce2dad3999ac9ba47`).

### What Thorch and Armada do that we don't (read 2026-10-20)

Thorch (github.com/thorch-os/thorch) is stale: kernel 7.1.2 and ROCKNIX `next` of July; its move to 7.2
was closed unmerged. Armada (github.com/armada-os/armada) is active: its own Linux 7.2.6 with about 190
patches, each with its source in their `packages/kernel/PATCHES.md`; Thor sleep power 0.77 → 0.46 W at the USB
input (commit 431bf57). Both run both panels at the same rotation, which settles that question.

For our image (small):
- [x] Pin s2idle: `MemorySleepMode=s2idle` in our sleep.conf.d (both projects ended up there; Thorch:
      `thorch-bsp/payload/etc/systemd/sleep.conf.d/50-thorch-native-suspend.conf`). Without it the kernel
      picks deep where firmware offers it.
- [x] `fbcon=rotate:1` on the command line, as Thorch requires, with `CONFIG_FRAMEBUFFER_CONSOLE_ROTATION`
      in `config.thor` (Armada's config lacks it, and without it the option does nothing): the console
      turned. The compositor turns both screens 90° by itself, from the device profile. Keep `/KERNEL`'s command line under 512
      bytes (Armada: the ABL may not read past that).
- [x] `CONFIG_SECURITY_LANDLOCK=y` in `config.thor` (found on the device 2026-11-12): arm64's defconfig
      and Armada's config leave it out, though `CONFIG_LSM` lists landlock, and without it pacman can't
      download anything ("Landlock is not supported by the kernel", its sandbox user `alpm` refused).
      thor-selftest checks that `/sys/kernel/security/lsm` lists landlock.
- [x] USB controller autosuspend (`power/control=auto` on the DWC3 device), so it doesn't hold a DDR vote
      while idle (Thorch `99-thorch-sm8550-usb-autosuspend.rules`, Armada `60-armada-usb-autosuspend.rules`).
- [x] Backlight names for the Brightness tab: top `ae96000.dsi.0`, bottom `ae94000.dsi.0` (not Kettle's
      "bottom-panel").

Our kernel is Armada's (decided 2026-10-20: the furthest community work, our own patches on top once we
have the device): linux-thor's PKGBUILD builds the Armada commit pinned in it (`_armada`; following them
is `tools/repo/follow-armada.sh`, after reading what changed in their `packages/kernel` and trying the
kernel on the device), with our config lines (`config.thor`) and our patches (the `.patch` files in its
`source=`: PB-OS's Thor fixes and ours, listed there with where each was tried). So these come with it: the gamepad across sleep (`0508`, `0515`, `1005`–`1007`, `0534`), rumble's
fixes (`1003`, `1004`), the s2idle stack (`0523`–`0526`, `0512`, `0522`, `0566`, `0204`, `0504` instead of
ROCKNIX's IPCC change), the wake sources (lid on opening only, volume up not), PCIe WAKE#, the codec's rails
in s2idle, the charge current limit (`0903`: 0 runs the device from the charger, for bypass), and since
664da8c (followed 2026-10-29): the top panel's frame-length calibration (ROCKNIX's, `0518`–`0518b`; our
thor-0005 until then), the ADSP FastRPC remote heap in the SoC device trees (`0623`), FastRPC's
context-leak fix (lore v3, which our pbos-0560 is rebased onto), smp2p's inbound state reset only on a
restart (`0569`: no storm of q6v5 handover interrupts while the sensors stream), a longer GMU firmware
init timeout (`0624`), rsinput taking large UART batches (`0515a`), uhid's output queue read under its
lock (`1008`) and OpenABL's QSEECOM allowlist (`0910`, UEFI variables from Linux).
Ours on top (linux-thor's `source=`, each patch's header with its source and where it was tried): PB-OS's
Thor fixes (battery, bottom panel and touch, the sensor hub's FastRPC routing, sleep's wake), the LRA
motor, the sensor hub's process types and PDR in the device tree, ROCKNIX's panel reset at the clock
handover and its QSEED4 preload of 7 behind the inline rotator (`rocknix-0018`: no seam in a
rotated layer split over two pipes, which direct scanout of a game uses), PB-OS's GEM fault at an mmap
offset (`pbos-0611`: Turnip's dma-buf mappings on the Adreno 740), 7.2.8's DisplayPort fixes, and fixes
from the later 7.2 stable releases and 7.4-rc (`stable-0004`..`0014`, `upstream-*`: hibernation's freeze
order, q6apm's PCM position and buffer mappings, GPU fence lifetimes, hci_qca, battmgr's USB type, UCSI
and pmic_glink's altmode, DP link training and HPD, GENI's QUP core vote, ath12k's panic handler
reverted, arm64 hibernation's resume, the WSA macro's volume after its clocks start), SteamOS-ARM-Port's
bounded fence wait at VM close (`sap-0009`), and Armada's fixes from after 664da8c (`armada-*`: colorops
across suspend, -EINVAL with no free SSPP, unhandled GPU interrupts masked, the haptics SoundWire port's
clock stop skipped). All untried on a Thor.
Candidates for our own patches, once tried on the device:
- [ ] The bottom touchscreen kept powered in suspend (`edt,retain-power-in-suspend` on its node: Thorch's
      `dts-patches/0005`, Kettle's device tree; the FT5452's power-off path is unsafe), if it misbehaves
      after sleep; with Armada #757 (a contact kept after fingers lift; a candidate patch, open).
- [x] The top panel's refresh calibration (uncalibrated it runs at 118.6 Hz): ROCKNIX's PR #3489 (after
      20261001; tested on a Thor: 118.63 to 120.09 Hz), its kernel patch in Armada's kernel since 664da8c
      (`0518`, the same sysfs names and ranges; ours was thor-0005) and its tool as ours
      (`thor-panel-calibration`, thor-system; the values in `/var/lib/thor/panel-calibration`, applied as
      the panel's driver binds). A frame_len_120 that leaves 2 when divided by 4 tints the panel green
      and raises its gamma at every brightness (github.com/armada-os/armada/issues/874, 2026-11-10, on a
      Thor: 54, 58, 62 and 66 tint; 52, 56, 60 and 76 don't, nor 59, the only odd value tried; 57 and
      the other values that leave 1 untried). frame_len_60 wasn't tried there. Ours never writes or saves
      such a value: the measuring steps by 4 from a multiple of 4, and a value it starts from or keeps,
      or one written by hand, becomes the multiple of 4 below (of the two nearest values known not to
      tint, the one with the higher rate: calibration ends just above 120 Hz; about 0.11 Hz higher),
      logged. The rule is in the device profile (`tints_at_2_mod_4`) and in
      `/usr/lib/thor/panel-calibration`. If a value that leaves 1 or 3, or a frame_len_60, turns out
      to tint too, the rule widens.
Done in userspace instead (2026-10-20), so no patch of ours:
- [x] The stick range: Thorch sets `axis-range = <1024>` on the gamepad node (its `dts-patches/0007`);
      Armada's device tree doesn't (they calibrate through rsinput's module parameters); without either,
      games see about 73 % of the sticks' travel (±1024 of the driver's ±1408). Ours: the same
      parameters, `axis_*_min=-1024 axis_*_max=1024`, in `/etc/modprobe.d/thor-rsinput.conf`
      (thor-system). Check with evtest that the corners reach the axes' ends.
- [x] Armada's `system-sleep/50-armada-powerbutton-suspend` (no wake by the power key with the lid
      closed): ClamShell turns the power key's wakeup off as the lid closes and on as it opens
      (`clamshell-system::lid`). `40-armada-wake-ledger` (what woke it): our `thor-wake-log` hook,
      `/var/log/thor-wake.log`.
- [x] The thermal sensors' wake interrupts off: Kettle's `60-kettle-tsens-nowake.rules` as ours,
      `75-thor-tsens.rules` (Thorch patches it out instead, `0003-thermal-qcom-tsens-skip-ayn-thor-uplow-wake-irq`).

To know:
- Linux 7.2 is end of life: its last release is 7.2.15 (2026-11-01). linux-thor is on 7.3.6 (2026-11-23)
  ahead of Armada, still on 7.2.6: their patches that 7.3.6 has are left out (`_armada_dropped`), those
  that don't apply or build rebased (`rebased-*`, 28 of them their own from their branch kernel-7.3);
  `tools/repo/follow-armada.sh` names those that change at Armada. Once Armada is on our Linux, both go.
- Mainline has the Thor since 7.4-rc1: `arch/arm64/boot/dts/qcom/qcs8550-ayntec-thor.dts` (with
  `qcs8550-ayntec-common.dtsi`), compatible `"ayntec,thor", "qcom,qcs8550", "qcom,sm8550"`, model
  `AYN Thor`, panels `ayntec,thor-panel-top` and `-bottom`, the sound card's model `AYN-Odin2`, and no
  gamepad (rsinput) node. Armada and ROCKNIX use `ayn,thor` and `qcs8550-ayn-thor.dts`. On a kernel with
  mainline's device tree these of ours would need changing (checked 2026-11-11): ClamShell's device
  detection (`crates/device`, `identify`: the whole entry `ayn,thor`, so the Thor would be the generic
  profile), `ConditionFirmware=device-tree-compatible(ayn,thor)` in `thor-drivers.service` and
  `thor-sensors.service`, and thor-boot's `qcs8550-ayn-thor.dtb` (and its test's). thor-selftest's check
  of the model (`AYN Thor`) holds; its sound card check and thor-ucm would need the card's name under
  that kernel, and the panel calibration Armada's panel driver's `frame_len_*` files.
- Hibernate: off for now. Nobody else has it on the Thor (Thorch sets `AllowHibernation=no`, its sleep
  config saying its power patches are written for s2idle; Armada masks it; ROCKNIX, Kettle, Pocknix and
  PB-OS don't configure it). Tried on 2026-11-12 (`systemctl hibernate`, kernel 7.2.6-thor-664da8c-3,
  with 7.2.8's arm64 resume fixes): the journal ends at "PM: hibernation: hibernation entry", the
  device restarts to the firmware's logo by itself, and the next boot finds no image ("PM: Image not
  found (code -22)": the swap file's signature, written last, never was). The next kernel started 31 s
  after the entry, too soon for a panic under `panic=30` plus the firmware's boot, so it was most likely
  a reset by the firmware or hypervisor (an access to memory the hypervisor took from Linux), not a
  Linux panic. The suspect: the snapshot copies every page Linux has allocated, and the ADSP's FastRPC
  remote heap (`adsp-rpc-remote-heap`, 12 MiB of reusable CMA at 0xc6000000) is allocated and then
  assigned away from Linux (`qcom_scm_assign_mem` to LPASS and ADSP_HEAP) for the sensors; reading it
  faults at stage 2. Not yet shown. So `AllowHibernation=no`, `AllowSuspendThenHibernate=no` and
  `AllowHybridSleep=no` in thor-system's sleep.conf.d: every sleep is a suspend, UPower powers off at
  3 %, and thor-selftest checks it. linux-thor's ramoops (`thor-0006`) keeps the kernel's log over a
  reset, in `/sys/fs/pstore` on the next boot (if the RAM keeps it), to find where it stops. If the
  remote heap is the cause,
  the fix is to make it a `no-map` pool (not in the linear map, so not in the image) in our device tree.
- The AYN key is `KEY_F24` from its own device (`gpio-keys-ayn`), not the gamepad; ClamShell already reads
  it there (`pad::device::AynKey`). Back is `BTN_BACK` on the gamepad.
- Open on Armada: the bottom touchscreen keeping a contact after fingers lift (#757, a candidate patch,
  untested); charging at about 4 W against Android's 27 W (#89).
- SDR104: Thorch tried it and reverted ("unstable UHS modes"); Armada lifts the mask but keeps a 37.5 MHz
  clock cap. An experiment, not a fix.
- The full notes: Armada's per-patch sources, Thorch's sleep history; the HDR experiment can take
  Armada's ICNA3520 profile (colorimetry and 650 nits peak, its gamescope script `ayn.icna3520.oled.lua`).

## Day one, in order

1. Boot Android, update its firmware, note the versions (Android build, bootloader). This unit (noted
   2026-11-11): Android build 1.0.0.377 (2026-02-06), firmware V02.09.001.01 of 2025-09-05; the OTA
   updater says it is the newest; baseband BP01.001(SG855GWFPAR01A01). Charge.
   The top panel's calibration doesn't come from Android: read over adb (2026-11-11, no root), Android
   1.0.0.377 has no frame_len in `settings list system`, `global` or `secure`, in getprop, or in the
   sysfs adb's shell can read, and no other project (ROCKNIX, Armada, SteamOS-ARM-Port) reads it from
   Android: all measure it on Linux. Ours is the Device view's measuring (about two minutes; the panel is
   timed by its own oscillator, which varies per unit: uncalibrated it runs at 118.6 Hz). Values written
   by hand into `/var/lib/thor/panel-calibration` are applied as they are, unless a frame_len_120 tints
   the panel (see "the top panel's refresh calibration" above): then the multiple of 4 below it, logged
   (`journalctl -t thor-panel-calibration`).
   How Android holds its charge (read over adb 2026-11-11, no root): at exactly 0 mA. With AYN's 80 %
   limit on (system setting `percent_80_charge_limit=1`) at 93 %: the battery's status Discharging, its
   `current_now` 0, the USB supply's `current_now` about 284 mA at 4.9 V (a 5 V / 900 mA SDP port): the
   system runs from USB with the battery bypassed. Charge separation alone (`is_charging_separation=1`,
   AYN's Direct Power Supply; the 80 % limit off) does the same at 93 %: battery 0 mA, USB 270–380 mA.
   `battery/charge_control_limit` stays 0 (its maximum 17), so neither uses it, and the battery node has
   no `constant_charge_current` or `charge_control_end_threshold`. So Android sends the charger firmware
   a request mainline's qcom_battmgr doesn't (mainline's least current is 100 mA; Armada #677 measured
   12–29 mA still charging below that). Open: find that request (needs root: AYN's service, or the glink
   messages to the firmware), for a kernel patch that holds at a true 0 mA.
2. **Check for a stock Linux boot mode before flashing anything**: enter the fastboot menu (hold Power and
   Volume down) and look for the default-boot switch (Android / Loader, or Android / UEFI). Note exactly
   what it offers. This unit's bootloader came unlocked (over adb 2026-11-11: `ro.boot.flash.locked=0`,
   `ro.boot.vbmeta.device_state=unlocked`, verified boot state orange, slot `_a`), and its menu (looked at
   2026-11-11) has Switch Boot mode, Android or UEFI, with no unlocking or wipe needed. Set it to UEFI
   for steps 5 and 6 (and back to Android for Android). Skip step 4 unless the UEFI way fails.
3. Back up first anyway: `tools/device/android-backup.sh` copies the
   bootloaders (abl, loader, xbl) and the device's own partitions (persist, devinfo, the radios'
   calibration and the rest AYN's packages don't hold or would overwrite) to `/sdcard/thor-backup/` with
   checksums; copy that folder off the device. To run it: copy it and its one-line launcher,
   `tools/device/run-android-backup.sh`, to the internal storage's top folder (`adb push` to `/sdcard/`)
   and give the launcher to "Run Script as Root"; its output goes to `/sdcard/thor-backup.log`. AYN's
   runner hands a script to its root service one line at a time (logcat: `PServiceBridgeV2: Send code=0,
   data=[<line>]` per line), so a script of several lines does nothing through it; the launcher, one
   line, runs the script with `sh` as root (uid 0, SELinux context `pservice`).
   Done 2026-11-11: the backup taken (39 partitions, 372 MB) and checked (`sha256sum -c SHA256SUMS`, all
   OK), kept off the repository in `~/Downloads/thor/thor-backup-20261111/`. It holds keystore and
   persist, private to this device: never committed.

   **The way back, whatever breaks: AYN's factory packages** (from the AYN Discord's #thor-general-faq,
   in `~/Downloads/thor/`): `Thor_20260112.7z` and `Thor_20260206.7z` (1.0.0.377) are full flash packages
   for Qualcomm's emergency download mode (EDL): every partition's image (the stock `abl.elf`, AYN's
   U-Boot `loader.img`, boot, super, the firmware), `rawprogram*.xml` and `patch*.xml` for UFS, and the
   device programmer `xbl_s_devprg_ns.melf`. EDL is in the boot ROM, so this works with the ABL or anything
   after it broken. AYN's tutorial (the `.docx` beside them): QFIL (QPST 2.7.496, in the same folder;
   Windows), storage UFS, the `xbl` programmer, all the XMLs; the Thor off and connected by USB, hold Power
   and both volume keys until the computer sees the port (Qualcomm's 9008), then Download. On Linux,
   Linaro's `qdl` does the same: `qdl --storage ufs xbl_s_devprg_ns.melf rawprogram*.xml patch*.xml`. The
   full flash erases Android's data; leave `persist.img` out (edit it out of the rawprogram XML) unless
   persist itself is lost. For only the ABL, `fastboot flash abl_a`/`abl_b` with the stock `abl.elf` (or
   the backup) while fastboot still works. `Thor_20251120_ota.zip` is an ordinary Android OTA
   (`payload.bin`): rollback from Android's Local Update (renamed `update.zip`, 35 % battery or more).
4. Only if the UEFI way doesn't boot our card (steps 5 and 6): flash OpenABL 1.2 (downloaded; see "How the boot works") to `abl_a`
   and `abl_b` with `tools/device/abl-flash.sh`, after step 3's backup: copy `abl_signed-SM8550.elf` to the
   internal storage as `thor-abl/abl.elf` (`adb push abl_signed-SM8550.elf /sdcard/thor-abl/abl.elf`, or
   as a file over USB), the script and its launcher `tools/device/run-abl-flash.sh` to `/sdcard/`, and
   give the launcher to "Run Script as Root" (as step 3; its output in `/sdcard/thor-abl-flash.log`).
   It writes the slot not in use first,
   reads each slot back past the page cache and compares its SHA-256 with the file's, and stops at the
   first that doesn't hold it; the runner only says "completed", so read its report,
   `/sdcard/thor-abl/flash.txt`: it must end `done: abl_a and abl_b hold ...` with `2a2808d1...c830163`.
   Not ROCKNIX's or Armada's `flash_abl.sh` and `backup_abl.sh`: they read and write `/sdcard`, the
   internal storage, while their files are on the SD card (`/storage/XXXX-XXXX`), and are several lines,
   which AYN's runner sends one at a time (step 3), so they do nothing and the runner still says
   completed (likely both in Armada #650; #884 is a Thor whose OpenABL flash this way didn't take). OpenABL
   is the fallback to stock UEFI: it boots our loader entry itself, before anything else on the card.
   ROCKNIX's ABL comes last, flashed the same way (its ELF as `abl.elf`), and needs step 6's
   `EFI.disabled`. The way back: step 3's `abl_a.img` as `abl.elf`, the same script (or EDL, step 3).
   Check that Android still boots.
   In the menu (hold Volume down at power-on): Boot mode Linux, Boot source SD card. OpenABL needs no
   Device model for our card (the entry names its device tree; Display rotation by hand if its menu is
   sideways); ROCKNIX's ABL needs Device model AYN Thor.
5. Boot a known-good image from SD: proves the bootloader, the SD slot and the screens. For the stock
   UEFI way it has to be one that boots through UEFI: Kettle Linux's (GRUB through AYN's U-Boot; none
   downloaded yet, from github.com/kettlelinux/kettlelinux's releases), not ROCKNIX's, which boots only by
   `/KERNEL` under an ABL. Under an ABL (step 4), ROCKNIX 20261001 (downloaded; OpenABL 1.2 still boots
   its `/KERNEL`, OpenABL's next release won't); don't update ROCKNIX or install it to internal storage
   (it re-flashes the ABL). Note what its session shows for outputs, inputs (`evtest`), the gamepad's
   device and buttons, sound devices, Wi-Fi (ROCKNIX: `swaymsg -t get_outputs`, `-t get_inputs`).
6. Boot our image from SD. If it doesn't come up, the known issues above are the suspects, in order.
   Which way it boots: under stock U-Boot (Switch Boot mode UEFI, this unit's way), systemd-boot
   (`BOOTAA64.EFI`) with the entry `thor.conf`, which nobody has run on the Thor. If UEFI goes back to the
   bootloader, as Armada #884 saw on its card (likely no bootable media found), the suspects are U-Boot
   not finding the SD card or not starting systemd-boot; Kettle's image (step 5) tells which, and OpenABL
   (step 4) is the way round. Under OpenABL, the loader entry `thor.conf` first (OpenABL starts the kernel
   itself, with the entry's initramfs and device tree, as Armada's cards boot since their PR #846), then
   `BOOTAA64.EFI` (systemd-boot, reading the same entry), then, under 1.2, `/KERNEL`; "ABL mode: Verbose"
   shows why an entry fails. Under ROCKNIX's ABL, first rename `EFI` on the card's FAT partition to
   `EFI.disabled` (on the PC; thor-boot's updates keep it so): it takes `BOOTAA64.EFI` before `/KERNEL`
   and fails on systemd-boot (Armada #846); renamed, it boots `/KERNEL`, as Thorch and Pocknix do. A
   kernel panic reboots after 30 s (`panic=30`).
   Serial console: none known; a USB keyboard and the screen, or ssh over USB Ethernet (after setting
   a password and turning Remote login on in ClamShell's Device view). Each boot runs
   `thor-selftest` (from early on, not waited for): a pass at once (the kernel, its command line, our
   packages' versions), and one 90 s later (firmware and remote processors, both screens and
   backlights, the input devices by name, the fan, the battery and the power group's access, zram and
   the swap file, the SD card's mode and scheduler, sound, Wi-Fi, Bluetooth, the session, and from
   ClamShell's log the panels' millimetres as their connectors give them, its panics, threads given up,
   errors, warnings and restarts), each line `ok`, `FAIL` or `info`, into the
   journal (persistent, on the card) and `/var/log/thor-selftest.log` (the last 20 boots). If the boot
   gets that far but nothing shows, read them on the PC from the card's root:
   `journalctl --directory=MNT/var/log/journal -t thor-selftest` (and `-b -1` etc. for earlier boots;
   the whole journal is there too), or the log file. By hand on the device: `sudo thor-selftest --now`.
   A boot that fails before the root is mounted leaves nothing on the card.
7. Library: put games in `~/Roms/<system>` and videos in `~/Videos/Films` and `~/Videos/TV` (a folder per
   series); add a TMDB key to `~/.config/clamshell/library.json` (`"keys": { "tmdb": "..." }`) for films' and
   series' posters and overviews; Tools → Rescan library. PlayStation games need a BIOS for the
   PlayStation core (Beetle PSX HW: `scph5501.bin` or another it lists, in `~/.config/retroarch/system`;
   the old PCSX ReARMed, which didn't, is a 2016 package in Arch Linux ARM that no longer installs beside
   `libretro-core-info`).
8. Maintenance: set a password (ClamShell's Device view; the Maintenance app asks it for sudo); install
   Claude Code (`curl -fsSL https://claude.ai/install.sh | bash`) and log in; then a first `/maintain`
   from the dock's Maintenance app (it updates through pacman; nothing of this repository is on the
   device but its packages).
9. Steam, the native ARM64 client first (see "Steam").

## Steam

Steam's client is heavy (steamwebhelper is a Chromium), and on an ARM machine the question is whether the
client itself runs natively; games run through Proton or FEX either way, unless native ARM64.

Valve's native ARM64 client (researched 2026-10-20). Valve publishes it on its update servers, stable
(`steam_client_linuxarm64`) and beta (`steam_client_publicbeta_linuxarm64`), but links it nowhere and
closes ARM bug reports as unsupported. Armada (beta, `steamdeck_publicbeta`), Thorch (beta) and ROCKNIX
(since 2026-04) all run it on the Thor. It is linked for 4 KiB pages (the Thor's kernel has them). Windows
games run through Valve's "Proton 11.0 (ARM64)" (Wine as ARM64EC, FEX inside), which Steam fetches like
any Proton: nothing on the system. x86 Linux games, and x86 Proton, run through Valve's FEX-Emu
compatibility tool, which Steam fetches too and which takes its x86 root filesystem from
`/usr/share/guestos/fex-mesa`: ours is `fex-guest` (our x86 Mesa) with Valve's x86 libraries around it,
downloaded by `fex-guest-setup` at Steam's first start (steam-android-plan.md 2.5). The x86 client under
FEX (Canonical's snap) is the fallback, slower (its UI emulated).

Ours: `steam-setup` (thor-session), after Thorch's installer for Arch Linux ARM, run as the user on the
first start of `steam` (thor-session too), in a terminal that closes once it is done; `steam` then starts
the client outside it, in the same launch (ClamShell waits for the launch's next window when the
terminal's closes), and a start once set up opens no terminal:
- Valve's runtime for the client (steamrt3c arm64, `repo.steampowered.com/steamrt3c/images/<version>/`,
  checked against its SHA256SUMS) and the client's binaries (the beta manifest's
  `bins_linuxarm64_linuxarm64` zip, checked against the manifest's sha2) into `~/.local/share/Steam`.
  The zip names a few links and a folder with backslashes (moved where they belong: `steamrtarm64/libs/`'s
  `libnghttp2.so.14` and others) and makes its files world-writable (taken away).
- Links: `~/.steam/{steam,root,sdkarm64,steamrtarm64}`, and in `~/.local/share/Steam/lib/aarch64-linux-gnu`
  the older libraries the client wants that Arch Linux ARM has newer or none of (gtk2's and ibus's from
  Valve's runtime, libvpx 6 from the client); `steamrtarm64/steam-launch-wrapper` to
  `../linuxarm64/steam-launch-wrapper` (Steam's own update removes it, and then every Proton launch exits
  with 127: Thorch's `thorch-repair-steam-arm64`); `~/.steam/sdk64` and `sdk32`'s `steamclient.so` from
  the first place that has one (Thorch's). Remade at each start and after an update. What it still lacks, `ldd` of
  `steamui.so` lists at the end.
- Steam's icon (`steam.desktop`'s `Icon=steam`; only Valve's launcher package has it): `icons/*/steam.png`
  from the launcher's source tarball on `repo.steampowered.com/steam/archive/stable/`, pinned to a
  version with the SHA-256 that Valve's signed `.dsc` gives, into `~/.local/share/icons/hicolor`, where
  ClamShell looks first. At each start `steam` fetches it behind Steam if it is missing. The Library
  shows it from its next read (ClamShell's start, Rescan library).
- A first run (`steam -exitsteam`) that fetches the rest of the client. Then `steam` starts it as Armada's
  launch-steam does (its folder and the links first in the library path, the runtime's tools on the path,
  SYSTEM_PATH and SYSTEM_LD_LIBRARY_PATH kept for compatibility tools) with Thorch's flags (no
  verification, repair or update of the client against a bootstrap it didn't install), so
  `steam-setup --update` updates it (maintenance).
- Big Picture, as ClamShell starts it (`-gamepadui -silent`, or `-gamepadui -silent -applaunch ID` for a
  game; `steam.desktop` runs `steam -gamepadui`); no gamescope, no SteamOS stubs (those are for SteamOS's
  own session).

Tried 2026-10-20 on the PC into a scratch home (the client's first run left out): the downloads, checksums,
backslash names and links. On the device: whether the first run and the start work as written; whether
`steam -gamepadui -silent` stays out of sight; the beta's known issues (the quick access menu freezing
Big Picture on Adreno, Steam #13544; Remote Play's decoding on SM8550's video decoder, #13428).

Then, either way, Steam made as light as it goes, measured before and after with `tools/inventory.sh`
(Steam's memory and CPU idle in its tray, and while a game runs):

- Started as ClamShell starts it, `-gamepadui -silent` (to its tray, no window).
- Its settings: Low Performance Mode (Library), shader pre-caching's background processing off unless a
  game stutters without it, no start with the computer (ClamShell starts it).
- Whether Steam idle behind a game costs much: if so, try Steam set to Pauses hidden in ClamShell (its
  downloads and friends stop while hidden; a game's need of the client while running decides it).

## Testing our system on the device

Each subsystem, then hibernate with each in use (hibernate matters more to me than suspend).

- [ ] Games paused when hidden (the default): a few native games and Proton games (FEX) frozen for
      minutes behind the Library, then shown: drawing, sound, the controller; any that jumps ahead or stalls
      after (its frame time step); whether a game hidden behind the Library still draws (then it is frozen
      after the grace) or stops (low CPU and GPU); whether loading and shader compiling are told from
      drawing (half a core, the GPU under 5 % on Freedreno); a frozen game's memory going to zram.
- [ ] An online game frozen behind the Library: whether it is dropped (then it is set to run).
- [ ] Sleep while busy: an idle session (ClamShell, PipeWire, Steam in its tray, Waydroid up)
      stays under the busy thresholds (the user's processes 0.3 core, the network 100 kB/s), so it
      sleeps; a Steam download keeps it awake (`sleep: not now` in the journal).
- [ ] Stick lights: Settings, Lights, Ember for All: both sticks orange (a wrong order shows blue:
      the channel order is `StickLights::thor`'s); the sliders change them live; unlinked, one stick
      only; brightness 1 % barely lit, 100 % full; charging with "Charging shows the battery" on, red to
      green by the charge, back to the colour unplugged; on again after sleep; off when ClamShell
      stops. If nothing lights: `ls -l /sys/class/leds/rgb:l1/` (the power group's write access, from
      `73-thor-power.rules`) and `lights:` in ClamShell's log.
- [ ] A second controller paired over Bluetooth while the Thor's own pad is grabbed: what ClamShell
      does with it (`CLAMSHELL_GAMEPAD`), and whether games get it as a second player.

- [ ] Screens: both on, right size, orientation and position; ClamShell's view on DSI-1.
- [ ] Touch: the bottom screen's touch on DSI-1 (the compositor maps each touchscreen to its screen); two
      fingers on the bar at once (one sliding, one tapping); below the bar, a finger sliding over anything
      points (on a list only sideways; it fades; taps click, two fingers scroll) and taps act again a second
      after (or when a text field takes focus); the Touchpad tab points at once: how it feels, the threshold
      (`POINT_START`).
- [ ] Gamepad: evdev events; our virtual pad and pad mouse; per-game keymaps (a key chord, the pointer
      from a stick) and deadzone; the back buttons' key codes (ClamShell takes BTN_TRIGGER_HAPPY1-4 and
      BTN_GRIPL/R/L2/R2 as L4, R4, L5, R5); unplugging
      the controller mid-game (the game's pad stays, at rest, and picks up again); A held on an
      on-screen key while Select moves the pad away (the key must not keep repeating).
- [ ] Back button (the small round one at the bottom screen's bottom-right corner): which device and
      key code it sends (`evtest`). ClamShell assumes KEY_BACK on the controller (`BACK_KEY` in
      `pad/remap`, and the fake pad's `back`); if it comes from a separate button device, the pad thread
      has to read (and grab) that one too. Then: Back as a keymap input in a game (mapped to a layer, a
      key), Back on ClamShell's screens goes back, and on the keymap edit screen it selects Back.
- [ ] Home then Back with Steam: the virtual pad's Guide (BTN_MODE) while both are held opens Steam's
      overlay, and Guide chords (Guide with a button pressed meanwhile) work; Home alone still goes to
      the Library, Home with R1 takes a screenshot.
- [ ] The small buttons' codes (`evtest`), which ClamShell assumes from Armada's driver and PB-OS's map:
      the AYN button under the screen KEY_F24 on its own device (`gpio-keys-ayn`), Back BTN_BACK and
      Home BTN_MODE on the gamepad. AYN and Back are keymap inputs already (`Button::Ayn`, `Button::Back`:
      AYN the game's Guide unless mapped, Back never on the game's pad); Home stays the system's. If a
      code differs: `AYN_KEY` / `BACK_KEY` in `pad/remap/mod.rs`. Also confirm the face buttons' codes (`evtest`):
      PB-OS found rsinput sending the top one (X) as BTN_WEST and the left one (Y) as BTN_NORTH, an Xbox
      pad's letters by place as xpad's, so ClamShell swaps X and Y as they come in for rsinput as for
      xpad (its log: "by letter (xpad, rsinput)"); bottom (B) BTN_SOUTH, right (A) BTN_EAST. If the top
      one turns out to send BTN_NORTH, drop rsinput from `pad::device::letter_codes`. And that games
      see them as expected through the virtual
      pad (written by letter, as an Xbox 360 pad's), and that there are no back buttons.
- [ ] Gyro: the IMU is the ADSP's (see "The hardware"). First the hub: `systemctl status thor-sensors
      thor-sensors-root` active, `/var/lib/thor-sensors/registry` made ("made the sensor registry" in
      the journal), sound still working after it started. Then ClamShell's log, with a gyro keymap in use
      or "Calibrate gyro" (the gyro is open only then): "the gyro opened, for ... (the sensor hub)", and
      with `RUST_LOG=clamshell_system::input::pad::sensor_hub=debug` "the sensor hub is up", "the gyro
      streams at 200 Hz" (else "refused a request"); back on the Library, "the gyro closed, not used". Then the
      axes and signs (PB-OS hadn't checked them in Steam's preview yet): turning the device to the left
      (yaw), tipping its top away (pitch), tilting it right (roll), against what the pointer does with a
      gyro keymap; a wrong one is a sign or row in `THOR_TURN` (`pad/sensor_hub.rs`). Its offset at rest (°/s, and how it drifts warm): whether
      the still detection (under 5 °/s, within 0.5 °/s, for 1.5 s) catches it and doesn't eat slow aim,
      and "Calibrate gyro". Then the feel: gyro to the pointer at each speed (pixels per degree),
      acceleration and tightening's defaults, which way turning and tilting move it (`ROLL_TURNS` in
      `pad/remap/mod.rs` for tilting), gyro to a stick with its minimum, holding a trigger to aim, and the
      ratchet. Then fixtures for the parser's tests, which so far check it against its own encoder: with
      `RUST_LOG=clamshell_system::pad::sensor_hub=trace` the hub's datagrams are logged in hex; the
      gyro's SUID report and a few sensor events go into `pad/sensor_hub.rs`'s tests.
- [ ] The gyro across sleep, with FastRPC's context-leak fix (under pbos-0560) and smp2p's restart-only
      reset (`0569`): ten suspends and resumes with a gyro keymap in use; after each the gyro streams
      again ("the gyro closed, for sleep", then "the gyro opened, for a keymap"), and `dmesg` has no
      "Handover signaled, but it already happened" storm, no "fastrpc_invoke: TIMEOUT", and every
      "msm/adsp/sensor_pd is down" followed by its "is up". hexagonrpcd's memory
      (`grep VmRSS /proc/$(pgrep -x hexagonrpcd)/status`) and `/sys/kernel/debug/dma_buf/bufinfo`'s count
      flat across the cycles.
- [ ] Rumble: a game's rumble on the controller's motors at each Rumble setting; the keymap's buzzes (a
      layer armed or toggled on, and off: `Buzz` in `pad/rumble.rs`, 40 ms at 40000 on the light motor,
      30000 on the heavy one) felt, and not confused with a game's.
- [ ] Drawing cost: how long a full redraw of each screen takes on the device's CPU (our own drawing, no
      GPU; `cargo test --release -p clamshell-ui frame_times -- --ignored --nocapture`; on a 5900X, recorded
      and played straight into the buffer, 0.6 ms for the top screen, 0.12-0.35 ms for the bottom, and
      recording a frame and finding it unchanged, which every event costs, 0.001-0.022 ms; the image and mask blends
      vectorise for NEON, checked in the aarch64 build: `ld4`/`st4` per channel, `umull`/`umlal`, `ushr`)
      and what the second screen costs in power while a game runs (a slider held, a list flung, the
      keymap edit screen with its labels).
- [ ] The buttons' codes (`evtest` on the controller): which physical button sends `BTN_MODE`, which
      ClamShell treats as Home (Home is on the left, the AYN button in the middle), and what the AYN
      and Back buttons send. The Home chords (`docs/history/compositor-mvp.md`, "The Home chords") assume Home
      is the left one.
- [ ] GPU: Freedreno (the compositor's GLES) and Turnip (`vkcube`, a game); the compositor's frame rate
      in sysinfo. Turnip's exported memory mapped at an offset (pbos-0611): a game that imports Vulkan
      memory into another API or process (a Proton game through DXVK, Eden or Edinx) draws without
      garbage or stale tiles; PB-OS's offset-mapping test (their 0611's commit) passes; `dmesg` has no
      GEM_WARN_ON from `msm_gem_fault`.
- [ ] Scanout, with `CLAMSHELL_SCANOUT=1` (opt-in, for this). At start ClamShell logs every plane either
      screen can use (rotations, formats and modifiers, colour pipelines and their operations) and the
      CRTCs' colour properties; keep that log. The spec sheet gives the panels as 1080x1920 (main, 120 Hz)
      and 1080x1240 (second, 60 Hz): natively portrait, mounted sideways, as our profiles assume; confirm
      with the connectors' native modes. From the kernel's source (`docs/history/compositor-mvp.md` section
      4): Armada's patch 0066 gives the VIG planes 90°/270° rotation for UBWC buffers only, 8888 and 2101010
      formats, height up to 1088, a rotated fullscreen plane taking two of the four VIG pipes.
- [ ] ClamShell alone on a screen, shown from its own buffers (`ui_scanout`): "ui scanout: the Top screen
      can show ClamShell alone from its own buffers", or "is composed: the CRTC has no degamma, colour
      matrix and gamma for the panel's colour", for each screen. Then "is scanned out" while it shows only
      ClamShell, and "is composed" while a window is on it. Its colours scanned out against composed (open
      and close a window over the same view): the CRTC's degamma, matrix and gamma (Armada's 0068) should
      look the same as the composed pass. A whole redraw on the turned panels (a tab switch) without a
      visible hitch.
- [ ] A fullscreen game shown from its own buffer (`window_scanout`): "window scanout: the Top screen shows
      window N from its own buffer", or "window N, alone on the Top screen, is composed: …" with the reason
      (a format the plane doesn't take, a refused test commit, picture settings only composing does). The
      panel's turn: the game the right way up, not mirrored. UBWC: a game refused first, then shown a
      moment later once it reallocates after the dmabuf feedback (native Vulkan, and through Proton, whose
      buffers come by Xwayland); `WAYLAND_DEBUG=1` on the game shows the feedback and the new buffers'
      modifier. Colour: whether the plane log has a pipeline of a 1D then a 3D LUT ("window scanout: plane
      N has no colour pipeline" if not); a game's picture with a curve on, shown directly against composed
      (a dialog over it composes it), should match. No seam (rocknix-0018): a game at a resolution below
      the panel's (720p, scaled up) and at the panel's own, shown directly, with a picture that has
      straight lines across the middle of the long side (a menu, a grid): no line repeated, missing or
      shifted where the two pipes meet, against the same composed.
- [ ] A game composed in one pass (`colour::render`): with SMAA or FSR on, or a buffer the plane refuses,
      "drm: the Top screen draws window N straight onto it"; a dialog over it "composes through the scene
      again".
- [ ] The GPU off with ClamShell alone: with both screens on their own buffers, the GPU's runtime power
      state (`cat /sys/bus/platform/devices/*.gpu/power/runtime_status`: suspended; the GPU's devfreq,
      `/sys/class/devfreq/*.gpu/`, at its lowest and its `trans_stat` not moving) and the battery's draw, against the same without
      `CLAMSHELL_SCANOUT`. Then with a game shown directly, against composed.
- [ ] The overlay and the cursor on planes (`plane_layers`): "plane layers: the Top screen's overlay on
      plane N, its cursor on plane M" (or "none (composed)"), and no "commit with its overlay and cursor
      planes failed". The HUD on over a game shown directly keeps it shown directly. The cursor (the pad's
      mouse mode, a desktop program): no "moving the cursor at once" warning, which would mean the DPU
      refuses the cursor-only update; it moves without lag while a game runs.
- [ ] The compositor's GPU priority: "EGL context created priority=Some(High)" in ClamShell's log (none:
      freedreno doesn't offer it here), and `cat /sys/module/msm/parameters/enable_preemption` (-1 or 1:
      the A740's four priority rings). Whether ClamShell's frames keep their pace while a game loads the GPU
      fully and is composed (the compositor's frame rate in sysinfo).
- [ ] The costs: the compositor's GPU time per frame while a game is composed at 120 Hz, with SMAA, FSR and
      sharpening on and off; ClamShell's memory (`grep VmRSS /proc/$(pgrep -x clamshell)/status`) idle and
      with a game, and the "made" and "dropped" lines of the buffers made on demand (`crate::hold`). In the
      GL VM it is about 83 MB idle, half of it shared libraries, and a game shown directly adds 1 MB.
- [ ] Whether `CLAMSHELL_SCANOUT` becomes the default: once the above hold, and nothing looks different
      from composed.
- [ ] If the planes don't rotate what games draw, the way without plane rotation: games render portrait
      themselves. A compositor can scan out a buffer whose buffer transform matches the output's, telling
      clients the transform it prefers (`wl_surface.preferred_buffer_transform`), as wlroots' scene does.
      Mesa's Wayland WSI needs a patch: report the preferred transform as `currentTransform`, and set
      `wl_surface.set_buffer_transform` when an app presents with that pre-transform (as Android's WSI
      does). DXVK needs one too, a cheap one: its present pass already copies the back buffer into the
      swapchain image, so that copy writes it rotated into a 1080x1920 swapchain (VKD3D-Proton likewise,
      probably). Only through Wine's Wayland driver (`PROTON_ENABLE_WAYLAND=1`): an X11 window under
      Xwayland can't set a buffer transform. Native games gain nothing. Both patches are upstream
      candidates.
- [ ] HDR, an experiment (the panels do no tone mapping of their own: no PQ signal or metadata as an HDR
      monitor takes, and an 8-bit link as the drivers set it; HDR as on phones: the panel driven brighter,
      ordinary content drawn dimmer within it, highlights above). Peaks from the spec sheets: top 650
      nits, bottom 550. The bottom needs no HDR, but it shows dual-screen emulators' second screen (DS,
      3DS, Wii U), so its white and colours must match the top's: with the top in headroom mode, the
      bottom's ordinary white at the same level as the top's (about 200 nits), and the two panels'
      white points and gamuts matched to begin with (two OLED panels can differ). First the facts: the DSI link's bits per colour and
      whether the display processor dithers (banding); how far the kernel's brightness goes and whether
      its top is near 650 nits or the panel's high-brightness mode is out of reach; which colour
      properties msm exposes on the connector and CRTC (CTM, GAMMA_LUT, DEGAMMA_LUT). Then a game with HDR
      under gamescope on the
      top screen with HDR output forced (its debug options), the peak at about 650 nits and ordinary
      content at about 200 (about 1.7 stops of headroom), the panel at the top of its brightness: do the
      highlights look better, without banding, heat or burn-in worries (a cap or time limit on highlights
      if needed). Only if it pays: a headroom output mode in ClamShell's compositor
      (`docs/history/compositor-mvp.md`, 4h). Built, to try on the device (`docs/picture.md`, "The
      headroom mode"): with PQ in front on the top screen, its backlight goes up to 4 times the
      brightness (at most its maximum) and everything on it is drawn that much dimmer, in steps over
      0.4 s; mpv's `hdr-out` profile sends PQ tone-mapped to that room. To check: no flash entering or
      leaving (`CLAMSHELL_HEADROOM_LEAD_MS`), the highlights' peak, banding with the dithering, heat.
- [ ] Wi-Fi from the Wi-Fi mode (NetworkManager): scan, join with a password, forget; polkit lets the
      session's user do it (tested in the VM as an autologin session user, not on the device).
- [ ] Bluetooth: does the chip work with ROCKNIX's kernel and firmware? Then the Bluetooth mode: pair
      headphones (sound moves to them) and a controller (no code needed), forget one.
- [ ] Text fields bring up the keyboard tab (text-input-v3 in ClamShell's compositor; Steam's own fields?).
- [ ] Sound through speakers and headphones; volume keys (ClamShell reads them from evdev: which
      device sends them?); the volume slider (`wpctl`); the volume tab:
      apps listed while playing (Steam, Proton games), their levels and mutes, switching outputs.
- [ ] Brightness: one backlight per panel in `/sys/class/backlight`? Which name is which screen (for
      the brightness tab's labels)? Ranges, whether logind's
      SetBrightness works on them, and whether the lowest level (raw 1) is still visible.
- [ ] Home button: which device and key code it sends (BTN_MODE on the gamepad, or KEY_HOMEPAGE on a
      separate gpio-keys device?). ClamShell takes BTN_MODE from the grabbed pad only; Steam's overlay
      then never sees it.
- [ ] Steam with the virtual Xbox 360 pad: the real controller (2020:3001, "AYN Odin2 Gamepad"; serdev,
      so no hidraw node to close) needs a udev rule that clears its joystick tags (SDL and Steam skip it;
      ClamShell finds it by its capabilities). Check that Steam lists one controller. Steam's Xbox configuration support stays off (its default), so games read
      the virtual pad directly and ClamShell's keymaps are the only remapping; check that Steam's desktop
      layout doesn't act on the pad outside games (it would beside ClamShell's pad navigation).
- [ ] Lid: the Thor reports a lid switch (`SW_LID`, gpio-keys-lid). logind, heeding the lid, once
      slept the device as it booted lying flat (2026-11-12), so logind ignores the lid (thor-system's
      logind.conf); a later check found the switch reading open at full opening. ClamShell turns the
      screens off as the lid closes, ignores input and the power key while it is closed, and sleeps a
      minute after the closing with Sleep when lid closed on (docs/state-machines.md, Idle and sleep).
      Check: closed, the screens go off at once and the log says "lid closed: screens off" and "idle:
      screens off, the lid closed", then a minute later "idle: sleep, 60 s with the lid closed"; opened,
      the screens are back at once; lying fully open, they stay on. With the lid closed the power key's wakeup is off (`cat
      /sys/class/input/input*/device/power/wakeup` of the `pmic_pwrkey` device), and a press doesn't wake
      it; opening the lid does. `/var/log/thor-wake.log` names what woke it each time.
- [ ] Battery: capacity, charging, power draw in sysinfo; the charge limit setting. Two ways to hold
      it, both in ClamShell (`tuning::Hold`): by default the charge current, as Kettle's kettle-powerd
      (0 from the limit until 5 % below it; ClamShell's log says "charging held" and "charging on"),
      since Kettle found SM8550's battery firmware never answers the end threshold's request (its patch
      `1190`; a firmware matter, not the kernel's). The other, the firmware's own threshold
      (`charge_control_end_threshold`; with Armada's patch `0904` a refused write fails, and ClamShell's
      log says so once): `CLAMSHELL_CHARGE_LIMIT=threshold`. The third, the battery firmware's own
      switches, which AYN's Android driver writes (`usb_charge_now`, `limit_capacity_charge`: PB-OS found
      them in the Thor's ADSP; their kernel patch `0545`, in linux-thor, puts them on
      `/sys/bus/auxiliary/devices/pmic_glink.power-supply.0/` as `retroid_charge_now` and
      `retroid_limit_capacity`; untried on a Thor): `CLAMSHELL_CHARGE_LIMIT=firmware`, its fixed 80 % for
      80 and charge separation for Bypass (90 stays the current's). To switch: `systemctl --user
      set-environment CLAMSHELL_CHARGE_LIMIT=…`, then `systemctl --user restart clamshell` (to keep it:
      that line in `~/.config/environment.d/`); its log says which at start. Try each at 80 and Bypass
      with the charger in: the level stops at 80, the battery's `current_now` drops to about 0. Firmware
      ones hold through sleep too, and if one works it may be what Android's own limit is. UPower
      sees it (the battery mode's graph) and powers off at 3 %; GPU time per program in the battery mode
      (msm's `drm-engine-gpu` in fdinfo).
- [ ] Bypass charging (Android has it: plugged in, the device runs from the charger and the battery is left
      alone; less heat and wear while playing). Charge limit's Bypass writes 0 to the battery's
      `constant_charge_current` (Armada's patch `0903`: the battery firmware's charge current limit; the
      other choices write `constant_charge_current_max` back). With the charger in and a game running,
      watch the battery's `current_now` and `capacity`: bypass is the current near zero and the level
      holding. Then: whether it holds after unplugging and plugging in again (ClamShell writes it at each
      change of the settings, at its start, on waking, and every 30 s while Bypass is on), and after a
      reboot. Armada PR #677 warns that charge currents under 100 mA charge unstably on the Thor (500 mA
      the spec's minimum): watch for the charger dropping out or the battery draining with 0; if so,
      Bypass may need a small current instead, or to go.
- [ ] Power profiles: cpufreq policies (3 clusters?), GPU devfreq, little-cores-only; the power group's
      write access (`ls -l` of a policy's `scaling_max_freq`: group `power`, writable).
- [ ] Fan: `clamshell-fan` running (`systemctl status clamshell-fan`, its log names the fan and the mode);
      see known issue 9.
- [ ] First boot: the root fills the card (`df -h /`), `/swapfile` is on (`swapon`), both command lines
      have `resume=` and `resume_offset=` (`cat /proc/cmdline` on the second boot, under each boot path),
      `journalctl -u thor-firstboot`. Time (timesyncd, `timedatectl`) and locale (`locale`).
- [ ] Internal storage (see "Internal storage"): `sudo thor-install` over ssh, then a boot without the
      card: `findmnt /` (btrfs on `sda20`, `subvol=/@`), `findmnt /home`, `swapon` (zram and `sda19`),
      `cat /proc/cmdline` (`root=PARTUUID=`, `rootflags=`, `resume=PARTUUID=`), `sudo thor-selftest
      --now`; Steam, saves and Wi-Fi as on the card. Then with the card in: which one boots. Android:
      whether it formats its data by itself.
- [ ] Screenshot: Print on a USB keyboard (`clamshell ctl screenshot`, the compositor's capture).
- [ ] Suspend and hibernate. Expect suspend to fail at first: ROCKNIX 20261001 turns SM8550's sleep off
      ("Sleep is currently broken": its `030-suspend_mode` quirk, power key ignored, a fake suspend
      instead), and its deep suspend is still an open PR (#3126, updated 2026-10-18: ~3 s resume, wake on
      the power key and the lid, 4-5 %/h on an Odin 2; with a PCIe fix "without which 7.2 never wakes up
      again", a 54 s freeze on the Thor put down to UFS idle, and the gamepad's fixes after resume). Our
      kernel is Armada's, which carries that work and more (s2idle, 0.77 → 0.46 W asleep on a Thor at the
      USB input): expect s2idle to work; its sleep power still far above a phone's. Kettle reports
      s2idle passing 5 `systemctl suspend` cycles on a Thor with its own kernel. Then hibernate: `systemctl hibernate`, then resume
      (from the ABL path and the UEFI path); every subsystem after resume (sound, Wi-Fi, Bluetooth, GPU,
      both screens and touch, gamepad); lid closed for over 30 minutes ends in hibernate; UPower's
      hibernate at 3 %. After a resume: ClamShell logs "woke from sleep" and "settings applied", and both
      screens redraw. In the x86 VM the image is written and found, but the resumed machine
      sometimes resets at once, or QEMU's ACPI S4 wakes the hibernating kernel; one resume went through.
- [ ] Time tab: the time zone set from the regions; "Set automatically" off and on (timesyncd); with it
      off, the date and time stepped (the bar's clock follows at once); 24-hour clock off and on.
- [ ] ClamShell's compositor: both panels the right way up, and a touch on each screen landing under the
      finger (the touchscreens report across their panels as mounted; `upright` in the compositor's input
      turns them back with the output's transform: if a touch lands mirrored or turned, that transform is the
      wrong way round).
- [ ] The session (only tried in the VM and nested on the desktop): autologin on tty1 starts
      `clamshell.service`, `graphical-session.target` is reached, and ClamShell and udiskie are active
      (`systemctl --user status`); launches run under `app-graphical.slice`. The failure path on the real
      console: with ClamShell made to fail (as in the VM: `ExecStart=/bin/false` in a drop-in), the
      session stops and tty1 says why: readable on the top screen (the right way up: the panel is
      portrait, fbcon may need `fbcon=rotate:`), and holding power then powering on starts it again.
      ClamShell isn't killed by its watchdog (30 s) while a heavy game loads.
- [ ] Steam's games, with the client that runs (see "Steam"; the follower and the found-window lineage
      were only seen on x86, a game itself is FEX or Proton's either way): a game started
      from ClamShell runs in its launch's service (`systemd-cgls --user`), Steam's launcher for it found
      by its arguments (`pgrep -af SteamLaunch`: `SteamLaunch` and `AppId=<id>` as arguments of their
      own, as `steam_launchers` in `launcher.rs` expects, whatever FEX puts before them); the entry ends
      when the game does; a game started from Steam's own window is found by its window and followed the
      same way; Suspend and Quit act on the game, not Steam.
- [ ] ClamShell's idle cost (review 4.2): wakeups per thread, idle on the Library, as measured in the VM (see
      process-control.md, "ClamShell's own wakeups"), and the CPU of a redraw; then whether the clock's
      tick every second is worth limiting to when the clock can be seen.
- [ ] Archives browsed in the Files tab (ratarmount, a service per archive): mounted, opened, unmounted
      when left; ratarmount is in Arch Linux ARM's repositories (else the image build fails).
- [ ] The launcher under real use: tools/vm/vm.py's checks again, on the device.
- [ ] FEX for x86 games (32-bit Windows games are the open question).
- [ ] Valve's FEX-Emu tool on `fex-guest`'s tree: an x86 Proton game (Dark Souls) and an x86 Linux game
      start, Vulkan on the guest's Turnip (`DXVK_HUD=devinfo`: Mesa 27.0.0-devel) with System and with
      Newest chosen, and an OpenGL game on freedreno.

From the review of 2026-10-21 (what Armada, ROCKNIX, Thorch and Kettle do, taken over untried here):

- [ ] ClamShell runs as a user service, in no logind session of its own: polkit's and logind's "the user's
      active session" has to resolve to tty1's autologin for these to work: the Device view setting a
      password (pkexec, polkit's `subject.active`), the brightness slider (logind's SetBrightness), sleep
      from its menu (logind's Suspend). Try each. (The VM's `account` check passes the password and
      Remote login through pkexec this way; there, a ClamShell started while the console's login was
      being replaced, ssh sessions open, had pkexec refused: see the VM's `session_units`.)
- [ ] The first device installed from an image made before thor-system had 10-thor-keep-modules.hook
      (none so far): its first kernel update can't keep the running kernel's modules (pacman reads
      pre-transaction hooks before installing the package that brings them): reboot right after it.
- [ ] A kernel update on the device: `pacman -U` a second linux-thor, then the card has the new kernel
      ("thor-boot: done"), the old release's modules are still there until the next boot
      (`/usr/lib/modules`), and still there after it while its slot is the second entry
      (`thor-prev.conf`, "…, previous kernel"; thor-old-modules keeps `/var/lib/thor/boot-releases`).
      Then the boot menu (`timeout 0`: a key held at power-on): whether the device's keys bring up and
      move in systemd-boot's menu, and the previous
      kernel boots from it with its modules (a deliberately broken kernel). And the FAT partition's
      room (`df -h` of it with KERNEL, KERNEL.new, both slots and the initramfs).

- [ ] The Device view (Tools, Device; it opens by itself at the first start): the sticks and triggers
      calibrated (let go, turn each stick around its edge, pull each trigger, let go: the extremes drawn
      as they are reached; then `evtest` on the virtual pad: centred at rest, the ends at the corners,
      the triggers 0 released and 255 pulled), the gyro calibrated, the
      top panel's refresh calibrated (about two minutes, the bottom screen off meanwhile; it says each
      rate before and after: ROCKNIX's Thor went 118.63 to 120.09 Hz, 59.90 to 60.04 Hz; after a reboot
      the boot checks show the values applied).
- [ ] Booted: the first check says `device tree: AYN Thor` and which way it booted (UEFI or `/KERNEL`),
      and `fbcon rotated` passes (the console reads upright).
- [ ] Touch: all four corners of both screens land where tapped (known issue 4).
- [ ] The bottom screen off by itself (dimmed after the brightness tab's Dim after untouched, off after
      its Screens off after; the tile's "Dark in game" off at once while dark): left alone, it goes off
      (ClamShell's log; the panel dark); a tap on it brings it back (touch still delivered to a
      powered-off output: if not, the pad's focus or Home+Start do). And the power it saves: the battery's draw with it dimmed and
      with it off (the panel is driven in video mode: streamed every frame until off).
- [ ] Wi-Fi with the device's own address (`ip link`: the same as the kernel's, not a random one), as
      Armada's and Kettle's NetworkManager config; the fan and battery drivers loaded at boot
      (thor-drivers.service: Kettle saw them late otherwise); `aplay` goes through PipeWire (pipewire-alsa).
- [ ] zram: `swapon --show` lists `/dev/zram0` (priority 100) and `/swapfile`; `sysctl vm.swappiness`
      is 180; a game frozen behind the Library goes to zram, and hibernate still writes to the swap file.
- [ ] The command line's additions: `/proc/pressure/` exists (`psi=1`; Waydroid's memory killer), and
      `/sys/module/ufshcd_core/parameters/uic_cmd_timeout` is 3000; no UFS errors after sleep (the 54 s
      freeze ROCKNIX saw).
- [ ] Sound under each boot path: the speakers, the headphones (plugging them in mutes the speakers)
      and the internal mic (`arecord`) both under the ABL path (`AYN-Thor`) and under U-Boot
      (`ayn-AYNOdin2`, now given the Thor's profile); no crackling after waking (PipeWire's buffers).
- [ ] The SD card: the mode it runs at (`/sys/kernel/debug/mmc0/ios`: SDR104 at 37.5 MHz, or High
      Speed) and its speed; card errors in the journal under load and after sleep (if any, put
      `sdhci-caps-mask` back as ROCKNIX has it). `cat /sys/block/mmcblk0/queue/scheduler` says bfq.
- [ ] The sticks: with the range at ±1024, the corners reach the axes' ends in `evtest`, and nothing
      goes past them (since Armada's `1301` the driver doesn't clip); if values pass ±1024, clamp them in
      the pad thread or use ROCKNIX's per-unit calibration (`gamepadcalibration`).
- [ ] The stick and power lights: lit at boot or not, off while asleep (Armada's kernel turns them
      off; ROCKNIX also does it from userspace before sleep, saying lit ones keep it awake).
- [ ] Steam: a Proton game starts (no exit 127: `steam-launch-wrapper`'s link), after Steam has
      updated itself too.
- [ ] Steam's launch hook (docs/runners.md; checked on the desktop's x86 client, not the ARM path):
      `ls -l ~/.local/share/Steam/steamrtarm64/steam-launch-wrapper` points at
      `/usr/lib/clamshell/steam-launch-wrapper`, and Steam calls it for every launch: a Proton ARM64
      game, a native arm64 game, a game started from Steam's own window (an Env tile variable for the
      game, `CLAMSHELL_HOOK_TEST=1`, in the game process's `/proc/<pid>/environ`, inside the container:
      `container=pressure-vessel` beside it). If Steam doesn't call it for some, the `localconfig.vdf`
      fallback (steam-android-plan.md 1.4).
- [ ] FEX reads the x86 emulation preset: `FEX_APP_CONFIG` in the game's environment and
      `~/.cache/clamshell/fex/*.json` seen inside the container (`ls` from `steam-runtime-launch-client`
      or the game's `/proc/<pid>/root`); then a TSO-sensitive game (crashes or glitches at Fast, fine at
      Safe), or FEX's own log (`FEX_OUTPUTLOG=stderr FEX_SILENTLOG=0`, its config dump) showing
      `TSOEnabled` as set. If FEX inside Proton ignores it, the presets as `FEX_*` variables instead
      (Kettle's way).
- [ ] The cap's FIFO and the Env tile reach a Steam game (`MESA_VK_WSI_PRESENT_MODE=fifo` in its
      environment with a cap set); a broken library.json gives the "started without its settings"
      notice and the game still runs.
- [ ] GPU hangs (the GMU): if any, ROCKNIX's and Thorch's workaround, `cpu0/cpuidle/state1/disable`
      (Pocknix turns it back on around sleep).
- [ ] The bottom touchscreen after sleep: still working, no contact left behind (#757); else the
      `edt,retain-power-in-suspend` patch (see "Candidates for our own patches").
- [ ] USB-C display out, with the DP fixes (`stable-0001`..`0003`, `upstream-0009`, `0010`): last, with
      nothing unsaved (Armada #529: a DisplayPort monitor hard-freezes the device on Armada's kernel).
      Capture ready first: netconsole to the PC over Wi-Fi
      (`modprobe netconsole netconsole=@/wlan0,6666@<PC's address>/`,
      `nc -ul 6666` on the PC, `dmesg -n 8`), or ramoops (a `ramoops` reserved-memory node in a dts
      patch of ours; `/sys/fs/pstore` after the reboot). Then a 1080p monitor, then a
      4K one (over two lanes 4K60 needs more than the link carries: it should be refused and 4K30 or
      less offered): the picture, its sound (`DP0 Jack`), unplugging and plugging again, and suspend with
      it plugged in. If it still freezes, the next suspects are Armada's own DPU patches (`0068` the
      DSPP's LUT DMA, `0070` its device tree register, `0077` the planes' colour pipelines): a build
      without them.
- [ ] The gamepad back from sleep or a replug while a game runs: the game keeps its pad (the virtual pad
      no longer made again for a stick a little off centre), and rumble requests while it is gone don't
      stall the game.

## If it happens

What to do about each problem we know of from the other projects, before trying anything new. Patches
named pbos-NNNN are PB-OS's (github.com/project-barry/pb-os, `external-and-mods/kernel-sm8650/sm8550`);
ours go into linux-thor's `source=`.

Boot
- Under stock U-Boot, UEFI back at the bootloader or nothing on the screen: U-Boot not finding the card or
  not starting systemd-boot (Kettle's image tells which; day one, step 6), then OpenABL (step 4). Under
  OpenABL, "ABL mode: Verbose" says why the entry failed; under ROCKNIX's ABL, check that `EFI` on the
  card is renamed `EFI.disabled` (step 6).
- `/KERNEL` alone fails (UEFI boots): the 62 MB Image; `CONFIG_DEBUG_INFO_BTF=n`, `CONFIG_DEBUG_INFO=n` in
  `config.thor`.
- ROCKNIX's ABL doesn't find the card: partition 1's type to Microsoft basic data (ROCKNIX's), in
  `tools/image/thor-image.sh`.
- A hang with nothing shown: `panic=30` reboots it; `earlycon=efifb` on the loader entry's options line
  (UEFI way) shows the kernel from its start.
- SD card errors (CRC, tuning) in the journal: ROCKNIX's `sdhci-caps-mask = <0x3 0x0>` on `mmc@8804000`
  back (a dts patch of ours; Armada drops it, Thorch reverted SDR104).
- A resume from hibernate hangs: costs that session only (the signature is reset when found); then
  hibernation not allowed again (thor-system's sleep.conf.d) until it is fixed.

Screens and touch
- Both screens upside down: a 270° turn instead of `Clockwise90` in the Thor's profile (`crates/device`;
  `Rotation` has no 270 yet; KWin's Rotated270 is the same turn named the other way).
- Touch turned or mirrored: a udev rule with `LIBINPUT_CALIBRATION_MATRIX` by `ID_PATH` (known issue 4
  has the matrices).
- The bottom screen sideways after it was off: ROCKNIX PR #3507 (sway didn't apply a transform to an
  output that was off): check that ClamShell's compositor applies it when it turns the output on.
- Bottom touch stuck after sleep even with pbos-0630: `edt,retain-power-in-suspend` on its node
  (Thorch's dts-patches/0005, Kettle's device tree).
- The session dies at start: `journalctl --user -u clamshell`; the GPU's firmware errors in
  `journalctl -k`.
- The bottom brightness slider: pbos-0620's range is ours, 0-4095; another range is one number in it.

Controls
- X and Y swapped: rsinput out of `pad::device::letter_codes` (ClamShell).
- The sticks feel steppy, or jumpy: ours is `rsinput.mcu_frame=10,4` (AYN's Android, in thor-system's
  `thor-rsinput.conf`); to compare, `6,2` (Armada's driver's) or `40,7` (PB-OS's) in an
  `/etc/modprobe.d/` file, or `echo 6,2 | sudo tee /sys/module/rsinput/parameters/mcu_frame` (taken
  at the gamepad's next start: a sleep and wake).
- A pad button slow to wake the screens, or the pad laggy with them on: the MCU's report interval
  (thor-0009), slower while `/sys/bus/serial/devices/serial1-0/idle` reads 1, which ClamShell sets only
  with the screens off; the slow interval is `rsinput.idle_interval` (50 ms).
- The sticks don't reach their corners, or pass them, or drift at rest, or a trigger reads pulled at
  rest (a game braking all the time): Tools, Device, Sticks and triggers (ClamShell calibrates this
  unit's centres and extremes, and its triggers' rests and full pulls: `device_view::calibration`,
  saved in its `calibration.json`; PB-OS found the real travel about ±740-1000 of 1408 per unit, and
  the triggers rest at about 145 and 71 of 1552). The range in `thor-rsinput.conf` is only the scale
  the calibration maps to.
- The pad dead after waking ("failed to resume: error -110"): Kettle's `kettle-rsinput` system-sleep
  hook, which binds the serdev device again.
- Rumble still a click, or too strong: the hv-haptics node's `qcom,vmax-mv` (thor-0001; Armada's RP6
  patch also sets the effects' waveforms).

Power and sleep
- GPU hangs ("OOB set GPU_SET" timeouts, GMU faults): ROCKNIX's, Thorch's and Pocknix's
  `cpu0/cpuidle/state1/disable`, or PB-OS's `sm8550-irq-affinity` (GPU interrupts on the big cores,
  no `irqaffinity=` on the command line); Armada fixed it in the kernel (0620-0622, ours).
- It wakes by itself: `/var/log/thor-wake.log` names the interrupt.
- Deep sleep, to compare with s2idle: `/etc/systemd/sleep.conf.d/zz-deep.conf` (after our `thor.conf`: the last one sorted wins) with `[Sleep]` and
  `MemorySleepMode=deep` (pbos-0505 and pbos-0547 are for it). Compare the battery over an hour asleep,
  the wakes, charging asleep (PB-OS: about 1 A asleep in deep sleep, 4.7 A awake), and that it comes
  back.
- High drain asleep: PB-OS's `sm8550-sleep` also moves audio streams to a null sink and suspends the
  sinks (an open stream keeps the audio DSP up); the stick lights.
- A USB device gone after sleep, or a reset on waking with something plugged in while asleep:
  PB-OS's 0540 (xHCI reset on resume) and 0539 (dwc3 role change deferred across sleep).
- UFS errors after long sleeps: PB-OS's note on `spm_lvl` (their `73-sm8550-ufs-sleep.rules`); Armada's
  0533.
- The charge limit doesn't hold: the other `CLAMSHELL_CHARGE_LIMIT` ways (see "Battery"); with
  `firmware`, whether `retroid_charge_now` survives unplugging and plugging in again.
- The fan stays at its boot speed: `systemctl status thor-drivers clamshell-fan`, `lsmod | grep pwm`.
- The Device view's password: "Not authorized" in ClamShell's log: drop `subject.local && subject.active`
  from `50-thor.rules`.

Sound and the rest
- No sound under U-Boot's way: the card is `ayn-AYNOdin2` there (thor-ucm gives it the Thor's profile).
- The mic: PB-OS found capturing through a PipeWire loopback on it killed PipeWire.
- Sound gone once the motion sensors started: the ADSP serves both; thor-sensors waits for the sound
  card (PB-OS: an ADSP restart after the sensors opened their sessions isn't reliably recovered); if it
  happens anyway, `systemctl disable --now thor-sensors` and a reboot.
- No gyro: `journalctl -b -u thor-sensors -u thor-sensors-root` (the registry, hexagonrpcd), then
  ClamShell's log (`pad:` lines); `ls /dev/fastrpc-adsp`. A registry made wrong:
  `/var/lib/thor-sensors/registry` removed (it is made again; it holds the unit's calibration).
- Drain from the gyro: ClamShell opens its stream only while a keymap in use or a calibration needs it
  ("the gyro opened, for ...", "the gyro closed, not used"), and closes it before sleep (a logind delay
  lock, as PB-OS's pbos-motiond; its log says "the gyro closed, for sleep") and opens it after if it is
  still in use. If the log lacks the line, `systemd-inhibit --list` shows whether ClamShell holds its lock.
- A DisplayPort monitor freezes the device (Armada #529) even with 7.2.8's DP fixes: a build without
  Armada's `0068`, `0070` and `0077`; if that doesn't help either, `status = "disabled"` on `&mdss_dp0` in
  a dts patch of ours until it is fixed.
- A DRM lease (a VR headset, gamescope per screen) leaves a thread stuck when it ends: PB-OS's 0610.

## Ideas to try once the device is here

Held back until real use shows whether they are worth what they cost.

- The bar reserved on the bottom screen. The second screen shows ClamShell's view, or the window moved
  there in front of it. The compositor could keep the bar above a window moved down and place the window
  below it, so the bar stays usable: its moved-down-windows button then acts like a tab (shows them;
  another tab brings ClamShell's view back), as Home + right stick press does. A toggle (Home+Y: still
  free), since it takes some 80 of the 1080 lines from what is below (a dual-screen emulator's second
  screen wants all of them). Worth it if, with windows below, reaching for the bar (or Home + right stick
  press) turns out to happen often.
- The two screens equally bright at the same percentage. Pocknix (fe33923, 2026-11-10) maps the bottom
  panel's backlight level through x^2.7 in its kernel driver, as the bottom panel is much brighter than
  the top at the same percentage; in the kernel because its writers (sway, Steam) set both screens to
  the same value, and a second, correcting write to the bottom takes about 33 ms on the DSI link. If
  they look unequal on the device: the same curve in ClamShell, the backlights' only writer, applied to
  the bottom's level before its one write, rather than a kernel patch.

## References

- ROCKNIX's Thor page (the Boot Mode note): <https://rocknix.org/devices/ayn/thor-sm8550/>
- ROCKNIX: <https://github.com/ROCKNIX/distribution> (SM8550 options: `BOOTLOADER="qcom-abl"`,
  `KERNEL_TARGET="Image"`), ABL: <https://github.com/ROCKNIX/abl>
- OpenABL (its README has the boot order and the menu): <https://github.com/OpenHandheldCollective/OpenABL>
- Thorch (Arch Linux ARM on ROCKNIX's Thor work, the closest model): <https://github.com/thorch-os/thorch>
- Pocknix (Arch Linux ARM for SM8250/SM8550 handhelds): <https://github.com/shuuri-labs/pocknix-os>
- Kettle Linux's Thor notes (stock U-Boot/UEFI, screens, touch, audio, power, gamepad):
  <https://github.com/kettlelinux/kettlelinux/blob/main/docs/THOR.md>
- Our tools: `tools/vm/vm.py` (virtual Thor, x86-64 and aarch64; `packages`, `thor-image`),
  `tools/repo/` (building, indexing and publishing the packages), `tools/image/thor-image.sh`,
  `packages/` (the PKGBUILDs), `tools/nested-session.sh`
