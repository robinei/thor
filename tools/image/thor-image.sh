#!/bin/bash
# Builds an SD card image for the AYN Thor on this PC, as root (tools/image/image.sh runs it with sudo):
# Arch Linux ARM from its mirrors and the Thor's own packages (packages/*, built by tools/repo/build.sh),
# installed with this PC's pacman for aarch64, their install scripts and hooks run through qemu-user
# (binfmt: qemu-user-static-binfmt), in ROCKNIX's SD layout so their ABL (or OpenABL) boots it.
# Afterwards pacman keeps the device current: [thor] in its pacman.conf is the published repository
# (tools/repo/repo.sh). Or the same system for the test machine (vm): Arch Linux for x86_64 with Arch's
# kernel and the Thor's packages built for it, booted by systemd-boot under UEFI (tools/vm/vm.py
# thor-image), to try the first boot and the first session.
#
#   thor-image.sh thor IMAGE REPO CACHE ROCKNIX_TAR FIRMWARE
#   thor-image.sh vm IMAGE REPO CACHE
#
# IMAGE: the image file (made beforehand at its size). REPO: the repository's folder (thor.db and the
# packages). CACHE: pacman's package cache (kept between builds). ROCKNIX_TAR: ROCKNIX's release (its
# /KERNEL: the boot image whose header ours keeps). FIRMWARE: the thor-firmware package (never published).
# pacman's config and keyring: tools/image/pacman-conf.sh's (XDG_CACHE_HOME: the user's, through sudo).
#
# Nothing in it is anyone's in particular: the user thor logs in on its own (autologin) with its account
# locked, no password, until one is set in ClamShell (its Device view, opened at the first start:
# thor-account); sudo takes that password; ssh is off until turned on there; the time zone is UTC until
# set.
#
# Two ways to boot, one FAT partition: the stock bootloader (U-Boot with UEFI, as Kettle Linux's Thor notes
# have it) starts systemd-boot (EFI/BOOT/BOOTAA64.EFI), which loads the selected thor-a or thor-b
# slot's kernel (an EFI program), initramfs and device tree; OpenABL boots the same loader entry itself;
# ROCKNIX's ABL boots /KERNEL, an Android boot image of the same kernel (with EFI renamed EFI.disabled: it
# takes BOOTAA64.EFI first, and fails on systemd-boot). Layout: GPT; 1: FAT "ROCKNIX" at 16 MiB, 512 MiB (room for thor-boot's new files beside the
# old ones), an EFI system partition (as Armada's and Kettle's, which ROCKNIX's ABL boots) with ROCKNIX's
# label, GPT name "system" and legacy-boot attribute; 2: ext4 THOR_ROOT, the system.
# thor-boot (thor-system) fills the FAT partition, here and after every update of what it is made of. The
# image is small to write; the card's first boot grows the root to the card and makes the swap file for
# hibernating (thor-firstboot, thor-system's). The test machine's: the same partitions, the FAT one its
# /boot (Arch's kernel and initramfs there, systemd-boot's EFI/BOOT/BOOTX64.EFI).
#
# Environment: THOR_TIMEZONE (default UTC), THOR_LOCALE (default en_US.UTF-8). For bringing up a device
# (never in a published image): THOR_BRINGUP=1 leaves the session off at boot (/etc/thor/no-session:
# the first console logs in to a shell; thor-session starts the session by hand), and THOR_SSH_KEY, a
# public key file, is put in the user's authorized_keys with sshd on, for ssh from the first boot.
set -euo pipefail
TARGET=$1 IMAGE=$2 REPO=$3 CACHE=$4 ROCKNIX=${5:-} FIRMWARE=${6:-}
HERE=$(cd "$(dirname "$0")" && pwd)
USER_NAME=thor
WORK=/var/tmp/thor-image
ROOT=$WORK/root
ZONE=${THOR_TIMEZONE:-UTC}
LOCALE=${THOR_LOCALE:-en_US.UTF-8}
SSH_KEY=${THOR_SSH_KEY:-}
[ -z "$SSH_KEY" ] || grep -q '^ssh-\|^ecdsa-' "$SSH_KEY" || { echo "THOR_SSH_KEY: no public key in $SSH_KEY"; exit 1; }
# The packages: the base system, an editor and a pager, and the Thor's (packages/thor: the metapackage
# that is the whole system, kept current by pacman; the test machine's: the same session and system with
# Arch's kernel).
PACKAGES=(base less vim)
case $TARGET in
    thor)
        # (thor-firmware first, below.)
        PACKAGES+=(thor)
        ARCH=aarch64
        # The kernel command line: ROCKNIX's tuning for SM8550, our root; PSI on (Armada's kernel has it
        # off by default; Android's memory killer in Waydroid needs it), not per cgroup (as Armada's
        # kargs.d/10-armada); the internal UFS given 3 s to answer across sleep (Armada's device-quirks:
        # SM8550's needs up to that, against the default 0.5 s); a panic reboots after 30 s (Thorch's). The
        # loader entry holds it; thor-boot sets the root and resume device (root= by the partition's
        # PARTUUID, at the build's run already; resume= once the first boot has made the swap file), adds the
        # quiet boot's options (its list) and copies it into /KERNEL.
        CMDLINE="rw rootwait console=tty0 fbcon=rotate:1 vconsole.font=ter-v32n allow_mismatched_32bit_el0 fw_devlink.strict=1 pcie_ports=compat irqaffinity=0-2 cgroup.memory=nokmem,nosocket nosoftlockup usbcore.interrupt_interval_override=045e:028e:2 psi=1 cgroup_disable=pressure ufshcd_core.uic_cmd_timeout=3000 panic=30"
        [ -e /proc/sys/fs/binfmt_misc/qemu-aarch64 ] || { echo "needs qemu-user's binfmt for aarch64: qemu-user-static-binfmt"; exit 1; }
        [ -f "$FIRMWARE" ] || { echo "no thor-firmware package: $FIRMWARE"; exit 1; }
        ;;
    vm)
        # (vulkan-virtio, mesa-utils and vulkan-tools: Vulkan on the host's GPU and its checks, with
        # tools/vm/vm.py thor-image --gl.)
        PACKAGES+=(linux thor-system thor-session clamshell thor-keyring vulkan-virtio mesa-utils vulkan-tools)
        ARCH=x86_64
        # (QEMU's two screens' modes, the second forced on: QEMU enables an output only once its window
        # reports a size, which a headless one doesn't; tools/vm/vm.py's KERNEL_VIDEO.)
        CMDLINE="root=LABEL=THOR_ROOT rw console=tty0 console=ttyS0 vconsole.font=ter-v32n psi=1 cgroup_disable=pressure video=Virtual-1:1920x1080@60 video=Virtual-2:1240x1080@60e"
        ;;
    *) echo "thor-image.sh thor|vm ..."; exit 2 ;;
