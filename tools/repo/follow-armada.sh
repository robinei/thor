#!/bin/bash
# Points linux-thor at another Armada commit (default: their main's latest): packages/linux-thor/PKGBUILD's
# _armada, _armada_time, _armada_kver (their packages/kernel/BASE.env's Linux) and Armada's checksum,
# pkgrel back to 1. Our Linux, _kver, stays: moving it is done by hand. Prints where to read what changed
# in their packages/kernel, and those of their patches we replace with a rebased copy (rebased-*) or
# leave out (_armada_dropped) that changed there: to rebase or check again. Then: commit,
# tools/repo/build.sh linux-thor, try it on the device, publish.
#
#   follow-armada.sh [COMMIT]
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
PKGBUILD=$HERE/../../packages/linux-thor/PKGBUILD
REF=${1:-main}
old=$(sed -n 's/^_armada=//p' "$PKGBUILD")
commit=$(curl -fsSL "https://api.github.com/repos/armada-os/armada/commits/$REF" | python3 -c 'import json, sys; print(json.load(sys.stdin)["sha"])')
[ "$commit" != "$old" ] || { echo "already at $commit"; exit 0; }
time=$(curl -fsSL "https://api.github.com/repos/armada-os/armada/commits/$commit" \
    | python3 -c 'import json, sys, datetime; d = json.load(sys.stdin)["commit"]["committer"]["date"]; print(datetime.datetime.fromisoformat(d.replace("Z", "+00:00")).strftime("%Y%m%d%H%M"))')
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL -o "$work/armada.tar.gz" "https://github.com/armada-os/armada/archive/$commit.tar.gz"
armada_sum=$(sha256sum "$work/armada.tar.gz" | cut -d' ' -f1)
armada_kver=$(tar -xOzf "$work/armada.tar.gz" "armada-$commit/packages/kernel/BASE.env" | sed -n 's/^VERSION=//p')
kver=$(sed -n 's/^_kver=//p' "$PKGBUILD")
# (The PKGBUILD's sources, in order, by their names: which checksum is which.)
sources=$(bash -c 'source "$1"; for s in "${source[@]}"; do echo "${s%%::*}"; done' _ "$PKGBUILD" | sed 's|.*/||')
python3 - "$PKGBUILD" "$commit" "$time" "$armada_kver" "$armada_sum" "$sources" <<'EOF'
import re, sys
path, commit, time, armada_kver, armada_sum, sources = sys.argv[1:]
names = sources.split()
s = open(path).read()
s = re.sub(r"^_armada=.*$", f"_armada={commit}", s, flags=re.M)
s = re.sub(r"^_armada_time=.*$", f"_armada_time={time}", s, flags=re.M)
s = re.sub(r"^_armada_kver=.*$", f"_armada_kver={armada_kver}", s, flags=re.M)
s = re.sub(r"^pkgrel=.*$", "pkgrel=1", s, flags=re.M)
# The checksum of Armada's archive, at its source's place.
m = re.search(r"sha256sums=\(([^)]*)\)", s)
sums = m.group(1).split()
assert len(sums) == len(names), (names, sums)
for i, name in enumerate(names):
    if re.fullmatch(r"armada-[0-9a-f]{40}\.tar\.gz", name):
        sums[i] = armada_sum
s = s[:m.start(1)] + ("\n" + " " * 12).join(sums) + s[m.end(1):]
open(path, "w").write(s)
EOF
echo "linux-thor: Armada $commit ($time), their Linux $armada_kver, ours $kver"
[ "$armada_kver" != "$kver" ] || echo "Armada is on our Linux: their series may apply as it is, without the rebased-* copies and _armada_dropped"
echo "What changed in their kernel: https://github.com/armada-os/armada/compare/$old...$commit (packages/kernel)"
# Our rebased copies and dropped patches whose original changed between the two commits.
changed=$(curl -fsSL "https://api.github.com/repos/armada-os/armada/compare/$old...$commit?per_page=100" \
    | python3 -c 'import json, sys; [print(f["filename"].split("/")[-1]) for f in json.load(sys.stdin)["files"] if f["filename"].startswith("packages/kernel/")]')
ours=$( { echo "$sources" | sed -n 's/^rebased-//p'; bash -c 'source "$1"; printf "%s\n" "${_armada_dropped[@]}"' _ "$PKGBUILD"; } )
again=$(grep -xFf <(echo "$ours") <<< "$changed" || true)
[ -z "$again" ] || { echo "Changed at Armada, to look at again (rebased-* or _armada_dropped):"; echo "$again"; }
