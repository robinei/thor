#!/bin/bash
# The Thor's package repository on this computer (~/.cache/thor-vm/repo), and its publishing as the
# GitHub release "packages" of robinei/thor, where devices' pacman reads it:
#
#   [thor]
#   Server = https://github.com/robinei/thor/releases/download/packages
#
#   repo.sh index     the packages built (built/, from tools/repo/build.sh) signed and added to the
#                     repository (thor/: thor.db, the packages, their signatures; older versions
#                     removed); thor-firmware, if one was built, into local/ instead: never published
#                     (AYN's and Qualcomm's firmware)
#   repo.sh publish   thor/ uploaded to the release (made if missing): the packages it lacks, then the
#                     database; the files of the version before them deleted (one publish late). First,
#                     a package of ours that stands in for one of Arch Linux ARM's (ffmpeg) and is older
#                     than theirs is removed, so that devices take theirs
#   repo.sh publish --only NAME   NAME's files and the database only, and only when NAME is all that
#                     differs between the repository here and the release's database (the rest here may
#                     be builds nobody has published yet, which never go out this way); refused (exit 3),
#                     saying what else differs, otherwise. Nothing deleted from the release
#   repo.sh remove NAME...   those packages taken out of the repository
#   repo.sh version NAME     NAME's version in the repository (nothing if it isn't there)
#   repo.sh theirs NAME      Arch Linux ARM's version of NAME (core, extra, alarm: the first that has it)
#
# Signing: the key in ~/.config/thor-repo/gnupg (made for this, without a passphrase; its public half is
# thor-keyring's), when it is there; without it (a checkout elsewhere) the repository is indexed unsigned,
# which builds images (they take their own [thor] as it is) but can't be published. Publishing: GitHub's
# command line (gh), logged in.
set -euo pipefail
# (THOR_REPO_DIR: another, as the test machine's, ~/.cache/thor-vm/repo-x86_64, never published.)
REPO=${THOR_REPO_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/thor-vm/repo}
export GNUPGHOME=${THOR_GNUPGHOME:-$HOME/.config/thor-repo/gnupg}
KEY=6C4C5B7FB11D609B739FDAC30BB252FF8CA9B43F
GITHUB=robinei/thor
RELEASE=packages
# Our packages, by their folders here.
PACKAGES=$(cd "$(dirname "$0")/../../packages" && pwd)
# (THOR_ALARM_MIRROR: another, as the tests' file:// one.)
ALARM_MIRROR=${THOR_ALARM_MIRROR:-http://mirror.archlinuxarm.org/aarch64}

# The signing key is here.
signing() { gpg --list-secret-keys "$KEY" > /dev/null 2>&1; }

index() {
    mkdir -p "$REPO/built" "$REPO/thor" "$REPO/local"
    shopt -s nullglob
    local new=()
    # The corresponding source (NAME-VERSION-REL.src.tar.gz: a package's source package, linux-thor's and
    # thor-sensors'), beside its package: the older ones go with the packages they were the source of.
    # (A version with an epoch, 2:9.0.2, puts a colon in the file's name, which GitHub renames in a release
    # asset's name: an underscore instead. pacman downloads the name the database gives.)
    local f
    for f in "$REPO"/built/*:*; do mv "$f" "${f%/*}/$(basename "$f" | tr : _)"; done
    for src in "$REPO"/built/*.src.tar.gz; do
        local of
        of=$(basename "$src" | sed -E 's/-[^-]+-[^-]+\.src\.tar\.gz$//')
        rm -f "$REPO"/thor/"$of"-[0-9]*.src.tar.gz "$REPO"/thor/linux-thor-*.source.tar
        mv "$src" "$REPO/thor/"
        echo "source: $(basename "$src")"
    done
    for pkg in "$REPO"/built/*.pkg.tar.*; do
        case $pkg in *.sig) continue ;; esac
        local name
        name=$(basename "$pkg")
        if [[ $name == thor-firmware-* ]]; then
            rm -f "$REPO"/local/thor-firmware-*
            mv "$pkg" "$REPO/local/"
            echo "local: $name"
            continue
        fi
        mv "$pkg" "$REPO/thor/"
        rm -f "$REPO/thor/$name.sig"
        ! signing || gpg --batch --yes --quiet --detach-sign --no-armor -u "$KEY" "$REPO/thor/$name"
        new+=("$REPO/thor/$name")
    done
    [ ${#new[@]} -gt 0 ] || { echo "nothing new in $REPO/built"; return 0; }
    # (-R: the versions they replace removed; -s/-k: the database signed too.)
    local sign=()
    ! signing || sign=(-s -k "$KEY")
    repo-add -q -R "${sign[@]}" "$REPO/thor/thor.db.tar.zst" "${new[@]}"
    databases
    echo "indexed: ${new[*]##*/}"
}