esac
# The published repository, as the device's pacman reads it.
SERVER=https://github.com/robinei/thor/releases/download/packages

say() { echo "== $*"; }

[ "$(id -u)" = 0 ] || { echo "run as root (tools/image/image.sh)"; exit 1; }
[ -f "$REPO/thor.db" ] || { echo "no packages in $REPO: tools/repo/build.sh"; exit 1; }
# A failed run may have left its mounts and loop device.
umount -R -l "$ROOT" 2> /dev/null || true; umount -l "$WORK/boot" 2> /dev/null || true
losetup -j "$IMAGE" -O NAME -n | xargs -r -n1 losetup -d
rm -rf "$WORK"; mkdir -p "$WORK" "$CACHE"

say "pacman for $ARCH: the distribution's mirrors and keyring, the local [thor] first"
bash "$HERE/pacman-conf.sh" "$ARCH" "$WORK" "$CACHE" "$REPO"

say "partitions"
# (sfdisk: GPT; 1 an EFI system partition named "system" with the legacy-boot attribute; 2 Linux.)
sfdisk -q "$IMAGE" <<EOF
label: gpt
start=16MiB, size=512MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="system", attrs="LegacyBIOSBootable"
type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="THOR_ROOT"
EOF
DEVICE=$(losetup -Pf --show "$IMAGE")
trap 'umount -l "$WORK/boot" 2> /dev/null || true; umount -R -l "$ROOT" 2> /dev/null || true; losetup -d "$DEVICE" 2> /dev/null || true' EXIT
udevadm settle
mkfs.vfat -F 32 -n ROCKNIX "${DEVICE}p1" > /dev/null
mkfs.ext4 -q -F -L THOR_ROOT "${DEVICE}p2"
mkdir -p "$ROOT"; mount "${DEVICE}p2" "$ROOT"

