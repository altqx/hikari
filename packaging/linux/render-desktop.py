#!/usr/bin/env python3
"""Render Linux .desktop and AppStream metainfo files from packaging/linux/*.in."""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PKG_LINUX = ROOT / "packaging" / "linux"
SEMVER_RE = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-((?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*))?$"
)
MIME_RE = re.compile(r'<mime-type\s+type="([a-z]+/[a-zA-Z0-9.+-]+)"')
PLACEHOLDER_RE = re.compile(r"@HIKARISUB_[A-Z0-9_]+@")


def collect_mimetypes(mime_xml: Path) -> str:
    text = mime_xml.read_text(encoding="utf-8")
    seen: list[str] = []
    for m in MIME_RE.finditer(text):
        mime = m.group(1)
        if mime not in seen:
            seen.append(mime)
    if not seen:
        raise RuntimeError(f"no mime types found in {mime_xml}")
    return ";".join(seen) + ";"


def git_commit_date(repo_root: Path) -> str:
    proc = subprocess.run(
        [
            "git",
            "-c",
            f"safe.directory={repo_root.resolve().as_posix()}",
            "-C",
            str(repo_root),
            "log",
            "-1",
            "--format=%cs",
        ],
        stdout=subprocess.PIPE,
        text=True,
        check=True,
    )
    return proc.stdout.strip()


def render_files(
    version: str,
    out_dir: Path,
    exec_cmd: str = "hikarisub",
    release_date: str | None = None,
    pkg_linux: Path = PKG_LINUX,
    repo_root: Path = ROOT,
) -> tuple[Path, Path]:
    if not SEMVER_RE.fullmatch(version):
        raise ValueError(f"not a SemVer release version without build metadata: {version}")
    date = release_date or git_commit_date(repo_root)
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", date):
        raise ValueError(f"invalid release date (expected YYYY-MM-DD): {date}")

    mimetypes = collect_mimetypes(pkg_linux / "mime" / "hikarisub.xml")
    release_type = "development" if "-" in version else "stable"
    actions = (
        "Actions=open-folder;\n"
        "\n"
        "[Desktop Action open-folder]\n"
        "Name=Open Folder…\n"
        "Name[pl]=Otwórz folder…\n"
        f"Exec={exec_cmd} --open-folder\n"
    )
    replacements = {
        "@HIKARISUB_VERSION@": version,
        "@HIKARISUB_DESKTOP_EXEC@": exec_cmd,
        "@HIKARISUB_DESKTOP_MIMETYPES@": mimetypes,
        "@HIKARISUB_DESKTOP_ACTIONS@": actions,
        "@HIKARISUB_RELEASE_DATE@": date,
        "@HIKARISUB_RELEASE_TYPE@": release_type,
    }

    out_dir.mkdir(parents=True, exist_ok=True)
    outputs: list[Path] = []
    for name in ("io.github.altqx.HikariSub.desktop", "io.github.altqx.HikariSub.metainfo.xml"):
        src = pkg_linux / f"{name}.in"
        text = src.read_text(encoding="utf-8")
        for key, value in replacements.items():
            text = text.replace(key, value)
        leftover = PLACEHOLDER_RE.findall(text)
        if leftover:
            raise RuntimeError(f"unfilled placeholders in {name}: {leftover}")
        dst = out_dir / name
        dst.write_text(text, encoding="utf-8")
        outputs.append(dst)
    return outputs[0], outputs[1]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--exec", dest="exec_cmd", default="hikarisub")
    parser.add_argument("--date", default=None)
    args = parser.parse_args(argv)
    desktop, metainfo = render_files(args.version, args.out, args.exec_cmd, args.date)
    print(f"rendered {desktop.name} and {metainfo.name} for {args.version}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
