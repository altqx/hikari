#!/usr/bin/env python3
"""Verify that the packaged HikariSub works with its libraries and that its helpers start and complete their handshake."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import struct
import subprocess
import sys
import threading
from pathlib import Path

MAGIC = b"HKRI"
HEADER_STRUCT = struct.Struct("<4sIHHQQQ")
HEADER_LEN = HEADER_STRUCT.size
MAX_PAYLOAD = 64 << 20

KIND_HELLO = 1
KIND_WELCOME = 2
KIND_REQUEST = 10
KIND_TERMINAL = 14
OUTCOME_OK = 0

DEFAULT_HELPERS = ("app", "media", "plugin", "lua")
CONFINE_REFUSED = 0x4846
APP_NAME = "HikariSub" if os.name == "nt" else "hikarisub"
NOTICES = (
    "rust/THIRD-PARTY.txt",
    "rust/COPYRIGHT-library.html",
    "ill-clipper2/LICENSE",
    "dependency-control/LICENSE",
    "subinspector/LICENSE",
    "luabins/LICENSE",
    "lpeg/LICENSE",
)
REPO_ROOT = Path(__file__).resolve().parents[2]
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
DICTIONARY_RE = re.compile(r"Dictionary/[^/]+\.(dic|aff)")


def encode_frame(
    kind: int,
    payload: bytes = b"",
    *,
    code: int = 0,
    session: int = 0,
    run: int = 0,
    request: int = 0,
) -> bytes:
    if len(payload) > MAX_PAYLOAD:
        raise ValueError(f"payload length {len(payload)} exceeds {MAX_PAYLOAD}")
    return HEADER_STRUCT.pack(MAGIC, len(payload), kind, code, session, run, request) + payload


def _read_exact(stream, count: int) -> bytes:
    chunks: list[bytes] = []
    remaining = count
    while remaining > 0:
        chunk = stream.read(remaining)
        if not chunk:
            raise EOFError(f"unexpected EOF after reading {count - remaining} of {count} bytes")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def read_frame_with_timeout(stream, timeout: float) -> tuple[int, int, int, int, int, bytes]:
    result: dict[str, object] = {}

    def worker() -> None:
        try:
            header = _read_exact(stream, HEADER_LEN)
            magic, length, kind, code, session, run, request = HEADER_STRUCT.unpack(header)
            if magic != MAGIC:
                raise ValueError(f"bad frame magic {magic!r}")
            if length > MAX_PAYLOAD:
                raise ValueError(f"frame payload {length} exceeds {MAX_PAYLOAD}")
            payload = _read_exact(stream, length) if length else b""
            result["frame"] = (kind, code, session, run, request, payload)
        except BaseException as exc:
            result["error"] = exc

    thread = threading.Thread(target=worker, daemon=True)
    thread.start()
    thread.join(timeout)
    if thread.is_alive():
        raise TimeoutError(f"timed out after {timeout:.1f}s waiting for HKRI frame")
    if "error" in result:
        raise result["error"]  # type: ignore[misc]
    return result["frame"]  # type: ignore[return-value]


def _kill_process(proc: subprocess.Popen[bytes]) -> None:
    if proc.poll() is None:
        try:
            proc.kill()
        except OSError:
            pass
    try:
        proc.wait(timeout=5.0)
    except subprocess.TimeoutExpired:
        pass


def _drain_stderr(proc: subprocess.Popen[bytes], timeout: float = 1.0) -> str:
    stream = proc.stderr
    if stream is None:
        return ""
    captured: list[bytes] = []

    def worker() -> None:
        try:
            captured.append(stream.read(64 * 1024))
        except OSError:
            pass

    thread = threading.Thread(target=worker, daemon=True)
    thread.start()
    thread.join(timeout)
    return b"".join(captured).decode("utf-8", errors="replace").strip()


def _cleanup_process(proc: subprocess.Popen[bytes]) -> None:
    _kill_process(proc)
    for pipe in (proc.stdin, proc.stdout, proc.stderr):
        if pipe is not None:
            try:
                pipe.close()
            except OSError:
                pass


def helper_path(payload_dir: Path, stem: str) -> Path:
    suffix = ".exe" if os.name == "nt" else ""
    path = payload_dir / f"{stem}{suffix}"
    if not path.is_file():
        raise FileNotFoundError(f"missing helper executable: {path}")
    return path


def protocol_version(crate: str) -> int:
    source = REPO_ROOT / "src" / crate / "src" / "lib.rs"
    found = re.search(r"pub const PROTOCOL_VERSION: \w+ = (\d+);", source.read_text(encoding="utf-8"))
    if not found:
        raise RuntimeError(f"{source}: no PROTOCOL_VERSION")
    return int(found.group(1))


def check_hkri_hello_helper(binary: Path, expected_name: bytes, expected_version: int, timeout: float) -> str:
    proc = subprocess.Popen(
        [str(binary)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        assert proc.stdin is not None and proc.stdout is not None
        try:
            kind, code, _session, _run, _request, payload = read_frame_with_timeout(proc.stdout, timeout)
        except BaseException as exc:
            _kill_process(proc)
            stderr = _drain_stderr(proc)
            detail = f" (stderr: {stderr})" if stderr else ""
            raise RuntimeError(f"{binary.name}: handshake read failed: {exc}{detail}") from exc

        if kind != KIND_HELLO:
            raise RuntimeError(f"{binary.name}: expected HELLO ({KIND_HELLO}), got frame kind {kind}")
        if code != expected_version:
            raise RuntimeError(f"{binary.name}: expected protocol {expected_version}, got {code}")
        if payload != expected_name:
            raise RuntimeError(f"{binary.name}: expected name {expected_name!r}, got {payload!r}")

        proc.stdin.write(encode_frame(KIND_WELCOME, session=1))
        proc.stdin.flush()
        proc.stdin.close()

        try:
            rc = proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired as exc:
            raise RuntimeError(f"{binary.name}: did not exit within {timeout:.1f}s after WELCOME+EOF") from exc
        if rc != 0:
            stderr = _drain_stderr(proc)
            raise RuntimeError(f"{binary.name}: exited with status {rc}" + (f" ({stderr})" if stderr else ""))
        return f"{binary.name}: HELLO v{code} / WELCOME OK"
    finally:
        _cleanup_process(proc)


def check_plugin_host(binary: Path, timeout: float) -> str:
    proc = subprocess.Popen(
        [str(binary), "--serve"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        assert proc.stdin is not None and proc.stdout is not None
        req = json.dumps({"op": "shutdown"}).encode("utf-8")
        proc.stdin.write(encode_frame(KIND_REQUEST, req, session=1, run=1, request=1))
        proc.stdin.flush()

        try:
            kind, code, session, run, request, payload = read_frame_with_timeout(proc.stdout, timeout)
        except BaseException as exc:
            _kill_process(proc)
            stderr = _drain_stderr(proc)
            detail = f" (stderr: {stderr})" if stderr else ""
            raise RuntimeError(f"{binary.name}: shutdown reply failed: {exc}{detail}") from exc

        if kind != KIND_TERMINAL or code != OUTCOME_OK:
            raise RuntimeError(
                f"{binary.name}: expected TERMINAL/Ok ({KIND_TERMINAL}/{OUTCOME_OK}), got {kind}/{code}"
            )
        if (session, run, request) != (1, 1, 1):
            raise RuntimeError(f"{binary.name}: unexpected reply ids {(session, run, request)}")
        try:
            reply = json.loads(payload.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            raise RuntimeError(f"{binary.name}: invalid JSON reply: {exc}") from exc
        if not isinstance(reply, dict) or reply.get("ok") is not True:
            raise RuntimeError(f"{binary.name}: shutdown reply not ok: {reply!r}")

        proc.stdin.close()
        try:
            rc = proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired as exc:
            raise RuntimeError(f"{binary.name}: did not exit within {timeout:.1f}s after shutdown") from exc
        if rc != 0:
            stderr = _drain_stderr(proc)
            raise RuntimeError(f"{binary.name}: exited with status {rc}" + (f" ({stderr})" if stderr else ""))
        return f"{binary.name}: --serve shutdown handshake OK"
    finally:
        _cleanup_process(proc)


def check_confine_helper(binary: Path, timeout: float) -> str:
    proc = subprocess.Popen(
        [str(binary)],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        try:
            rc = proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired as exc:
            _kill_process(proc)
            stderr = _drain_stderr(proc)
            detail = f" (stderr: {stderr})" if stderr else ""
            raise RuntimeError(
                f"{binary.name}: did not exit within {timeout:.1f}s with empty command{detail}"
            ) from exc
        stderr = _drain_stderr(proc)
        if rc != CONFINE_REFUSED:
            raise RuntimeError(
                f"{binary.name}: expected refusal exit code 0x{CONFINE_REFUSED:x}, got 0x{rc & 0xffffffff:x}"
                + (f" ({stderr})" if stderr else "")
            )
        if "hikarisub-confine: reading the command line failed" not in stderr:
            raise RuntimeError(f"{binary.name}: unexpected stderr on empty command: {stderr!r}")
        return f"{binary.name}: empty-command refusal OK"
    finally:
        _cleanup_process(proc)


def check_app_libraries(binary: Path, timeout: float) -> str:
    result = subprocess.run([binary, "--check-libraries"], capture_output=True, encoding="utf-8", timeout=timeout)
    if result.returncode != 0:
        raise RuntimeError(f"{binary.name} --check-libraries exited {result.returncode}:\n{result.stdout}{result.stderr}")
    return f"{binary.name} libraries OK ({', '.join(result.stdout.splitlines())})"


def check_bundled_automation(payload_dir: Path) -> str:
    manifest = payload_dir / "bundled-files.sha256"
    if not manifest.is_file():
        raise FileNotFoundError(f"missing bundled automation manifest: {manifest}")
    automation_root = payload_dir / "Automation" / "automation"
    if not automation_root.is_dir():
        raise FileNotFoundError(f"missing bundled automation directory: {automation_root}")
    native_root = payload_dir / "automation-native"
    if not native_root.is_dir():
        raise FileNotFoundError(f"missing automation-native directory: {native_root}")
    native_ext = ".dll" if os.name == "nt" else ".so"
    native_mods = [p for p in native_root.rglob("*") if p.is_file() and p.suffix.lower() == native_ext]
    if not native_mods:
        raise RuntimeError(f"automation-native contains no {native_ext} modules: {native_root}")

    listed: dict[str, str] = {}
    for lineno, raw in enumerate(manifest.read_text(encoding="utf-8").splitlines(), start=1):
        if not raw:
            continue
        if " " not in raw:
            raise RuntimeError(f"bundled-files.sha256:{lineno}: malformed line {raw!r}")
        digest, rel = raw.split(" ", 1)
        if not SHA256_RE.match(digest):
            raise RuntimeError(f"bundled-files.sha256:{lineno}: invalid sha256 {digest!r}")
        if (
            not (rel.startswith("Automation/automation/") or DICTIONARY_RE.fullmatch(rel))
            or "\\" in rel
            or rel.startswith("/")
            or rel.endswith("/")
            or any(part in ("", ".", "..") for part in rel.split("/"))
        ):
            raise RuntimeError(f"bundled-files.sha256:{lineno}: unsafe path {rel!r}")
        if rel in listed:
            raise RuntimeError(f"bundled-files.sha256:{lineno}: duplicate path {rel!r}")
        target = payload_dir / rel
        if not target.is_file():
            raise RuntimeError(f"bundled-files.sha256:{lineno}: missing file {target}")
        actual = hashlib.sha256(target.read_bytes()).hexdigest()
        if actual != digest:
            raise RuntimeError(f"bundled-files.sha256:{lineno}: sha256 mismatch for {rel}")
        listed[rel] = digest

    scripts = [rel for rel in listed if rel.startswith("Automation/")]
    if not scripts:
        raise RuntimeError(f"bundled-files.sha256 has no Automation/automation/ entries: {manifest}")

    actual_files = {
        p.relative_to(payload_dir).as_posix()
        for p in automation_root.rglob("*")
        if p.is_file()
    }
    actual_files |= {
        f"Dictionary/{p.name}"
        for p in (payload_dir / "Dictionary").glob("*")
        if p.suffix in (".dic", ".aff")
    }
    unlisted = sorted(actual_files - listed.keys())
    if unlisted:
        raise RuntimeError(f"bundled-files.sha256 omits {len(unlisted)} file(s), first: {unlisted[0]}")
    counts = f"{len(scripts)} scripts, {len(listed) - len(scripts)} dictionary files"
    return f"bundled-files.sha256 OK ({counts}, {len(native_mods)} native modules)"


def check_notices(payload_dir: Path) -> str:
    for name in NOTICES:
        path = payload_dir / "licenses" / name
        if not path.is_file() or path.stat().st_size == 0:
            raise RuntimeError(f"missing licence notice: {path}")
    return f"licence notices OK ({len(NOTICES)} files)"


def check_helpers(
    payload_dir: Path,
    helpers: tuple[str, ...] = DEFAULT_HELPERS,
    timeout: float = 15.0,
    verify_automation: bool = True,
) -> list[str]:
    results: list[str] = []
    for helper in helpers:
        if helper == "app":
            results.append(check_app_libraries(helper_path(payload_dir, APP_NAME), 4 * timeout))
        elif helper == "media":
            binary = helper_path(payload_dir, "hikari-media-helper")
            version = protocol_version("media-protocol")
            results.append(check_hkri_hello_helper(binary, b"hikari-media-helper", version, timeout))
        elif helper == "plugin":
            binary = helper_path(payload_dir, "hikari-plugin-host")
            results.append(check_plugin_host(binary, timeout))
        elif helper == "lua":
            binary = helper_path(payload_dir, "hikari-lua-helper")
            version = protocol_version("lua-protocol")
            results.append(check_hkri_hello_helper(binary, b"hikari-lua-helper", version, timeout))
        elif helper == "confine":
            binary = helper_path(payload_dir, "hikarisub-confine")
            results.append(check_confine_helper(binary, timeout))
        else:
            raise ValueError(f"unknown helper check: {helper}")
    if verify_automation and "lua" in helpers:
        results.append(check_bundled_automation(payload_dir))
        results.append(check_notices(payload_dir))
    return results


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, required=True, help="Directory holding the packaged executables")
    parser.add_argument(
        "--helpers",
        default=",".join(DEFAULT_HELPERS),
        help="Comma-separated helper checks to run (default: %(default)s)",
    )
    parser.add_argument("--timeout", type=float, default=15.0, help="Per-helper handshake timeout in seconds")
    parser.add_argument("--skip-automation", action="store_true", help="Skip bundled-files.sha256, automation-native and licence notice checks")
    args = parser.parse_args(argv)

    helpers = tuple(h.strip() for h in args.helpers.split(",") if h.strip())
    if not helpers:
        parser.error("--helpers must name at least one helper")
    for line in check_helpers(
        args.dir.resolve(),
        helpers=helpers,
        timeout=args.timeout,
        verify_automation=not args.skip_automation,
    ):
        print(f"PASS: {line}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