say "the FAT partition: the loader and our command line"
mkdir -p "$WORK/boot"; mount "${DEVICE}p1" "$WORK/boot"
mkdir -p "$WORK/boot/EFI/BOOT" "$WORK/boot/loader/entries"
# (timeout 0: systemd-boot's menu only while a key is held at power-on.)
printf 'default thor.conf\ntimeout 0\n' > "$WORK/boot/loader/loader.conf"
if [ "$TARGET" = thor ]; then
    # /KERNEL starts as ROCKNIX's (its addresses and page size are what the ABL wants); thor-boot puts our
    # kernel, initramfs and command line into it, and the files systemd-boot loads beside it. No \dtbs:
    # the entry names its device tree, which OpenABL takes over its Device model's, and since OpenABL's
    # 7bc320c (after 1.2) .dtb files there would stop a Linux boot until a Device model is picked.
    bsdtar -xOf "$ROCKNIX" '*/target/KERNEL' > "$WORK/boot/KERNEL"
    printf 'title   Arch Linux ARM (Thor)\nlinux   /thor-a/Image\ninitrd  /thor-a/initramfs.img\ndevicetree /thor-a/thor.dtb\noptions %s\n' \
        "$CMDLINE" > "$WORK/boot/loader/entries/thor.conf"
    umount "$WORK/boot"
else
    # The test machine's: Arch's kernel and initramfs, put into /boot (this partition) by its packages.
    printf 'title   Arch Linux (Thor test machine)\nlinux   /vmlinuz-linux\ninitrd  /initramfs-linux.img\noptions %s\n' \
        "$CMDLINE" > "$WORK/boot/loader/entries/thor.conf"
    umount "$WORK/boot"
    mkdir -p "$ROOT/boot"; mount "${DEVICE}p1" "$ROOT/boot"
fi

say "the system and the Thor's packages (pacstrap)"
# The Thor's firmware first (never published), then the rest. -M: the device's own mirror list (its
# pacman-mirrorlist's), not this PC's.
if [ "$TARGET" = thor ]; then
    pacstrap -C "$WORK/pacman.conf" -K -M -U "$ROOT" "$FIRMWARE" > "$WORK/pacstrap.log" 2>&1 \
        || { tail -30 "$WORK/pacstrap.log"; exit 1; }
    pacstrap -C "$WORK/pacman.conf" -M "$ROOT" "${PACKAGES[@]}" >> "$WORK/pacstrap.log" 2>&1 \
        || { tail -30 "$WORK/pacstrap.log"; exit 1; }
else
    pacstrap -C "$WORK/pacman.conf" -K -M "$ROOT" "${PACKAGES[@]}" > "$WORK/pacstrap.log" 2>&1 \
        || { tail -30 "$WORK/pacstrap.log"; exit 1; }
