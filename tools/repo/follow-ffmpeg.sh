#!/bin/bash
# Follows Arch Linux ARM's ffmpeg (packages/ffmpeg: theirs with our patch). When the repository here
# (~/.cache/thor-vm/repo) lacks ours of their current release: their PKGBUILD and its files, from the
# commit of their PKGBUILDs repository that has that release, into packages/ffmpeg (PKGBUILD.alarm,
# replacing the last ones), committed on the branch follow-ffmpeg (a worktree of its own,
# ~/.cache/thor-vm/follow-ffmpeg, from master; the commit passes the pre-commit hook); built
# (build.sh ffmpeg: signed and indexed); checked on the Thor (test-ffmpeg.sh; not run, said, when the
# device is unreachable). If a step fails (their files, our patch no longer applying, the build, the
# check), ours is taken out of the repository here (repo.sh remove), so that the next publish leaves
# devices on theirs; a release of theirs that failed is not tried again without --force. Once built
# and checked on the Thor, it is published (repo.sh publish --only ffmpeg), but only when ffmpeg is all
# that differs between the repository here and the release: otherwise (builds here nobody has
# published yet), and when the Thor was unreachable, publishing waits for you; a later run tries again.
# Nothing is merged: merge follow-ffmpeg into master. Each outcome is said on the desktop (notify-send)
# and in ~/.cache/thor-vm/follow-ffmpeg.log.
#
#   follow-ffmpeg.sh [--force]
#   follow-ffmpeg.sh --timer     runs it every 6 hours: a systemd user timer (thor-follow-ffmpeg.timer)
#                                installed and started, with this checkout's path
#
# THOR_FOLLOW_BASE: the branch followed from (default master).
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
CHECKOUT=$(cd "$HERE/../.." && pwd)
CACHE=${XDG_CACHE_HOME:-$HOME/.cache}/thor-vm
LOG=$CACHE/follow-ffmpeg.log
WT=$CACHE/follow-ffmpeg
BASE=${THOR_FOLLOW_BASE:-master}
BRANCH=follow-ffmpeg
ALARM=archlinuxarm/PKGBUILDs
DIR=extra/ffmpeg
# (The pre-commit hook's tests need it.)
export RUST_MIN_STACK=${RUST_MIN_STACK:-16777216}

if [ "${1:-}" = --timer ]; then
    units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
    mkdir -p "$units"
    cat > "$units/thor-follow-ffmpeg.service" <<EOF
[Unit]
Description=Follow Arch Linux ARM's ffmpeg with the Thor's patch ($CHECKOUT/tools/repo/follow-ffmpeg.sh)

[Service]
Type=oneshot
Nice=10
ExecStart=$CHECKOUT/tools/repo/follow-ffmpeg.sh
EOF
    cat > "$units/thor-follow-ffmpeg.timer" <<EOF
[Unit]
Description=Follow Arch Linux ARM's ffmpeg every 6 hours

[Timer]
OnCalendar=00/6:00
RandomizedDelaySec=30min
Persistent=true

[Install]
WantedBy=timers.target
EOF
    systemctl --user daemon-reload
    systemctl --user enable --now thor-follow-ffmpeg.timer
    exit 0
fi

mkdir -p "$CACHE"
say() { echo "$*"; echo "$(date --iso-8601=seconds) $*" >> "$LOG"; }
notify() {
    say "$1"
    ! command -v notify-send > /dev/null || notify-send -a thor ffmpeg "$1" 2> /dev/null || true
}
fail() {
    notify "ffmpeg of Arch Linux ARM's $theirs: $1. Ours taken out of the repository: the next publish leaves devices on theirs ($LOG)"
    "$HERE/repo.sh" remove ffmpeg >> "$LOG" 2>&1 || say "repo.sh remove ffmpeg failed"
    echo "$theirs" > "$CACHE/follow-ffmpeg.failed"
    exit 1
}

# (Unreadable: nothing changed here; tried again next time.)
theirs=$("$HERE/repo.sh" theirs ffmpeg) && [ -n "$theirs" ] || { say "Arch Linux ARM's ffmpeg: their repository unreadable"; exit 1; }
ours=$theirs.1
# Ours of VERSION, checked on the Thor, published when ffmpeg is all that differs from the release.
# (follow-ffmpeg.published: the last outcome, VERSION and exit status, then what was said, so that
# each is said on the desktop once.)
publish() {  # VERSION
    local out status=0 said record=$CACHE/follow-ffmpeg.published
    out=$("$HERE/repo.sh" publish --only ffmpeg 2>&1) || status=$?
    echo "$out" >> "$LOG"
    case $status in
        0) said="ffmpeg $1 published" ;;
        3) said="ffmpeg $1 is ready; publishing it waits for you (tools/repo/repo.sh publish): $(grep '^not published' <<< "$out")" ;;
        *) said="ffmpeg $1: publishing failed ($LOG)" ;;
    esac
    if [ "$(sed -n 2p "$record" 2> /dev/null)" != "$said" ]; then notify "$said"; else say "$said"; fi
    printf '%s %s\n%s\n' "$1" "$status" "$said" > "$record"
}

package() { ls "$CACHE"/repo/thor/ffmpeg-"${ours//:/_}"-*.pkg.tar.zst; }

