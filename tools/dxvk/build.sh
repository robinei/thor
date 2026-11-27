#!/bin/sh
# Builds DXVK v3.2's 32-bit d3d9.dll on the desktop, rootless in a podman archlinux container (mingw-w64-gcc,
# meson, ninja, glslang). See README.md. Variants:
#   control           plain v3.2
#   patched           v3.2 + 0001-d3d9-async-readback-and-wait-log.patch (DXVK_GPD_ASYNC_READBACK=1)
#   patched-gplasync  patched + Ph42oN's dxvk-gplasync-3.1.1-1.patch (the newest; applies to 3.2 with offsets)
# Usage: tools/dxvk/build.sh [variant...]   (default: patched) -> OUT/<variant>/x32/d3d9.dll,
# OUT defaulting to ~/.cache/thor-dxvk; sha256s in OUT/SHA256SUMS.
set -e
here=$(cd "$(dirname "$0")" && pwd)
out=${OUT:-$HOME/.cache/thor-dxvk}
variants=${*:-patched}
mkdir -p "$out/dl"

# The gplasync patch states no licence: downloaded, checked against the copy we built, not kept in the repo.
gpl=dxvk-gplasync-3.1.1-1.patch
gplsum=2542bf4f00091278e6274ecba5017e826a330451af2b0c1a085e0ad70cd40f3d
case " $variants " in
    *" patched-gplasync "*)
        [ -f "$out/dl/$gpl" ] || curl -fsSL -o "$out/dl/$gpl" "https://gitlab.com/Ph42oN/dxvk-gplasync/-/raw/main/patches/$gpl"
        echo "$gplsum  $out/dl/$gpl" | sha256sum -c --quiet || { echo "$gpl: checksum mismatch"; exit 1; } ;;
esac

podman run --rm -v "$here:/patches:ro,Z" -v "$out:/out:Z" docker.io/library/archlinux:latest sh -ec "
    pacman -Syu --noconfirm --needed mingw-w64-gcc meson ninja glslang git patch >/dev/null
    git -c advice.detachedHead=false clone -q --branch v3.2 --depth 1 --recurse-submodules --shallow-submodules \
        https://github.com/doitsujin/dxvk /src
    for v in $variants; do
        rm -rf /b && cp -a /src /b && cd /b
        case \$v in
            control) ;;
            patched) patch -Np1 -s < /patches/0001-d3d9-async-readback-and-wait-log.patch ;;
            patched-gplasync) patch -Np1 -s < /patches/0001-d3d9-async-readback-and-wait-log.patch
                              patch -Np1 -s < /out/dl/$gpl ;;
            *) echo \"unknown variant \$v\"; exit 1 ;;
        esac
        meson setup b32 --cross-file build-win32.txt --buildtype release -Db_ndebug=true >/out/\$v.setup.log
        ninja -C b32 src/d3d9/d3d9.dll >/out/\$v.ninja.log
        i686-w64-mingw32-strip b32/src/d3d9/d3d9.dll
        mkdir -p /out/\$v/x32 && cp b32/src/d3d9/d3d9.dll /out/\$v/x32/d3d9.dll
        cd /
    done"
cd "$out"
for v in $variants; do sha256sum "$v/x32/d3d9.dll"; done | tee SHA256SUMS
