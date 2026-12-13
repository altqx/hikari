#!/usr/bin/env python3
"""Verify that packaged HikariSub helper executables start and complete their protocol handshake."""
from __future__ import annotations

import argparse
import json
import os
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

DEFAULT_HELPERS = ("media", "plugin")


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


def check_helpers(payload_dir: Path, helpers: tuple[str, ...] = DEFAULT_HELPERS, timeout: float = 15.0) -> list[str]:
    results: list[str] = []
    for helper in helpers:
        if helper == "media":
            binary = helper_path(payload_dir, "hikari-media-helper")
            results.append(check_hkri_hello_helper(binary, b"hikari-media-helper", 1, timeout))
        elif helper == "plugin":
            binary = helper_path(payload_dir, "hikari-plugin-host")
            results.append(check_plugin_host(binary, timeout))
        else:
            raise ValueError(f"unknown helper check: {helper}")
    return results


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, required=True, help="Directory holding the packaged executables")
    parser.add_argument(
        "--helpers",
        default=",".join(DEFAULT_HELPERS),
        help="Comma-separated helper checks to run (default: media,plugin)",
    )
    parser.add_argument("--timeout", type=float, default=15.0, help="Per-helper handshake timeout in seconds")
    args = parser.parse_args(argv)

    helpers = tuple(h.strip() for h in args.helpers.split(",") if h.strip())
    if not helpers:
        parser.error("--helpers must name at least one helper")
    for line in check_helpers(args.dir.resolve(), helpers=helpers, timeout=args.timeout):
        print(f"PASS: {line}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
