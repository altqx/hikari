#!/usr/bin/env bash
# Needs ffmpeg with libx264, libx265, libvpx-vp9, libsvtav1 and libxvid.
set -euo pipefail
cd "$(dirname "$0")"
make_clip() {
    local out=$1
    shift
    ffmpeg -nostdin -v error -y -f lavfi -i "testsrc2=size=320x180:rate=24:duration=2" -an -fflags +bitexact -flags:v +bitexact "$@" "$out"
}
x264=(-c:v libx264 -preset slow -crf 38 -g 24 -bf 3 -pix_fmt yuv420p)
make_clip h264-open-gop.mkv "${x264[@]}" -x264-params "open-gop=1:b-pyramid=normal:keyint=16:min-keyint=16:scenecut=0"
make_clip h264-edit-list.mp4 "${x264[@]}" -movflags +faststart
make_clip h264.ts "${x264[@]}" -output_ts_offset 95.4
make_clip h264-late-start.mkv "${x264[@]}" -output_ts_offset 7.3
make_clip h264-variable-rate.mkv "${x264[@]}" -vf "select='not(between(mod(n,11),3,5))'" -fps_mode vfr
make_clip hevc-8bit.mkv -c:v libx265 -preset slow -crf 38 -pix_fmt yuv420p -x265-params "log-level=error:keyint=16:min-keyint=16:open-gop=1:bframes=4"
make_clip hevc-10bit.mkv -c:v libx265 -preset slow -crf 38 -pix_fmt yuv420p10le -x265-params "log-level=error:keyint=16:min-keyint=16:open-gop=1:bframes=4"
make_clip vp9.webm -c:v libvpx-vp9 -crf 50 -b:v 0 -g 16 -auto-alt-ref 1 -lag-in-frames 16
make_clip av1.mkv -c:v libsvtav1 -crf 55 -g 16 -preset 6 -svtav1-params "film-grain=0"
make_clip mpeg4-simple.mkv -c:v mpeg4 -bf 0 -g 24 -q:v 8 -pix_fmt yuv420p
make_clip mpeg4-bframes.mkv -c:v mpeg4 -bf 2 -g 24 -q:v 8 -pix_fmt yuv420p
make_clip mpeg4-qpel.mkv -c:v mpeg4 -flags:v +bitexact+qpel -bf 2 -g 24 -q:v 8 -pix_fmt yuv420p
make_clip mpeg4-data-partitioned.mkv -c:v mpeg4 -data_partitioning 1 -bf 0 -g 24 -q:v 8 -pix_fmt yuv420p
make_clip mpeg4-gmc.mkv -c:v libxvid -gmc 1 -bf 2 -g 24 -q:v 8 -pix_fmt yuv420p
python3 - <<'PY'
data = bytearray(open("h264-open-gop.mkv", "rb").read())
middle = len(data) // 2
for i in range(middle, middle + 400, 7):
    data[i] ^= 0x5A
open("h264-damaged.mkv", "wb").write(data)
PY