fi
# (Install scripts' and hooks' complaints, if any.)
grep -iE "^error|error:|failed" "$WORK/pacstrap.log" | head -20 || true
# A key this PC's pacman writes into the local database that the image's doesn't know: CachyOS's pacman
# records %INSTALLED_DB% (the repository) for the packages named, and Arch's and Arch Linux ARM's pacman
# warn of it at every run until each package is next upgraded.
written=$(grep -lx '%INSTALLED_DB%' "$ROOT"/var/lib/pacman/local/*/desc || true)
if [ -n "$written" ]; then
    say "  %INSTALLED_DB% (this PC's pacman's) taken out of $(wc -l <<< "$written") packages' local entries"
    xargs -d '\n' sed -i '/^%INSTALLED_DB%$/,/^$/d' <<< "$written"
fi
# The repositories' databases pacstrap synced here: the [thor] one is this PC's local repository's,
# newer than the published one, so the device's pacman would keep it and check it against the
# published signature (invalid). The device syncs its own at its first update.
rm -f "$ROOT"/var/lib/pacman/sync/*
# pacstrap's keyring setup leaves a gpg-agent running in the new root, which keeps it mounted.
gpgconf --homedir "$ROOT/etc/pacman.d/gnupg" --kill all 2> /dev/null || true
gpgconf --homedir "$WORK/gnupg" --kill all 2> /dev/null || true
if [ "$TARGET" = thor ]; then
    # The device's pacman: the published repository first, its database signed as well as its packages
    # (ALARM's default takes an unsigned database, which would let an older one be served).
    sed -i "0,/^\[core\]/s||[thor]\nSigLevel = Required\nServer = $SERVER\n\n[core]|" "$ROOT/etc/pacman.conf"
    grep -q '^\[thor\]' "$ROOT/etc/pacman.conf"
else
    # (The test machine's packages are this PC's own, never published: no [thor] there.)
    echo "LABEL=ROCKNIX /boot vfat defaults 0 2" >> "$ROOT/etc/fstab"
fi

say "system setup"
echo thor > "$ROOT/etc/hostname"
[ -e "$ROOT/usr/share/zoneinfo/$ZONE" ] || { echo "no time zone $ZONE"; exit 1; }
ln -sf "/usr/share/zoneinfo/$ZONE" "$ROOT/etc/localtime"
grep -qx "$LOCALE ${LOCALE#*.}" "$ROOT/etc/locale.gen" || echo "$LOCALE ${LOCALE#*.}" >> "$ROOT/etc/locale.gen"
arch-chroot "$ROOT" locale-gen > /dev/null
echo "LANG=$LOCALE" > "$ROOT/etc/locale.conf"
say "  time zone $ZONE, locale $LOCALE"
# The session's user (thor-session's autologin, polkit rules and the rest name it): input reads the
# controller and keys, power writes what ClamShell's settings set; wheel: sudo, with the user's password
# (thor-system's sudoers file). (useradd leaves the account locked: no password.) The services the device
# needs on, sudo and UPower's settings are the packages' (thor-system, thor-session), so that they come
# with `pacman -S thor` on any install. (sshd isn't on: ClamShell's Remote login turns it on, once there
# is a password.)
arch-chroot "$ROOT" useradd -m -G wheel,video,input,audio,power -s /bin/bash "$USER_NAME"
if [ -n "${THOR_BRINGUP:-}" ]; then
    mkdir -p "$ROOT/etc/thor"
    echo "# Bring-up: the session doesn't start at boot (thor-session.sh). Remove to start it." > "$ROOT/etc/thor/no-session"
    say "  bring-up: the session off at boot"
fi
if [ -n "$SSH_KEY" ]; then
    install -d -m 700 "$ROOT/home/$USER_NAME/.ssh"
    install -m 600 "$SSH_KEY" "$ROOT/home/$USER_NAME/.ssh/authorized_keys"
    arch-chroot "$ROOT" chown -R "$USER_NAME:$USER_NAME" "/home/$USER_NAME/.ssh"
    arch-chroot "$ROOT" systemctl enable sshd > /dev/null
    say "  bring-up: sshd on, with $SSH_KEY"
fi
# Each card its own machine ID: an empty /etc/machine-id, which systemd fills at the first boot.
: > "$ROOT/etc/machine-id"

if [ "$TARGET" = thor ]; then
    say "boot: the kernel, our initramfs and command line into both ways (thor-boot, as after updates)"
    arch-chroot "$ROOT" thor-boot
    mkdir -p "$WORK/boot"; mount -o ro "${DEVICE}p1" "$WORK/boot"
    python3 "$ROOT/usr/lib/thor/bootimg.py" info "$WORK/boot/KERNEL"
    ls -l "$WORK/boot"
    umount "$WORK/boot"
else
    say "boot: systemd-boot (the removable path, which UEFI starts without its variables)"
    arch-chroot "$ROOT" bootctl install --esp-path=/boot --no-variables --graceful > /dev/null
    ls -l "$ROOT/boot" "$ROOT/boot/EFI/BOOT"
fi

say "done: $(du -sh "$ROOT" --exclude=proc --exclude=boot 2> /dev/null | cut -f1) on the root partition"
