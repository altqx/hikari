#!/usr/bin/env python3
# Windows modules need llvm-symbolizer; addr2line reads ELF only.

import argparse
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

REPO_DEFAULT = "altqx/hikari"
RECORD_FRAME = re.compile(r"^(frame|render-frame) ([A-Za-z0-9_.+-]{1,80}) 0x([0-9a-f]{1,16})(?: 0x[0-9a-f]{1,16} [0-9a-f-]{36,45})?$")
REPORT_FRAME = re.compile(r"^\s*#\s*(\d+)\s+([A-Za-z0-9_.+-]{1,80})\s+\+0x([0-9a-f]{1,16})\s*$")
VERSION = r"(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.]+)?)"
MAIN, RENDER = "main thread", "render thread"
SYMBOLS = {
    ("windows", "x86_64"): "HikariSub-{}-windows-x64-symbols.zip",
    ("windows", "arm64"): "HikariSub-{}-windows-arm64-symbols.zip",
    ("linux", "x86_64"): "hikarisub-symbols-{}-linux-x86_64.tar.xz",
    ("linux", "arm64"): "hikarisub-symbols-{}-linux-aarch64.tar.xz",
}
ARCHES = ("x86_64", "arm64")


def parse(text):
    """The stacks {thread: [(module, offset)]}, main thread first, and the version a report names."""
    text = text.lstrip("\ufeff")
    try:
        data = json.loads(text)
    except ValueError:
        data = None
    if isinstance(data, dict):
        props = data.get("properties", data)
        stacks = {}
        for exc in props.get("$exception_list") or []:
            thread = RENDER if exc.get("type") == "APP_HANG_RENDER_THREAD" else MAIN
            stacks[thread] = [(f["module"], int(f["offset"], 16)) for f in exc.get("stacktrace", {}).get("frames", [])]
        return stacks, props.get("crashed_version")
    stacks, version, thread = {}, None, MAIN
    for line in text.splitlines():
        if line.strip() == "Render thread:":
            thread = RENDER
            continue
        m = RECORD_FRAME.match(line.strip())
        if m:
            key, module, offset = m.groups()
            stacks.setdefault(RENDER if key == "render-frame" else MAIN, []).append((module, int(offset, 16)))
            continue
        m = REPORT_FRAME.match(line)
        if m:
            module, offset = m.groups()[-2:]
            stacks.setdefault(thread, []).append((module, int(offset, 16)))
            continue
        m = re.match(r"^version " + VERSION + r"$", line.strip())
        m = m or re.search(r"\) in " + VERSION + r"\s*$", line)
        m = m or re.search(r"\b\d+ s, " + VERSION + r"\s*$", line)
        if m and not version:
            version = m.group(1)
    return dict(sorted(stacks.items(), key=lambda s: s[0] != MAIN)), version


def architecture(text):
    try:
        data = json.loads(text.lstrip("\ufeff"))
    except ValueError:
        data = None
    if isinstance(data, dict):
        arch = data.get("properties", data).get("arch")
        return arch if arch in ARCHES else None
    m = re.search(r"^\s*HikariSub " + VERSION + r" \(.*\n.* · (x86_64|arm64) · ", text, re.MULTILINE)
    return m.group(2) if m else None


def windows(frames):
    return any(m.lower().endswith((".exe", ".dll")) for m, _ in frames)


def download(version, platform, arch, repo):
    cache = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "hikari-symbols" / version / f"{platform}-{arch}"
    if cache.is_dir():
        return cache
    name = SYMBOLS[platform, arch].format(version)
    cache.parent.mkdir(parents=True, exist_ok=True)
    partial = Path(tempfile.mkdtemp(prefix=f".{platform}-", dir=cache.parent))
    try:
        subprocess.run(["gh", "release", "download", f"v{version}", "--repo", repo, "--pattern", name,
                        "--dir", str(partial), "--clobber"], check=True)
        archive = partial / name
        if name.endswith(".zip"):
            with zipfile.ZipFile(archive) as z:
                for member in z.namelist():
                    if os.path.isabs(member) or ".." in Path(member).parts:
                        sys.exit(f"unsafe path in {name}: {member}")
                z.extractall(partial)
        else:
            with tarfile.open(archive) as t:
                t.extractall(partial, filter="data")
        archive.unlink()
        partial.rename(cache)
    finally:
        shutil.rmtree(partial, ignore_errors=True)
    return cache


def find(symbols, name):
    for path in Path(symbols).rglob(name):
        if path.is_file():
            return path
    return None


