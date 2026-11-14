#!/bin/bash
# Builds a package natively for aarch64 on this PC, in a root of Arch Linux ARM run through qemu-user's
# binfmt (its F flag: the interpreter needs no copy in the root): for a PKGBUILD of Arch Linux ARM's that
# we rebuild with a patch (packages/ffmpeg), so that it is built as they build it, with their compiler,
# their makepkg.conf and their current libraries, and needs no cross-compiling. The root
# (~/.cache/thor-vm/native) is installed by this PC's pacman under fakeroot without install scripts
# (tools/image/pacman-conf.sh's config and keyring, signatures checked), and before each build brought
# up to date with Arch Linux ARM, with base-devel and the PKGBUILD's dependencies. makepkg runs in it under
# bubblewrap as this user: no root, no mounts on this PC. Run by build.sh.
#
#   native.sh DIR OUT BUILDDIR     DIR: the package's folder; OUT: where its packages go
#
# From the environment, as build.sh's makepkg has them: SRCDEST (downloads), GNUPGHOME (the package's
# keys), SOURCE_DATE_EPOCH.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
CACHE=${XDG_CACHE_HOME:-$HOME/.cache}/thor-vm
ROOT=$CACHE/native
DIR=$(cd "$1" && pwd) OUT=$2 BUILD=$3
mkdir -p "$ROOT/var/lib/pacman" "$OUT" "$BUILD" "$SRCDEST"
exec 9> "$CACHE/native.lock"
flock 9

# What the PKGBUILD needs, besides base-devel.
read -ra deps < <(cd "$DIR" && bash -c 'source ./PKGBUILD && echo "${depends[@]}" "${makedepends[@]}" "${checkdepends[@]}"')
# (A short path: gpg's agent socket goes in it.)
conf=$(mktemp -d /tmp/thor-native.XXXXXX)
trap 'gpgconf --homedir "$conf/gnupg" --kill all 2> /dev/null || true; rm -rf "$conf"' EXIT
fakeroot bash "$HERE/../image/pacman-conf.sh" aarch64 "$conf" "$CACHE/pacman-aarch64"
echo "native root: updating $ROOT"
fakeroot pacman --config "$conf/pacman.conf" --root "$ROOT" --dbpath "$ROOT/var/lib/pacman" \
    --noconfirm --noscriptlet --noprogressbar -Syu --needed base-devel "${deps[@]}" > "$conf/pacman.log" 2>&1 \
    || { tail -20 "$conf/pacman.log"; exit 1; }
# (pacman's hooks can't run under fakeroot, and none is needed to build.)

# The build: this PC's DNS and certificates (for the downloads), its passwd (this user's name), the
# package's folder, the outputs and downloads bound in; PATH as the root's profile has it (perl's pod2man
# makes the manuals). (--nodeps: the dependencies were installed just now, by this PC's pacman, whose
# database the root's older one reads with warnings. Packages as ours are, zstd: theirs are xz.)
bwrap --bind "$ROOT" / --dev /dev --proc /proc --tmpfs /tmp \
    --ro-bind /etc/resolv.conf /etc/resolv.conf --ro-bind /etc/ssl /etc/ssl --ro-bind /etc/ca-certificates /etc/ca-certificates \
    --ro-bind /etc/passwd /etc/passwd --ro-bind /etc/group /etc/group \
    --bind "$DIR" /startdir --bind "$OUT" /out --bind "$SRCDEST" /sources --bind "$BUILD" /build --bind "$GNUPGHOME" /gnupg \
    --chdir /startdir --clearenv --setenv PATH /usr/bin:/usr/bin/site_perl:/usr/bin/vendor_perl:/usr/bin/core_perl \
    --setenv HOME /tmp --setenv LANG C.UTF-8 \
    --setenv GNUPGHOME /gnupg --setenv SOURCE_DATE_EPOCH "$SOURCE_DATE_EPOCH" --setenv MAKEFLAGS "-j$(nproc)" \
    --setenv PKGEXT .pkg.tar.zst --setenv PKGDEST /out --setenv SRCPKGDEST /out --setenv SRCDEST /sources --setenv BUILDDIR /build \
    -- makepkg --nodeps --noconfirm --noprogressbar -f