# (GitHub serves no links: the names pacman asks for, as files.)
databases() {
    rm -f "$REPO"/thor/*.old "$REPO"/thor/*.old.sig
    local f
    for f in thor.db thor.files; do
        cp --remove-destination "$(readlink -f "$REPO/thor/$f.tar.zst")" "$REPO/thor/$f"
        rm -f "$REPO/thor/$f.sig"
        ! signing || cp --remove-destination "$(readlink -f "$REPO/thor/$f.tar.zst.sig")" "$REPO/thor/$f.sig"
    done
}

remove() {
    [ -f "$REPO/thor/thor.db" ] || { echo "no repository yet"; return 0; }
    local name sign=()
    ! signing || sign=(-s -k "$KEY")
    for name in "$@"; do
        [ -n "$(version "$name")" ] || continue
        repo-remove -q "${sign[@]}" "$REPO/thor/thor.db.tar.zst" "$name"
        rm -f "$REPO"/thor/"$name"-[0-9]*-[0-9]*-*.pkg.tar.* "$REPO"/thor/"$name"-[0-9]*-[0-9]*.src.tar.gz
        echo "removed: $name"
    done
    databases
}

# NAME's version in thor.db (empty if it isn't there).
version() {
    bsdtar -xOf "$REPO/thor/thor.db" '*/desc' 2> /dev/null | awk -v name="$1" '
        /^%.*%$/ { section = $0; next }
        /^$/ { next }
        section == "%NAME%" { found = ($0 == name) }
        section == "%VERSION%" && found { print; exit }'
}

theirs() {
    local r db
    db=$(mktemp)
    for r in core extra alarm; do
        curl -fsSL -o "$db" "$ALARM_MIRROR/$r/$r.db" || { rm -f "$db"; echo "can't read Arch Linux ARM's $r repository" >&2; return 1; }
        local v
        v=$(bsdtar -tf "$db" | sed -n "s|^$1-\([^-]*-[^-/]*\)/\$|\1|p" | head -1)
        [ -z "$v" ] || { rm -f "$db"; echo "$v"; return 0; }
    done
    rm -f "$db"
}

# Ours that stand in for one of Arch Linux ARM's (the PKGBUILD is theirs: PKGBUILD.alarm beside it) and
# are older than theirs, or theirs can't be read: removed, so that devices take theirs (pacman takes a
# package from the first repository that has it, [thor], whatever its version, and an older one of ours
# would hold back the libraries it links).
stale() {
    local f name ours them
    for f in "$PACKAGES"/*/PKGBUILD.alarm; do
        [ -f "$f" ] || continue
        name=$(cd "$(dirname "$f")" && bash -c 'source ./PKGBUILD && echo "$pkgname"')
        ours=$(version "$name")
        [ -n "$ours" ] || continue
        if ! them=$(theirs "$name"); then
            echo "$name: Arch Linux ARM's version unknown, ours ($ours) taken out"
        elif [ -n "$them" ] && [ "$(vercmp "$ours" "$them")" -ge 0 ]; then
            continue
        else
            echo "$name: ours ($ours) is older than Arch Linux ARM's ($them): taken out, devices take theirs (tools/repo/follow-ffmpeg.sh builds ours of it)"
        fi
        remove "$name"
    done
}

# The packages in a database other than NAME, each with its entry's checksum: NAME VERSION SUM.
entries() {  # DB NAME
    local dir d
    dir=$(mktemp -d)
    bsdtar -xf "$1" -C "$dir" || { rm -rf "$dir"; return 1; }
    for d in "$dir"/*/; do
        local name version
        name=$(sed -n '/^%NAME%$/{n;p;q}' "$d/desc")
        version=$(sed -n '/^%VERSION%$/{n;p;q}' "$d/desc")
        [ "$name" = "$2" ] || echo "$name $version $(cat "$d"/* | sha256sum | cut -d' ' -f1)"
    done | LC_ALL=C sort
    rm -rf "$dir"
}

# What differs, NAME aside, between the release's database and this one: "name: released -> here".
others() {  # NAME
    local released
    released=$(mktemp -d)
    gh release download "$RELEASE" -R "$GITHUB" -p thor.db -D "$released" > /dev/null 2>&1 \
        || { rm -rf "$released"; return 1; }
    LC_ALL=C join -a1 -a2 -e none -o 0,1.2,2.2,1.3,2.3 <(entries "$released/thor.db" "$1") <(entries thor.db "$1") \
        | awk '$4 != $5 { print $1 ": " $2 " -> " $3 }' | tr '\n' ',' | sed 's/,$//; s/,/, /g'
    rm -rf "$released"
}

