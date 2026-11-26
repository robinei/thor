#!/bin/bash
# The aarch64 sysroot ClamShell, thor-sensors, turnip-devel, dethrace and lba1-classic are cross-compiled against on this PC (tools/repo/build.sh):
# what linking ClamShell needs (glibc, libgcc, libxkbcommon, libdbus, and for its compositor libseat, libinput,
# libudev and libgbm, their pkg-config files), and what
# compiling C/C++ needs (glibc and kernel headers, json-c, the C++ runtime, Turnip's WSI libraries, SDL 2 for dethrace, SDL 3 and mpg123 for lba1-classic), from Arch Linux ARM's packages,
# installed by this PC's pacman with their signatures checked (tools/image/pacman-conf.sh's config and
# keyring), under fakeroot, without their scripts, into a scratch root; the files linking needs copied
# out of it. Again after Arch Linux ARM's glibc or those libraries move on (an older sysroot still makes
# binaries that run on a newer system).
#
#   sysroot.sh [OUT]     (default ~/.cache/thor-vm/sysroot)
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
CACHE=${XDG_CACHE_HOME:-$HOME/.cache}/thor-vm
OUT=${1:-$CACHE/sysroot}
PACKAGES=(glibc libgcc gcc libxkbcommon dbus systemd-libs linux-api-headers json-c seatd libinput mesa libstdc++ libdrm wayland libx11 libxcb libxshmfence xcb-util-keysyms libxau libxdmcp libffi expat zstd zlib xorgproto xcb-proto wayland-protocols sdl2-compat sdl3 mpg123)
# What linking needs from /usr/lib (links kept as links), besides the libraries' own .so names.
LIBS="crt1.o crti.o crtn.o Scrt1.o ld-linux-aarch64.so.1 libc.so libc.so.6 libc_nonshared.a libm.so libm.so.6
      libmvec.so libmvec.so.1 libdl.so.2 libpthread.so.0 librt.so.1 libutil.so.1 libgcc_s.so libgcc_s.so.1
      libdl.a libpthread.a librt.a libutil.a"
command -v fakeroot > /dev/null || { echo "needs fakeroot (base-devel)"; exit 1; }

# (A short path: gpg's agent socket goes in it.)
work=$(mktemp -d /tmp/thor-sysroot.XXXXXX)
trap 'rm -rf "$work"' EXIT
fakeroot bash "$HERE/../image/pacman-conf.sh" aarch64 "$work/pacman" "$CACHE/pacman-aarch64"
mkdir -p "$work/root/var/lib/pacman"
# (-dd: only these, not what they depend on; --noscriptlet: nothing of theirs run.)
fakeroot pacman --config "$work/pacman/pacman.conf" --root "$work/root" --dbpath "$work/root/var/lib/pacman" \
    --noconfirm --noscriptlet --noprogressbar -Sydd "${PACKAGES[@]}" > "$work/pacman.log" 2>&1 \
    || { tail -20 "$work/pacman.log"; exit 1; }
gpgconf --homedir "$work/pacman/gnupg" --kill all 2> /dev/null || true

lib=$work/root/usr/lib
rm -rf "$OUT"
mkdir -p "$OUT/usr/lib/pkgconfig" "$OUT/usr/lib/gcc"
for name in $LIBS; do
    [ -e "$lib/$name" ] || [ -L "$lib/$name" ] || { echo "missing from Arch Linux ARM's packages: $name"; exit 1; }
    cp -a "$lib/$name" "$OUT/usr/lib/"
done
cp -a "$lib"/libxkbcommon.so* "$lib"/libdbus-1.so* "$lib"/libjson-c.so* "$OUT/usr/lib/"
cp -a "$lib"/libseat.so* "$lib"/libinput.so* "$lib"/libudev.so* "$lib"/libgbm.so* "$OUT/usr/lib/"
# (dbus-1.pc requires libsystemd.pc.)
cp -a "$lib/pkgconfig/dbus-1.pc" "$lib/pkgconfig/xkbcommon.pc" "$lib/pkgconfig/libsystemd.pc" "$lib/pkgconfig/json-c.pc" \
    "$lib/pkgconfig/libseat.pc" "$lib/pkgconfig/libinput.pc" "$lib/pkgconfig/libudev.pc" "$lib/pkgconfig/gbm.pc" \
    "$OUT/usr/lib/pkgconfig/"
# Turnip's native C++ runtime and Wayland/X11 WSI dependencies. Nothing from a host LLVM installation.
for name in libstdc++ libdrm libwayland-client libwayland-server libX11 libX11-xcb libxcb libxcb-dri3 \
    libxcb-present libxcb-randr libxcb-render libxcb-shape libxcb-shm libxcb-sync libxcb-xfixes libxcb-keysyms libxshmfence libXau libXdmcp libffi libexpat libzstd libz; do
    cp -a "$lib"/"$name".so* "$OUT/usr/lib/"
done
for name in libdrm wayland-client wayland-server x11 x11-xcb xcb xcb-dri3 xcb-present xcb-randr \
    xcb-render xcb-shape xcb-shm xcb-sync xcb-xfixes xcb-keysyms xshmfence xau xdmcp libffi expat libzstd zlib; do
    cp -a "$lib/pkgconfig/$name.pc" "$OUT/usr/lib/pkgconfig/"
done
# dethrace's SDL 2 (sdl2-compat, which loads SDL 3 when it runs): its library, pkg-config file and CMake
# package. (OpenGL needs nothing here: dethrace loads it through SDL.)
cp -a "$lib"/libSDL2*.so* "$lib/libSDL2main.a" "$lib/libSDL2_test.a" "$OUT/usr/lib/"
cp -a "$lib/pkgconfig/sdl2.pc" "$lib/pkgconfig/sdl2-compat.pc" "$OUT/usr/lib/pkgconfig/"
mkdir -p "$OUT/usr/lib/cmake"
cp -a "$lib/cmake/SDL2" "$OUT/usr/lib/cmake/"
# lba1-classic's SDL 3 and mpg123 (for the Steam release's music): their libraries and pkg-config files.
cp -a "$lib"/libSDL3.so* "$lib"/libmpg123.so* "$OUT/usr/lib/"
cp -a "$lib/pkgconfig/sdl3.pc" "$lib/pkgconfig/libmpg123.pc" "$OUT/usr/lib/pkgconfig/"
# Architecture-independent protocol metadata is needed by the target pkg-config too.
mkdir -p "$OUT/usr/share/pkgconfig"
cp -a "$work/root/usr/share/pkgconfig/." "$OUT/usr/share/pkgconfig/"
cp -a "$work/root/usr/share/wayland-protocols" "$OUT/usr/share/"
# The headers (glibc's, the kernel's, json-c's, the rest's), for C.
cp -a "$work/root/usr/include" "$OUT/usr/"
# Only the compiler's runtime from gcc's folder: not its plugins and headers.
cp -a "$lib/gcc/aarch64-unknown-linux-gnu" "$OUT/usr/lib/gcc/"
find "$OUT/usr/lib/gcc" -mindepth 3 -maxdepth 3 ! -name 'crt*.o' ! -name 'libgcc*.a' -exec rm -rf {} +
echo "sysroot: $OUT ($(du -sh "$OUT" | cut -f1)), from: $(pacman --config "$work/pacman/pacman.conf" --root "$work/root" --dbpath "$work/root/var/lib/pacman" -Q "${PACKAGES[@]}" | tr '\n' ' ')"
