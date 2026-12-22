"""Deterministic inputs: a small .ass script, a testsrc2 clip with a sine track, and a WAV."""

from __future__ import annotations

import subprocess
from pathlib import Path

LINES = [
    ("0:00:00.50", "0:00:02.00", "Default", "First line of dialogue"),
    ("0:00:02.00", "0:00:03.50", "Default", "Second line here"),
    ("0:00:03.50", "0:00:05.00", "Alt", "Third line in the alt style"),
    ("0:00:05.00", "0:00:06.50", "Default", "Fourth line with apple"),
    ("0:00:06.50", "0:00:08.00", "Default", "Fifth line with apple pie"),
    ("0:00:08.00", "0:00:09.50", "Alt", "Sixth and last line"),
]

ASS = """[Script Info]
Title: ui-e2e fixture
ScriptType: v4.00+
WrapStyle: 0
ScaledBorderAndShadow: yes
PlayResX: 384
PlayResY: 216
LayoutResX: 384
LayoutResY: 216
YCbCr Matrix: TV.709

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Alt,Arial,18,&H0000FFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"""


VIDEO_LINES = [
    ("0:00:00.00", e, style, "{\\pos(192,108)}" + text) if i == 1 else (s, e, style, text)
    for i, (s, e, style, text) in enumerate(LINES)
]


def write_ass(path: Path, lines=LINES) -> Path:
    body = ASS + "".join(
        f"Dialogue: 0,{s},{e},{style},,0,0,0,,{text}\n" for s, e, style, text in lines
    )
    path.write_text(body, encoding="utf-8")
    return path


def write_media(directory: Path) -> dict[str, Path]:
    directory.mkdir(parents=True, exist_ok=True)
    ass = write_ass(directory / "fixture.ass")
    video_ass = write_ass(directory / "video.ass", VIDEO_LINES)
    video = directory / "clip.mkv"
    audio = directory / "tone.wav"
    if not video.exists():
        subprocess.run(
            [
                "ffmpeg", "-loglevel", "error", "-y",
                "-f", "lavfi", "-i", "testsrc2=size=384x216:rate=24",
                "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000",
                "-i", str(ass),
                "-t", "10", "-map", "0:v", "-map", "1:a", "-map", "2:s",
                "-c:v", "libx264", "-preset", "veryfast", "-g", "24", "-pix_fmt", "yuv420p",
                "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709",
                "-c:a", "aac", "-c:s", "ass", str(video),
            ],
            check=True,
        )
    if not audio.exists():
        subprocess.run(
            [
                "ffmpeg", "-loglevel", "error", "-y",
                "-f", "lavfi", "-i", "sine=frequency=330:sample_rate=48000:beep_factor=4",
                "-t", "10", "-ac", "1", str(audio),
            ],
            check=True,
        )
    return {"ass": ass, "video_ass": video_ass, "video": video, "audio": audio}


def parse_events(path: Path) -> list[dict]:
    """Dialogue/Comment rows of an .ass file, as dicts keyed by the Format line."""
    fmt = None
    rows = []
    section = None
    for raw in path.read_text(encoding="utf-8-sig", errors="replace").splitlines():
        line = raw.strip()
        if line.startswith("["):
            section = line.lower()
            continue
        if section != "[events]" or ":" not in line:
            continue
        key, value = line.split(":", 1)
        if key == "Format":
            fmt = [f.strip() for f in value.split(",")]
        elif key in ("Dialogue", "Comment") and fmt:
            parts = value.lstrip().split(",", len(fmt) - 1)
            row = dict(zip(fmt, parts))
            row["kind"] = key
            rows.append(row)
    return rows


def parse_styles(path: Path) -> dict[str, dict]:
    fmt = None
    out = {}
    section = None
    for raw in path.read_text(encoding="utf-8-sig", errors="replace").splitlines():
        line = raw.strip()
        if line.startswith("["):
            section = line.lower()
            continue
        if "styles" not in (section or "") or ":" not in line:
            continue
        key, value = line.split(":", 1)
        if key == "Format":
            fmt = [f.strip() for f in value.split(",")]
        elif key == "Style" and fmt:
            row = dict(zip(fmt, [p.strip() for p in value.split(",")]))
            out[row.get("Name", "")] = row
    return out


def parse_srt(path: Path) -> list[tuple[str, str, str]]:
    blocks = path.read_text(encoding="utf-8-sig", errors="replace").replace("\r\n", "\n").strip().split("\n\n")
    out = []
    for block in blocks:
        lines = block.split("\n")
        if len(lines) >= 3 and "-->" in lines[1]:
            start, end = [t.strip() for t in lines[1].split("-->")]
            out.append((start, end, "\n".join(lines[2:])))
    return out


def ass_time_cs(t: str) -> int:
    h, m, s = t.strip().split(":")
    sec, cs = s.split(".")
    return ((int(h) * 60 + int(m)) * 60 + int(sec)) * 100 + int(cs)
