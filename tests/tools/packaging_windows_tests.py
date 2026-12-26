#!/usr/bin/env python3
"""Unit tests for Windows Cargo payload staging and NSIS manifest generation.

  python3 -B tests/tools/packaging_windows_tests.py
"""
from __future__ import annotations

import hashlib
import importlib.util
import io
import re
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

TREE = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(TREE / "tools" / "crash"))
import posthog_symbols  # noqa: E402

sys.path.insert(0, str(TREE / "packaging"))
import language_data  # noqa: E402
import notices  # noqa: E402


def load_module(name: str, rel_path: str):
    spec = importlib.util.spec_from_file_location(name, TREE / rel_path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


STAGE_WIN = load_module("stage_windows_payload", "packaging/windows/stage-payload.py")
FETCH_MKVTOOLNIX = load_module("fetch_mkvtoolnix", "packaging/windows/fetch-mkvtoolnix.py")
CHECK_HELPERS = load_module("check_helpers", "tests/packaging/check-helpers.py")


def fake_language_data(platform: str, root: Path, vcpkg: Path) -> Path:
    sources = [root / "language" / path for path, _, _ in language_data.read_lock(platform)]
    sources += [vcpkg / "share" / src for src, _ in language_data.VCPKG_FILES]
    for src in sources:
        src.parent.mkdir(parents=True, exist_ok=True)
        src.write_text(src.name, encoding="utf-8")
    return root / "language"


def fake_rust_notices(root: Path) -> Path:
    folder = root / "rust-notices"
    folder.mkdir()
    for name in (notices.THIRD_PARTY, notices.STANDARD_LIBRARY):
        (folder / name).write_text(name, encoding="utf-8")
    return folder


def synthetic_pe(guid: bytes, age: int, pdb: bytes) -> bytes:
    pe = 0x40
    optional = pe + 24
    optional_size = 112 + 16 * 8
    table = optional + optional_size
    raw = 0x200
    debug_rva = 0x1000
    codeview_rva = debug_rva + 28
    image = bytearray(raw + 0x200)
    image[0:2] = b"MZ"
    struct.pack_into("<I", image, 0x3C, pe)
    image[pe : pe + 4] = b"PE\0\0"
    struct.pack_into("<HH", image, pe + 4, 0x8664, 1)
    struct.pack_into("<H", image, pe + 20, optional_size)
    struct.pack_into("<H", image, optional, 0x20B)
    struct.pack_into("<I", image, optional + 108, 16)
    struct.pack_into("<II", image, optional + 112 + 6 * 8, debug_rva, 28)
    image[table : table + 8] = b".rdata\0\0"
    struct.pack_into("<IIII", image, table + 8, 0x200, 0x1000, 0x200, raw)
    struct.pack_into("<IIHHIIII", image, raw, 0, 0, 0, 0, 2, 24 + len(pdb) + 1, codeview_rva, raw + 28)
    image[raw + 28 : raw + 32] = b"RSDS"
    image[raw + 32 : raw + 48] = guid
    struct.pack_into("<I", image, raw + 48, age)
    image[raw + 52 : raw + 52 + len(pdb)] = pdb
    return bytes(image)


class WindowsPackagingTests(unittest.TestCase):
    def test_stage_windows_payload_pairs_hyphenated_cargo_pdbs_for_posthog(self) -> None:
        app_guid = bytes.fromhex("e451d023db93b7408ab27072163144b9")
        helper_guid = bytes.fromhex("0102030405060708090a0b0c0d0e0f10")
        plugin_guid = bytes.fromhex("1112131415161718191a1b1c1d1e1f20")
        lua_guid = bytes.fromhex("2122232425262728292a2b2c2d2e2f30")
        confine_guid = bytes.fromhex("3132333435363738393a3b3c3d3e3f40")

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            bin_dir = root / "target"
            bin_dir.mkdir()
            (bin_dir / "hikarisub.exe").write_bytes(synthetic_pe(app_guid, 1, b"C:\\work\\hikarisub.pdb"))
            (bin_dir / "hikarisub.pdb").write_bytes(b"Microsoft C/C++ MSF 7.00\r\n")
            (bin_dir / "hikari-media-helper.exe").write_bytes(
                synthetic_pe(helper_guid, 2, b"C:\\work\\hikari_media_helper.pdb")
            )
            (bin_dir / "hikari_media_helper.pdb").write_bytes(b"Microsoft C/C++ MSF 7.00\r\n")
            (bin_dir / "hikari-plugin-host.exe").write_bytes(
                synthetic_pe(plugin_guid, 3, b"C:\\work\\hikari_plugin_host.pdb")
            )
            (bin_dir / "hikari_plugin_host.pdb").write_bytes(b"Microsoft C/C++ MSF 7.00\r\n")
            (bin_dir / "hikari-lua-helper.exe").write_bytes(
                synthetic_pe(lua_guid, 4, b"C:\\work\\hikari_lua_helper.pdb")
            )
            (bin_dir / "hikari_lua_helper.pdb").write_bytes(b"Microsoft C/C++ MSF 7.00\r\n")
            (bin_dir / "hikarisub-confine.exe").write_bytes(
                synthetic_pe(confine_guid, 5, b"C:\\work\\hikarisub_confine.pdb")
            )
            (bin_dir / "hikarisub_confine.pdb").write_bytes(b"Microsoft C/C++ MSF 7.00\r\n")
            native_dll = bin_dir / "automation-native" / "BM" / "BadMutex" / "BadMutex.dll"
            native_dll.parent.mkdir(parents=True)
            native_dll.write_bytes(b"MZ")

            crt_dir = root / "redist" / "x64" / "Microsoft.VC143.CRT"
            crt_dir.mkdir(parents=True)
            for dll in ("vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"):
                (crt_dir / dll).write_bytes(b"MZ")

            vcpkg = root / "vcpkg"
            for pkg in STAGE_WIN.REQUIRED_VCPKG_LICENSES:
                c = vcpkg / "share" / pkg / "copyright"
                c.parent.mkdir(parents=True)
                c.write_text(f"{pkg} license\n", encoding="utf-8")

            vsfm = root / "vsfiltermod"
            vsfm.mkdir()
            (vsfm / "vsfiltermod.dll").write_bytes(b"MZvsfm")
            (vsfm / "LICENSE").write_text("GPL\n", encoding="utf-8")

            git = root / "git"
            (git / "cmd").mkdir(parents=True)
            (git / "cmd/git.exe").write_bytes(b"MZgit")

            mkvtoolnix = root / "mkvtoolnix"
            for path in ("programs/mkvmerge.exe", "licenses/COPYING", "licenses/NOTICE.txt", "source/mkvtoolnix.tar.xz"):
                (mkvtoolnix / path).parent.mkdir(parents=True, exist_ok=True)
                (mkvtoolnix / path).write_bytes(b"MZ")

            payload_dir = root / "payload" / "HikariSub"
            symbols_dir = root / "symbols" / "HikariSub"
            files = STAGE_WIN.stage_windows_payload(
                bin_dir=bin_dir,
                out_dir=payload_dir,
                language_data_dir=fake_language_data("windows-x86_64", root, vcpkg),
                rust_notices_dir=fake_rust_notices(root),
                symbols_out=symbols_dir,
                vcpkg_prefix=vcpkg,
                crt_dir=root / "redist",
                run_dumpbin=False,
                vsfiltermod=vsfm,
                git=git,
                mkvtoolnix=mkvtoolnix,
            )

            CHECK_HELPERS.check_notices(payload_dir)
            self.assertIn("HikariSub.exe", files)
            self.assertIn("hikari-media-helper.exe", files)
            self.assertIn("hikari-plugin-host.exe", files)
            self.assertIn("hikari-lua-helper.exe", files)
            self.assertIn("hikarisub-confine.exe", files)
            self.assertIn("automation-native/BM/BadMutex/BadMutex.dll", files)
            self.assertIn("bundled-files.sha256", files)
            digest = hashlib.sha256((payload_dir / "Dictionary/en_US.dic").read_bytes()).hexdigest()
            self.assertIn(
                f"{digest} Dictionary/en_US.dic",
                (payload_dir / "bundled-files.sha256").read_text(encoding="utf-8").splitlines(),
            )
            for path in ("harper-ls.exe", "Dictionary/ko_KR.dic", "Dictionary/unidic-lite/matrix.bin"):
                self.assertIn(path, files)
            self.assertIn("vcruntime140.dll", files)
            self.assertIn("msvcp140.dll", files)
            self.assertIn("licenses/hikari-ffms2/LICENSE", files)
            self.assertIn("licenses/luajit/LICENSE", files)
            self.assertIn("licenses/pcre2/LICENSE", files)
            self.assertEqual((payload_dir / "Csri/VSFiltermod.dll").read_bytes(), b"MZvsfm")
            self.assertIn("licenses/vsfiltermod/LICENSE", files)
            self.assertIn("git/cmd/git.exe", files)
            self.assertEqual(
                [path for path in files if "mkvtoolnix" in path],
                ["licenses/mkvtoolnix/COPYING", "licenses/mkvtoolnix/NOTICE.txt", "mkvtoolnix/mkvmerge.exe"],
            )
            self.assertIn("licenses/vsfiltermod/NOTICE.txt", files)
            self.assertIn("licenses/vsfiltermod/CSRI.txt", files)
            self.assertIn("licenses/vsfiltermod/BaseClasses-LICENSE.txt", files)
            self.assertFalse(list(payload_dir.rglob("*.pdb")))
            self.assertTrue((root / "payload" / "payload-manifest.txt").is_file())

            sets = posthog_symbols.symbol_sets(symbols_dir)
            self.assertEqual(
                [(ident, p.name) for ident, p in sets],
                [
                    ("04030201-0605-0807-090a-0b0c0d0e0f10-2", "hikari-media-helper.pdb"),
                    ("14131211-1615-1817-191a-1b1c1d1e1f20-3", "hikari-plugin-host.pdb"),
                    ("23d051e4-93db-40b7-8ab2-7072163144b9-1", "HikariSub.pdb"),
                    ("24232221-2625-2827-292a-2b2c2d2e2f30-4", "hikari-lua-helper.pdb"),
                    ("34333231-3635-3837-393a-3b3c3d3e3f40-5", "hikarisub-confine.pdb"),
                ],
            )

            nsis_out = root / "nsis-gen"
            proc = subprocess.run(
                [
                    sys.executable,
                    str(TREE / "packaging/windows/make-payload-nsh.py"),
                    "--payload",
                    str(payload_dir),
                    "--version",
                    "0.1.0-beta.7",
                    "--codebase",
                    "qt",
                    "--icon",
                    str(TREE / "assets/windows/HikariLargeIcon.ico"),
                    "--icon-header",
                    str(TREE / "assets/windows/FileTypeIcons.h"),
                    "--out",
                    str(nsis_out),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            nsh = (nsis_out / "payload.nsh").read_text(encoding="utf-8")
            self.assertIn('!define HS_VERSION "0.1.0-beta.7"', nsh)
            self.assertIn('!define HS_ARCH "x64"', nsh)
            self.assertIn('!define HS_ICON_IDS ".ass=109,.ssa=110,.srt=111,.sub=112,.hss=127"', nsh)
            self.assertIn("HikariSub.exe", nsh)
            self.assertIn("hikari-media-helper.exe", nsh)
            self.assertIn("hikari-plugin-host.exe", nsh)
            self.assertIn("hikari-lua-helper.exe", nsh)
            self.assertIn("hikarisub-confine.exe", nsh)
            self.assertIn("bundled-files.sha256", nsh)
            self.assertIn("BadMutex.dll", nsh)

            arm64_crt = root / "redist" / "arm64" / "Microsoft.VC143.CRT"
            arm64_crt.mkdir(parents=True)
            for dll in ("vcruntime140.dll", "msvcp140.dll"):
                (arm64_crt / dll).write_bytes(b"MZarm64")
            arm64_payload = root / "payload-arm64" / "HikariSub"
            arm64_files = STAGE_WIN.stage_windows_payload(
                bin_dir=bin_dir,
                out_dir=arm64_payload,
                language_data_dir=fake_language_data("windows-arm64", root / "arm64-lang", vcpkg),
                rust_notices_dir=root / "rust-notices",
                vcpkg_prefix=vcpkg,
                crt_dir=root / "redist",
                run_dumpbin=False,
                vsfiltermod=None,
                git=git,
                mkvtoolnix=mkvtoolnix,
                arch="arm64",
            )
            self.assertEqual((arm64_payload / "vcruntime140.dll").read_bytes(), b"MZarm64")
            self.assertIn("harper-ls.exe", arm64_files)
            self.assertNotIn("Csri/VSFiltermod.dll", arm64_files)
            arm64_nsh_out = root / "nsis-gen-arm64"
            arm64_proc = subprocess.run(
                [
                    sys.executable,
                    str(TREE / "packaging/windows/make-payload-nsh.py"),
                    "--payload",
                    str(arm64_payload),
                    "--version",
                    "0.1.0-rc.1",
                    "--codebase",
                    "qt",
                    "--arch",
                    "arm64",
                    "--out",
                    str(arm64_nsh_out),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(arm64_proc.returncode, 0, arm64_proc.stderr)
            self.assertIn('!define HS_ARCH "arm64"', (arm64_nsh_out / "payload.nsh").read_text(encoding="utf-8"))

    def test_mkvtoolnix_is_the_pinned_one_with_its_licence_and_source(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            programs, source = io.BytesIO(), io.BytesIO()
            with zipfile.ZipFile(programs, "w") as z:
                for name in (*FETCH_MKVTOOLNIX.PROGRAMS, "mkvtoolnix-gui.exe"):
                    z.writestr(f"mkvtoolnix/{name}", name)
            with tarfile.open(fileobj=source, mode="w:xz") as t:
                for path in (*FETCH_MKVTOOLNIX.LICENSES, "lib/librmff/COPYING"):
                    info = tarfile.TarInfo(f"mkvtoolnix-9.0/{path}")
                    info.size = len(path)
                    t.addfile(info, io.BytesIO(path.encode()))
            cache, lock, rows = root / "cache", root / "lock", []
            cache.mkdir()
            for name, data, file in (("programs", programs, "a.zip"), ("source", source, "mkvtoolnix-9.0.tar.xz")):
                digest = hashlib.sha256(data.getvalue()).hexdigest()
                (cache / digest).write_bytes(data.getvalue())
                rows.append(f"{name} 9.0 {digest} {(root / file).as_uri()}")
            lock.write_text("\n".join(rows), encoding="utf-8")

            out = FETCH_MKVTOOLNIX.fetch(root / "out", cache, lock)
            self.assertEqual({p.name for p in (out / "programs").iterdir()}, set(FETCH_MKVTOOLNIX.PROGRAMS))
            self.assertEqual((out / "licenses/COPYING").read_text(encoding="utf-8"), "COPYING")
            self.assertEqual((out / "source/mkvtoolnix-9.0.tar.xz").read_bytes(), source.getvalue())
            notice = (out / "licenses/NOTICE.txt").read_text(encoding="utf-8")
            self.assertIn("MKVToolNix 9.0", notice)
            self.assertIn("https://mkvtoolnix.download/sources/mkvtoolnix-9.0.tar.xz", notice)
            named = set(re.findall(r"[\w.-]+\.(?:txt|rst)", notice)) | {"COPYING", "NOTICE.txt"}
            self.assertEqual({p.name for p in (out / "licenses").iterdir()}, named)

            (root / "a.zip").write_bytes(b"other")
            (cache / rows[0].split()[2]).unlink()
            with self.assertRaisesRegex(RuntimeError, "SHA-256 mismatch"):
                FETCH_MKVTOOLNIX.fetch(root / "out", cache, lock)
            lock.write_text("\n".join(rows).replace("source 9.0", "source 8.0"), encoding="utf-8")
            with self.assertRaisesRegex(RuntimeError, "different versions"):
                FETCH_MKVTOOLNIX.fetch(root / "out", cache, lock)

    def test_refuses_system32_crt_dir(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            bad = Path(td) / "System32"
            bad.mkdir()
            with self.assertRaises(RuntimeError):
                STAGE_WIN.find_crt_dlls(bad)

    def test_check_confine_helper_verifies_refusal_code_and_stderr(self) -> None:
        class FakeProc:
            def __init__(self, rc: int, stderr: bytes) -> None:
                self._rc = rc
                self.stdin = None
                self.stdout = io.BytesIO(b"")
                self.stderr = io.BytesIO(stderr)

            def poll(self) -> int:
                return self._rc

            def wait(self, timeout: float | None = None) -> int:
                return self._rc

            def kill(self) -> None:
                pass

        binary = Path("hikarisub-confine.exe")
        with mock.patch.object(
            CHECK_HELPERS.subprocess,
            "Popen",
            return_value=FakeProc(0x4846, b"hikarisub-confine: reading the command line failed (160)\n"),
        ):
            result = CHECK_HELPERS.check_confine_helper(binary, 5.0)
        self.assertEqual(result, "hikarisub-confine.exe: empty-command refusal OK")

        with mock.patch.object(
            CHECK_HELPERS.subprocess,
            "Popen",
            return_value=FakeProc(1, b"hikarisub-confine: reading the command line failed (160)\n"),
        ):
            with self.assertRaisesRegex(RuntimeError, "expected refusal exit code 0x4846"):
                CHECK_HELPERS.check_confine_helper(binary, 5.0)


if __name__ == "__main__":
    unittest.main()
