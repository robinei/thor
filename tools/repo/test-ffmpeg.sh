#!/bin/bash
# Checks a built ffmpeg package on the Thor, without installing it: its files unpacked in /var/tmp, its
# ffmpeg run with its own libraries, decoding three short clips (10-bit and 8-bit HEVC, 8-bit H.264;
# made here by this PC's ffmpeg) with the video decoder (v4l2m2m) and in software; every frame's MD5 must
# be the same both ways. Under the device's lock (/var/tmp/thor-device.lock), so as not to meet another
# test on it.
#
#   test-ffmpeg.sh PACKAGE     exit 0 passed, 1 failed, 2 not run (the device unreachable, or its
#                              libraries older than the package's: update it first)
#
# THOR_DEVICE: the device's ssh destination (default thor@thor).
set -euo pipefail
PKG=$1
DEVICE=${THOR_DEVICE:-thor@thor}
CLIPS=${XDG_CACHE_HOME:-$HOME/.cache}/thor-vm/ffmpeg-clips
ssh() { command ssh -o BatchMode=yes -o ConnectTimeout=10 "$DEVICE" "$@"; }
ssh true 2> /dev/null || { echo "test-ffmpeg: $DEVICE unreachable: not tested"; exit 2; }

mkdir -p "$CLIPS"
clip() {  # NAME ENCODER PIXFMT
    [ -s "$CLIPS/$1.mkv" ] || ffmpeg -hide_banner -loglevel error -y -f lavfi -i testsrc2=size=1920x1080:rate=30 -t 2 \
        -c:v "$2" -pix_fmt "$3" "$CLIPS/$1.mkv"
}
clip hevc-10bit libx265 yuv420p10le
clip hevc-8bit libx265 yuv420p
clip h264-8bit libx264 yuv420p

dir=/var/tmp/thor-ffmpeg-test.$$
ssh "mkdir -p $dir/root"
scp -q -o BatchMode=yes "$PKG" "$CLIPS"/*.mkv "$DEVICE:$dir/"
set +e
ssh "flock /var/tmp/thor-device.lock bash -s" <<EOF
set -u
cd $dir
bsdtar -xf "$(basename "$PKG")" -C root usr
export LD_LIBRARY_PATH=\$PWD/root/usr/lib
missing=\$(ldd root/usr/bin/ffmpeg | grep 'not found')
[ -z "\$missing" ] || { echo "test-ffmpeg: the device lacks libraries the package links (update it first):"; echo "\$missing"; rm -rf $dir; exit 2; }
failed=0
run() {  # CLIP DECODER PIXFMT
    root/usr/bin/ffmpeg -hide_banner -nostdin -loglevel error -c:v \$2 -i \$1.mkv -pix_fmt \$3 -f framemd5 \$1.hw 2> \$1.err \
        && root/usr/bin/ffmpeg -hide_banner -nostdin -loglevel error -i \$1.mkv -pix_fmt \$3 -f framemd5 \$1.sw 2>> \$1.err \
        || { echo "test-ffmpeg: \$1: decoding failed:"; head -3 \$1.err; failed=1; return; }
    local hw sw
    hw=\$(grep -v '^#' \$1.hw | cut -d, -f6) sw=\$(grep -v '^#' \$1.sw | cut -d, -f6)
    if [ -n "\$hw" ] && [ "\$hw" = "\$sw" ]; then
        echo "test-ffmpeg: \$1: \$(echo "\$hw" | wc -l) frames from \$2 the same as software's"
    else
        echo "test-ffmpeg: \$1: \$2 gave \$(echo "\$hw" | grep -c .) frames, software \$(echo "\$sw" | grep -c .), not the same"
        failed=1
    fi
}
run hevc-10bit hevc_v4l2m2m p010le
run hevc-8bit hevc_v4l2m2m nv12
run h264-8bit h264_v4l2m2m nv12
rm -rf $dir
exit \$failed
EOF
status=$?
set -e
[ $status -le 2 ] || { echo "test-ffmpeg: the test on $DEVICE didn't run (ssh: $status)"; ssh "rm -rf $dir" || true; exit 1; }
exit $status