built=$("$HERE/repo.sh" version ffmpeg)
if [ "$built" = "$ours" ]; then
    echo "ffmpeg: $built, of Arch Linux ARM's current $theirs"
    # Built by an earlier run of this (follow-ffmpeg.built: VERSION and whether the Thor checked it) and
    # not published then: checked on the Thor if that run couldn't, then published if it can be.
    { read -r version checked < "$CACHE/follow-ffmpeg.built"; } 2> /dev/null || exit 0
    [ "$version" = "$ours" ] && [ "$(head -1 "$CACHE/follow-ffmpeg.published" 2> /dev/null)" != "$ours 0" ] || exit 0
    if [ "$checked" != yes ]; then
        status=0
        "$HERE/test-ffmpeg.sh" "$(package)" >> "$LOG" 2>&1 || status=$?
        [ "$status" != 2 ] || exit 0
        [ "$status" = 0 ] || fail "the check on the Thor failed ($LOG)"
        say "ffmpeg $ours checked on the Thor"
        echo "$ours yes" > "$CACHE/follow-ffmpeg.built"
    fi
    publish "$ours"
    exit 0
fi
if [ "${1:-}" != --force ] && [ "$(cat "$CACHE/follow-ffmpeg.failed" 2> /dev/null)" = "$theirs" ]; then
    echo "ffmpeg: following Arch Linux ARM's $theirs failed before ($LOG): --force to try again"
    exit 1
fi
say "ffmpeg: following Arch Linux ARM's $theirs (the repository has ${built:-none})"

# The worktree, at the base.
if [ -e "$WT/.git" ]; then
    git -C "$WT" reset -q --hard
    git -C "$WT" clean -qfd
    git -C "$WT" checkout -q -B "$BRANCH" "$BASE"
else
    git -C "$CHECKOUT" worktree add -q -B "$BRANCH" "$WT" "$BASE"
fi
pkg=$WT/packages/ffmpeg
[ -f "$pkg/PKGBUILD.alarm" ] || fail "$BASE has no packages/ffmpeg"

# Their files: from the latest of their commits to extra/ffmpeg whose PKGBUILD is that release (their
# repository's package can be behind their PKGBUILD).
api() { curl -fsSL "https://api.github.com/repos/$ALARM/$1"; }
version() {  # PKGBUILD: epoch:pkgver-pkgrel, read, not run
    sed -n 's/^\(epoch\|pkgver\|pkgrel\)=\([^ #]*\).*/\1 \2/p' "$1" | awk '{ v[$1] = $2 } END { printf "%s%s-%s\n", (v["epoch"] ? v["epoch"] ":" : ""), v["pkgver"], v["pkgrel"] }'
}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
commits=$(api "commits?path=$DIR&per_page=10" | python3 -c 'import json, sys; print("\n".join(c["sha"] for c in json.load(sys.stdin)))') \
    || fail "their PKGBUILDs repository unreadable"
commit=
for c in $commits; do
    curl -fsSL -o "$work/PKGBUILD" "https://raw.githubusercontent.com/$ALARM/$c/$DIR/PKGBUILD" || continue
    [ "$(version "$work/PKGBUILD")" != "$theirs" ] || { commit=$c; break; }
done
[ -n "$commit" ] || fail "no commit of theirs to $DIR has that release"
# (Every file of theirs but their repository's own metadata and licence files; keys/pgp too.)
files() {  # PATH: its files' names, recursing into keys
    api "contents/$1?ref=$commit" | python3 -c '
import json, sys
skip = {".SRCINFO", ".nvchecker.toml", "LICENSE", "REUSE.toml"}
for e in json.load(sys.stdin):
    if e["type"] == "file" and e["name"] not in skip: print("f", e["path"])
    elif e["type"] == "dir" and e["name"] in ("keys", "pgp"): print("d", e["path"])'
}
fetch() {  # PATH
    local kind path
    files "$1" | while read -r kind path; do
        if [ "$kind" = d ]; then fetch "$path"; continue; fi
        local to=$work/new/${path#"$DIR"/}
        mkdir -p "$(dirname "$to")"
        curl -fsSL -o "$to" "https://raw.githubusercontent.com/$ALARM/$commit/$path"
    done
}
mkdir -p "$work/new"
fetch "$DIR" || fail "their files unreadable"
[ -f "$work/new/PKGBUILD" ] || fail "their files unreadable"
mv "$work/new/PKGBUILD" "$work/new/PKGBUILD.alarm"
# Ours (PKGBUILD, the patch) stay; theirs are replaced.
find "$pkg" -mindepth 1 ! -name PKGBUILD ! -name v4l2m2m-p010.patch -delete
cp -r "$work/new/." "$pkg/"
if [ -n "$(git -C "$WT" status --porcelain packages/ffmpeg)" ]; then
    git -C "$WT" add -A packages/ffmpeg
    git -C "$WT" commit -q -m "ffmpeg: follow Arch Linux ARM's $theirs" \
        -m "Their PKGBUILD and files at archlinuxarm/PKGBUILDs $commit." >> "$LOG" 2>&1 \
        || fail "the commit failed (the pre-commit hook: $LOG)"
fi

say "ffmpeg: building $ours"
"$WT/tools/repo/build.sh" ffmpeg >> "$LOG" 2>&1 || fail "the build failed (our patch not applying, or their build: $LOG)"
status=0
"$HERE/test-ffmpeg.sh" "$(package)" >> "$LOG" 2>&1 || status=$?
case $status in
    0) tested="checked on the Thor" ;;
    2) tested="not checked on the Thor yet, so not published ($(grep '^test-ffmpeg:' "$LOG" | tail -1))" ;;
    *) fail "the check on the Thor failed ($LOG)" ;;
esac
rm -f "$CACHE/follow-ffmpeg.failed"
notify "ffmpeg $ours built and indexed, $tested; merge $BRANCH into master"
# (Not checked: the next run checks it, then publishes.)
if [ "$status" = 0 ]; then echo "$ours yes" > "$CACHE/follow-ffmpeg.built"; else echo "$ours no" > "$CACHE/follow-ffmpeg.built"; fi
[ "$status" != 0 ] || publish "$ours"
