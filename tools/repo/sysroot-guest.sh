#!/bin/bash
# The x86 sysroot fex-guest's Mesa (packages/turnip-devel) is built against on this PC (tools/repo/build.sh):
# Arch's x86_64 and multilib packages of the day Valve's guest tree was taken from, so that what is
# built against them needs no newer symbols than the tree has (glibc 2.41, GCC 15.1). From
# archive.archlinux.org, installed by this PC's pacman with their signatures checked against this PC's
# Arch keyring (tools/image/pacman-conf.sh), under fakeroot, without their scripts. The whole root is the
# sysroot; .archive in it names the day. Again when ARCHIVE moves with the deps package's pin. Wayland's
# protocol files (data, not code: Mesa main wants newer ones than that day's) are the aarch64 sysroot's
# (tools/repo/sysroot.sh), those Turnip's own build uses.
#
#   sysroot-guest.sh [OUT]     (default ~/.cache/thor-vm/sysroot-guest)
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
CACHE=${XDG_CACHE_HOME:-$HOME/.cache}/thor-vm
OUT=${1:-$CACHE/sysroot-guest}
# The day whose glibc (2.41+r65) and GCC (15.1.1+r7) are those of Valve's deckard-mesa-linux-deps-x86_64
# 20260820-4.
export ARCHIVE=2025/07/25
# What Mesa's Turnip, freedreno, Zink, EGL, GLX and GBM compile and link against, for x86_64 and i686.
PACKAGES=(glibc lib32-glibc gcc gcc-libs lib32-gcc-libs linux-api-headers
          libdrm lib32-libdrm wayland lib32-wayland libx11 lib32-libx11 libxcb lib32-libxcb libxext lib32-libxext
          libxxf86vm lib32-libxxf86vm libxfixes lib32-libxfixes libxshmfence lib32-libxshmfence libxau lib32-libxau
          libxdmcp lib32-libxdmcp libglvnd lib32-libglvnd expat lib32-expat zstd lib32-zstd zlib lib32-zlib
          libffi lib32-libffi xorgproto xcb-proto)
command -v fakeroot > /dev/null || { echo "needs fakeroot (base-devel)"; exit 1; }
PROTOCOLS=$CACHE/sysroot/usr/share/wayland-protocols
[ -d "$PROTOCOLS" ] || { echo "no $PROTOCOLS: tools/repo/sysroot.sh first"; exit 1; }

# (A short path: gpg's agent socket goes in it.)
work=$(mktemp -d /tmp/thor-sysroot-guest.XXXXXX)
trap 'rm -rf "$work"' EXIT
fakeroot bash "$HERE/../image/pacman-conf.sh" x86_64 "$work/pacman" "$CACHE/pacman-guest"
mkdir -p "$work/root/var/lib/pacman"
# (-dd: only these, not what they depend on; --noscriptlet: nothing of theirs run.)
fakeroot pacman --config "$work/pacman/pacman.conf" --root "$work/root" --dbpath "$work/root/var/lib/pacman" \
    --noconfirm --noscriptlet --noprogressbar -Sydd "${PACKAGES[@]}" > "$work/pacman.log" 2>&1 \
    || { tail -20 "$work/pacman.log"; exit 1; }
gpgconf --homedir "$work/pacman/gnupg" --kill all 2> /dev/null || true
from=$(pacman --config "$work/pacman/pacman.conf" --root "$work/root" --dbpath "$work/root/var/lib/pacman" -Q "${PACKAGES[@]}" | tr '\n' ' ')
rm -rf "$OUT"
mkdir -p "$(dirname "$OUT")"
mv "$work/root" "$OUT"
cp -a "$PROTOCOLS" "$OUT/usr/share/"
cp -a "$CACHE/sysroot/usr/share/pkgconfig/wayland-protocols.pc" "$OUT/usr/share/pkgconfig/"
echo "$ARCHIVE" > "$OUT/.archive"
echo "guest sysroot: $OUT ($(du -sh "$OUT" | cut -f1)), Arch's archive of $ARCHIVE: $from"