publish() {
    local only=
    [ "${1:-}" != --only ] || { only=${2:?repo.sh publish --only NAME}; }
    [ -z "${THOR_REPO_DIR:-}" ] || { echo "only the Thor's repository is published (THOR_REPO_DIR is set)"; exit 1; }
    command -v gh > /dev/null || { echo "needs GitHub's command line: sudo pacman -S github-cli; gh auth login"; exit 1; }
    cd "$REPO/thor"
    [ -f thor.db ] || { echo "no repository yet: repo.sh index"; exit 1; }
    signing && [ -f thor.db.sig ] || { echo "the repository isn't signed (no signing key here): not published"; exit 1; }
    stale
    # A package of ours that another depends on and the repository lacks (a partial build indexed) would
    # leave every device unable to update: refused.
    local lacking
    lacking=$(lacking)
    [ -z "$lacking" ] || { echo "the repository lacks packages of ours that others depend on: $lacking (tools/repo/build.sh them): not published"; exit 1; }
    gh release view "$RELEASE" -R "$GITHUB" > /dev/null 2>&1 \
        || gh release create "$RELEASE" -R "$GITHUB" --title "Packages" --latest=false \
            --notes "The Thor's pacman repository (not a release): [thor] Server = https://github.com/$GITHUB/releases/download/$RELEASE"
    # As Arch's repositories: the packages first, the database last, so that a device syncing meanwhile
    # finds every file the database it gets names (or the old database, whose files are still there).
    # Only what the release lacks, or has at another size, is uploaded: --clobber deletes an asset
    # before uploading it again, so an unchanged package re-sent would be missing meanwhile. (A package's
    # name holds its version; the databases, the same names each time, are sent whenever they differ.)
    # Each signature before its file, the database's last of all.
    local files=() db=() f
    for f in *; do
        [ -L "$f" ] && continue
        case $f in thor.db* | thor.files*) db+=("$f") ;; *) files+=("$f") ;; esac
    done
    if [ -n "$only" ]; then
        local differ
        differ=$(others "$only") || { echo "not published: the release's database unreadable"; exit 3; }
        [ -z "$differ" ] || { echo "not published: besides $only, the repository here differs from the release: $differ"; exit 3; }
        files=()
        for f in "$only"-[0-9]*; do [ -e "$f" ] && files+=("$f"); done
    fi
    local released
    released=$(gh release view "$RELEASE" -R "$GITHUB" --json assets -q '.assets[] | "\(.name) \(.size)"')
    changed() {  # FILE...: those the release lacks or has at another size, each signature first
        local f
        for f in "$@"; do
            grep -qxF "$f $(stat -c %s "$f")" <<< "$released" || echo "$f"
        done | awk '{ print (/\.sig$/ ? 0 : 1), $0 }' | sort -k1,1 -s | cut -d' ' -f2-
    }
    local upload
    mapfile -t upload < <(changed "${files[@]}")
    [ ${#upload[@]} -eq 0 ] || gh release upload "$RELEASE" -R "$GITHUB" --clobber "${upload[@]}"
    # (A signature has the same size whatever it signs, so when the database changed, all of its files
    # are sent, signatures first.)
    mapfile -t upload < <(changed "${db[@]}")
    [ ${#upload[@]} -eq 0 ] || mapfile -t upload < <(printf '%s\n' "${db[@]}" | awk '{ print (/\.sig$/ ? 0 : 1), $0 }' | sort -k1,1 -s | cut -d' ' -f2-)
    for f in "${upload[@]}"; do
        gh release upload "$RELEASE" -R "$GITHUB" --clobber "$f"
    done
    # Older versions deleted one publish late: what the previous database named stays until the next
    # publish, for a device that synced just before this one (recorded in ../published).
    local kept=../published
    if [ -n "$only" ]; then
        # (Nothing deleted: the next whole publish does that, keeping what this one sent.)
        printf '%s\n' "${files[@]}" "${db[@]}" >> "$kept"
        echo "published $only: https://github.com/$GITHUB/releases/tag/$RELEASE"
        return
    fi
    gh release view "$RELEASE" -R "$GITHUB" --json assets -q '.assets[].name' | while read -r asset; do
        [ -e "$asset" ] && [ ! -L "$asset" ] && continue
        grep -qxF "$asset" "$kept" 2> /dev/null && continue
        gh release delete-asset "$RELEASE" "$asset" -R "$GITHUB" -y
    done
    printf '%s\n' "${files[@]}" "${db[@]}" > "$kept"
    echo "published: https://github.com/$GITHUB/releases/tag/$RELEASE"
}

# The packages of ours (those packages/*/PKGBUILD make: a PKGBUILD may make several) that a package in
# thor.db depends on and thor.db lacks.
lacking() {
    local ours
    ours=" $(for f in "$PACKAGES"/*/PKGBUILD; do (cd "$(dirname "$f")" && source ./PKGBUILD && echo "${pkgname[@]}"); done | tr '\n' ' ') "
    bsdtar -xOf thor.db '*/desc' | awk -v ours="$ours" '
        /^%.*%$/ { section = $0; next }
        /^$/ { next }
        section == "%NAME%" { have[$0] = 1 }
        section == "%DEPENDS%" { sub(/[<>=].*/, ""); wanted[$0] = 1 }
        END { for (name in wanted) if (!(name in have) && index(ours, " " name " ")) print name }' | sort | tr '\n' ' ' | sed 's/ $//'
}

case ${1:-} in
    index) index ;;
    publish) shift; publish "$@" ;;
    remove) shift; remove "$@" ;;
    version) version "$2" ;;
    theirs) theirs "$2" ;;
    *) echo "usage: repo.sh index | publish [--only NAME] | remove NAME... | version NAME | theirs NAME"; exit 2 ;;
esac