def first_load_vaddr(path):
    """Page-aligned vaddr of the first PT_LOAD; a load-base offset plus this is the symbol address."""
    with open(path, "rb") as f:
        head = f.read(64)
        if head[:4] != b"\x7fELF" or head[4] != 2:
            return 0
        endian = "<" if head[5] == 1 else ">"
        phoff, = struct.unpack_from(endian + "Q", head, 0x20)
        phentsize, phnum = struct.unpack_from(endian + "HH", head, 0x36)
        lowest = None
        for i in range(phnum):
            f.seek(phoff + i * phentsize)
            ptype, _, _, vaddr, _, _, _, align = struct.unpack(endian + "IIQQQQQQ", f.read(56))
            if ptype == 1:
                base = vaddr & ~((align or 1) - 1)
                lowest = base if lowest is None else min(lowest, base)
        return lowest or 0


def run(args):
    out = subprocess.run(args, capture_output=True, text=True)
    return out.stdout if out.returncode == 0 else ""


def lookup(tool, path, address, relative):
    """[(function, location)] for an address, innermost inlined first."""
    if tool == "llvm-symbolizer":
        args = [tool, f"--obj={path}", "--inlining", "--demangle", "--output-style=GNU"]
        if relative:
            args.append("--relative-address")
        lines = run(args + [hex(address)]).splitlines()
    else:
        lines = run([tool, "-f", "-C", "-i", "-e", str(path), hex(address)]).splitlines()
    pairs = [(lines[i], lines[i + 1]) for i in range(0, len(lines) - 1, 2)]
    return [(fn, loc) for fn, loc in pairs if fn not in ("??", "")]


def symbolize(frames, symbols, out):
    tool = shutil.which("llvm-symbolizer") or shutil.which("addr2line")
    if not tool:
        sys.exit("neither llvm-symbolizer nor addr2line is on PATH")
    # The name alone: Windows gives it with PATHEXT's case (llvm-symbolizer.EXE).
    tool = Path(tool).stem.lower() if tool.lower().endswith(".exe") else os.path.basename(tool)
    if windows(frames) and tool != "llvm-symbolizer":
        sys.exit("Windows symbols need llvm-symbolizer")
    resolved = 0
    for i, (module, offset) in enumerate(frames):
        # A return address points after its call: look the call up.
        target = offset if i == 0 or offset == 0 else offset - 1
        head = f"#{i:<2} {module:<24} +0x{offset:x}"
        found = []
        if module != "other":
            if module.lower().endswith((".exe", ".dll")):
                binary = find(symbols, module)
                if binary:
                    found = lookup(tool, binary, target, relative=True)
            else:
                debug = find(symbols, module + ".debug") or find(symbols, module)
                if debug:
                    found = lookup(tool, debug, target + first_load_vaddr(debug), relative=False)
        if not found:
            print(f"{head}  ?", file=out)
            continue
        resolved += 1
        for j, (fn, loc) in enumerate(found):
            print(f"{head if j == 0 else ' ' * len(head)}  {fn}  {loc}" + ("" if j == 0 else "  (inlined)"), file=out)
    return resolved


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("report")
    ap.add_argument("--symbols", help="folder with the symbols (default: download the release's)")
    ap.add_argument("--version", help="the version that crashed (default: read from the report)")
    ap.add_argument("--arch", choices=ARCHES, help="the processor of the build that crashed (default: read from the report)")
    ap.add_argument("--repo", default=REPO_DEFAULT)
    a = ap.parse_args()
    text = Path(a.report).read_text(encoding="utf-8", errors="replace")
    stacks, version = parse(text)
    version = a.version or version
    frames = [f for stack in stacks.values() for f in stack]
    if not frames:
        sys.exit("no frames in the report")
    symbols = a.symbols
    if not symbols:
        if not version:
            sys.exit("no version in the report; give --version")
        arch = a.arch or architecture(text)
        if not arch:
            sys.exit("no processor architecture in the report; give --arch")
        symbols = download(version, "windows" if windows(frames) else "linux", arch, a.repo)
    print(f"HikariSub {version or '(version unknown)'}, {len(frames)} frames")
    resolved = 0
    for thread, stack in stacks.items():
        if len(stacks) > 1:
            print(f"{thread}:")
        resolved += symbolize(stack, symbols, sys.stdout)
    print(f"{resolved} of {len(frames)} frames resolved")
    return 0 if resolved else 1


if __name__ == "__main__":
    sys.exit(main())
