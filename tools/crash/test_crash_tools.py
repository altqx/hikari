#!/usr/bin/env python3
"""python3 -m unittest discover -s tools/crash -p 'test_*.py'"""
import http.server
import io
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import unittest
import urllib.parse
import zipfile
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import posthog_symbols  # noqa: E402
import symbolize  # noqa: E402

BUILD_ID = bytes.fromhex("f9db511235ff1a7690ff786534e30872ca208bf5")
GUID = bytes.fromhex("e451d023db93b7408ab27072163144b9")


def elf_with_build_id(build_id):
    """A 64-bit ELF holding only a null section and a .note.gnu.build-id."""
    note = struct.pack("<III", 4, len(build_id), 3) + b"GNU\0" + build_id
    note += b"\0" * (-len(note) % 4)
    notes_at = 64
    sections_at = notes_at + len(note)
    header = b"\x7fELF" + bytes([2, 1, 1]) + b"\0" * 9
    header += struct.pack("<HHIQQQIHHHHHH", 1, 62, 1, 0, 0, sections_at, 0, 64, 0, 0, 64, 2, 0)
    null = b"\0" * 64
    section = struct.pack("<IIQQQQIIQQ", 0, 7, 2, 0, notes_at, len(note), 0, 0, 4, 0)
    return header + note + null + section


def pe_with_codeview(guid, age, pdb=b"Hikari.pdb"):
    """A PE32+ image whose debug directory points at an RSDS record."""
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
    image[pe:pe + 4] = b"PE\0\0"
    struct.pack_into("<HH", image, pe + 4, 0x8664, 1)
    struct.pack_into("<H", image, pe + 20, optional_size)
    struct.pack_into("<H", image, optional, 0x20B)
    struct.pack_into("<I", image, optional + 108, 16)
    struct.pack_into("<II", image, optional + 112 + 6 * 8, debug_rva, 28)
    image[table:table + 8] = b".rdata\0\0"
    struct.pack_into("<IIII", image, table + 8, 0x200, 0x1000, 0x200, raw)
    struct.pack_into("<IIHHIIII", image, raw, 0, 0, 0, 0, 2, 24 + len(pdb) + 1, codeview_rva, raw + 28)
    image[raw + 28:raw + 32] = b"RSDS"
    image[raw + 32:raw + 48] = guid
    struct.pack_into("<I", image, raw + 48, age)
    image[raw + 52:raw + 52 + len(pdb)] = pdb
    return bytes(image)


class Loopback(http.server.BaseHTTPRequestHandler):
    """PostHog's symbol set list, holding only the ref in `known`."""
    known = ""
    asked = []

    def do_GET(self):
        query = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
        Loopback.asked.append(query)
        body = json.dumps({"count": int(query.get("ref") == [self.known])}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def loopback_posthog(known):
    Loopback.known, Loopback.asked = known, []
    server = http.server.HTTPServer(("127.0.0.1", 0), Loopback)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


class DebugIds(unittest.TestCase):
    def test_elf_build_id_reads_as_a_little_endian_guid(self):
        self.assertEqual(posthog_symbols.elf_debug_id(elf_with_build_id(BUILD_ID)), "1251dbf9-ff35-761a-90ff-786534e30872")

    def test_short_build_id_is_padded(self):
        self.assertEqual(posthog_symbols.elf_debug_id(elf_with_build_id(bytes.fromhex("0102030405060708"))),
                         "04030201-0605-0807-0000-000000000000")

    def test_pe_codeview_gives_guid_and_age(self):
        self.assertEqual(posthog_symbols.pe_debug_id(pe_with_codeview(GUID, 1)), "23d051e4-93db-40b7-8ab2-7072163144b9-1")
        self.assertEqual(posthog_symbols.pe_debug_id(pe_with_codeview(GUID, 0x1a)), "23d051e4-93db-40b7-8ab2-7072163144b9-1a")

    def test_other_files_have_none(self):
        self.assertIsNone(posthog_symbols.elf_debug_id(b"#!/bin/sh\n" + b"\0" * 64))
        self.assertIsNone(posthog_symbols.pe_debug_id(b"MZ" + b"\0" * 0x40))


class Folders(unittest.TestCase):
    def test_each_debug_id_once_and_build_id_links_skipped(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            (root / ".build-id/f9").mkdir(parents=True)
            (root / "hikarisub.debug").write_bytes(elf_with_build_id(BUILD_ID))
            (root / ".build-id/f9/db5112.debug").write_bytes(elf_with_build_id(BUILD_ID))
            (root / "HikariSub.exe").write_bytes(pe_with_codeview(GUID, 1))
            (root / "HikariSub.pdb").write_bytes(b"Microsoft C/C++ MSF 7.00\r\n")
            helper_id = bytes.fromhex("00112233445566778899aabbccddeeff10203040")
            (root / "hikari-media-helper.debug").write_bytes(elf_with_build_id(helper_id))
            (root / "Lonely.dll").write_bytes(pe_with_codeview(bytes(range(16)), 1))
            (root / "notes.txt").write_text("not symbols")
            found = posthog_symbols.symbol_sets(root)
        self.assertEqual([(ident, path.name) for ident, path in found],
                         [("1251dbf9-ff35-761a-90ff-786534e30872", "hikarisub.debug"),
                          ("23d051e4-93db-40b7-8ab2-7072163144b9-1", "HikariSub.pdb"),
                          ("33221100-5544-7766-8899-aabbccddeeff", "hikari-media-helper.debug")])

    @unittest.skipUnless(shutil.which("zstd"), "needs zstd")
    def test_container_is_what_cymbal_reads(self):
        packed = posthog_symbols.container(b"debug bytes")
        head = len(posthog_symbols.MAGIC)
        self.assertEqual(packed[:head], b"posthog_error_tracking")
        self.assertEqual(struct.unpack_from("<II", packed, head), (2, 6))
        self.assertEqual(packed[head + 8], 1)
        unpacked = subprocess.run(["zstd", "-q", "-d", "-c"], input=packed[head + 9:], stdout=subprocess.PIPE,
                                  check=True).stdout
        with zipfile.ZipFile(io.BytesIO(unpacked)) as archive:
            self.assertEqual(archive.namelist(), ["dwarf"])
            self.assertEqual(archive.read("dwarf"), b"debug bytes")


class Upload(unittest.TestCase):
    def test_has_asks_for_a_valid_set_by_ref(self):
        server = loopback_posthog("1251dbf9-ff35-761a-90ff-786534e30872")
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        api = posthog_symbols.Api(f"http://127.0.0.1:{server.server_port}", "1", "key")
        self.assertTrue(api.has("1251dbf9-ff35-761a-90ff-786534e30872"))
        self.assertFalse(api.has("23d051e4-93db-40b7-8ab2-7072163144b9-1"))
        self.assertEqual(Loopback.asked[0]["status"], ["valid"])

    @unittest.skipUnless(all(map(shutil.which, ("zstd", "objcopy"))), "needs zstd and objcopy")
    def test_a_set_posthog_has_is_not_packed(self):
        server = loopback_posthog("1251dbf9-ff35-761a-90ff-786534e30872")
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        with tempfile.TemporaryDirectory() as scratch:
            (Path(scratch) / "hikarisub.debug").write_bytes(elf_with_build_id(BUILD_ID))
            env = {"POSTHOG_CLI_API_KEY": "key", "POSTHOG_CLI_PROJECT_ID": "1",
                   "POSTHOG_CLI_HOST": f"http://127.0.0.1:{server.server_port}"}
            out = io.StringIO()
            with mock.patch.dict(os.environ, env), mock.patch.object(posthog_symbols, "debug_data") as packed, \
                    redirect_stdout(out):
                self.assertEqual(posthog_symbols.main([scratch, "--dwarf-reduce", sys.executable]), 0)
        packed.assert_not_called()
        self.assertIn("hikarisub.debug: already there", out.getvalue())

    @unittest.skipUnless(all(map(shutil.which, ("g++", "objcopy"))) and posthog_symbols.DWARF_REDUCE.is_file(),
                         "needs g++, objcopy and a built dwarf-reduce")
    def test_the_uploaded_copy_keeps_only_what_cymbal_reads_and_the_build_id(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            for name in ("a", "b"):
                (root / f"{name}.cpp").write_text("#include <map>\n#include <string>\n#include <vector>\n"
                                                  f"std::map<std::string, std::vector<int>> {name}_table;\n"
                                                  f"int {name}() {{ return int({name}_table.size()); }}\n")
            (root / "main.cpp").write_text("int a(); int b(); int main() { return a() + b(); }\n")
            subprocess.run(["g++", "-g", "-O2", "-Wl,--build-id", "a.cpp", "b.cpp", "main.cpp", "-o", "program"],
                           cwd=root, check=True)
            subprocess.run(["objcopy", "--only-keep-debug", "--compress-debug-sections=zlib", "program",
                            "program.debug"], cwd=root, check=True)
            subprocess.run(["objcopy", "--decompress-debug-sections", "--remove-section", ".debug_loclists",
                            "program.debug", "plain.debug"], cwd=root, check=True)
            data = posthog_symbols.debug_data(root / "program.debug")
            (root / "uploaded.debug").write_bytes(data)
            sections = subprocess.run(["readelf", "-S", "-W", "uploaded.debug"], cwd=root, capture_output=True,
                                      text=True, check=True).stdout
            original = posthog_symbols.elf_debug_id((root / "program").read_bytes())
            plain_size = (root / "plain.debug").stat().st_size
        self.assertEqual(posthog_symbols.elf_debug_id(data), original)
        self.assertNotIn(".debug_loclists", sections)
        self.assertNotIn(".debug_aranges", sections)
        self.assertIn(".debug_line", sections)
        self.assertLess(len(data), plain_size)


class Limits(unittest.TestCase):
    def dry_run(self, names, *flags, packed=b"x" * 100):
        with tempfile.TemporaryDirectory() as scratch:
            for i, name in enumerate(names):
                (Path(scratch) / name).write_bytes(elf_with_build_id(bytes([i + 1]) * 20))
            out = io.StringIO()
            with mock.patch.object(posthog_symbols, "debug_data", return_value=b"debug"), \
                    mock.patch.object(posthog_symbols, "container", return_value=packed), \
                    mock.patch.object(shutil, "which", return_value="/bin/true"), redirect_stdout(out):
                code = posthog_symbols.main([scratch, "--dry-run", *flags])
        return code, out.getvalue()

    def test_a_skipped_main_binary_is_an_error_and_a_helper_a_warning(self):
        with mock.patch.object(posthog_symbols, "MAX_UPLOAD", 10):
            code, out = self.dry_run(["hikarisub.debug", "hikari-helper.debug"])
        self.assertEqual(code, 1)
        self.assertIn("::error::hikarisub.debug packs to 100 bytes, over PostHog's 10; skipped", out)
        self.assertIn("::warning::hikari-helper.debug packs to 100 bytes", out)

    def test_the_dry_run_fails_when_the_main_binary_packs_above_its_budget(self):
        code, out = self.dry_run(["hikarisub.debug", "hikari-helper.debug"], "--fail-above", "50")
        self.assertEqual(code, 1)
        self.assertIn("::error::hikarisub.debug packs to 100 bytes, over the 50 the release allows", out)
        self.assertNotIn("hikari-helper.debug packs", out)
        self.assertEqual(self.dry_run(["hikarisub.debug"], "--fail-above", "100")[0], 0)

    def test_the_main_binary_warns_before_it_reaches_a_limit(self):
        names = ["hikarisub.debug", "hikari-helper.debug"]
        with mock.patch.object(posthog_symbols, "MAX_UPLOAD", 117):
            code, out = self.dry_run(names)
        self.assertEqual(code, 0)
        self.assertIn("::warning::hikarisub.debug packs to 100 bytes, 85 % of the 117 PostHog takes", out)
        self.assertNotIn("hikari-helper.debug packs", out)
        with mock.patch.object(posthog_symbols, "MAX_UPLOAD", 118):
            self.assertNotIn("::warning::", self.dry_run(names)[1])

    def test_a_set_cymbal_cannot_unpack_is_skipped(self):
        with mock.patch.object(posthog_symbols, "MAX_PAYLOAD", 10):
            code, out = self.dry_run(["hikarisub.debug"])
        self.assertEqual(code, 1)
        self.assertRegex(out, r"::error::hikarisub.debug unpacks to \d+ bytes, over cymbal's 10; skipped")


class Symbolize(unittest.TestCase):
    def test_reads_frames_with_and_without_debug_ids(self):
        record = ("hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism signal\n"
                  "frame hikarisub 0x1316e0 0x400000 1251dbf9-ff35-761a-90ff-786534e30872\n"
                  "frame HikariSub.exe 0x14420 0x7ff6a0000000 23d051e4-93db-40b7-8ab2-7072163144b9-1\n"
                  "frame other 0x4d2a0\n")
        stacks, version = symbolize.parse(record)
        self.assertEqual(stacks, {symbolize.MAIN: [("hikarisub", 0x1316E0), ("HikariSub.exe", 0x14420),
                                                   ("other", 0x4D2A0)]})
        self.assertEqual(version, "0.1.0")

    def test_freeze_keeps_the_render_thread_apart(self):
        record = ("hikari-crash 1\nversion 0.1.0\ntype APP_HANG\nmechanism watchdog\nseconds 11\n"
                  "frame Qt6Core.dll 0x8263e\nrender-frame Qt6Quick.dll 0x10\nrender-frame d3d11.dll 0x20\n")
        stacks, _ = symbolize.parse(record)
        self.assertEqual(stacks, {symbolize.MAIN: [("Qt6Core.dll", 0x8263E)],
                                  symbolize.RENDER: [("Qt6Quick.dll", 0x10), ("d3d11.dll", 0x20)]})
        report = ("Freeze\n  The window did not respond for 11 s, 0.1.0\n  Main thread:\n  #0  Qt6Core.dll        +0x8263e\n"
                  "  Render thread:\n  #0  Qt6Quick.dll       +0x10\n")
        stacks, version = symbolize.parse(report)
        self.assertEqual(stacks, {symbolize.MAIN: [("Qt6Core.dll", 0x8263E)], symbolize.RENDER: [("Qt6Quick.dll", 0x10)]})
        self.assertEqual(version, "0.1.0")
        event = {"properties": {"crashed_version": "0.1.0", "$exception_list": [
            {"type": "APP_HANG", "stacktrace": {"frames": [{"module": "Qt6Core.dll", "offset": "0x8263e"}]}},
            {"type": "APP_HANG_RENDER_THREAD", "stacktrace": {"frames": [{"module": "d3d11.dll", "offset": "0x20"}]}}]}}
        stacks, _ = symbolize.parse(json.dumps(event))
        self.assertEqual(stacks, {symbolize.MAIN: [("Qt6Core.dll", 0x8263E)], symbolize.RENDER: [("d3d11.dll", 0x20)]})

    def test_a_rust_panic_record_reads_like_a_crash(self):
        record = ("hikari-crash 1\nversion 0.1.0\ntype RUST_PANIC\nmechanism panic\n"
                  "frame hikarisub 0x1316e0 0x400000 1251dbf9-ff35-761a-90ff-786534e30872\n")
        stacks, version = symbolize.parse(record)
        self.assertEqual(stacks, {symbolize.MAIN: [("hikarisub", 0x1316E0)]})
        self.assertEqual(version, "0.1.0")

    def test_downloads_the_symbols_of_the_reports_processor(self):
        system = "System\n  HikariSub 0.1.0 (stable) · {}\n  {} · {} · GPUI 0.2 · 1 screen(s) at 1x · layout default\n"
        crash = "Crash\n  SIGSEGV (signal) in 0.1.0\n  #0  {}   +0x10\n\n"
        event = {"properties": {"crashed_version": "0.1.0", "arch": "arm64", "$exception_list": [
            {"type": "SIGSEGV", "stacktrace": {"frames": [{"module": "hikarisub", "offset": "0x10"}]}}]}}
        record = "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nframe hikarisub 0x10\n"
        for text, extra, wanted in (
            (crash.format("hikarisub") + system.format("deb", "Ubuntu 26.04", "arm64"), [],
             "hikarisub-symbols-0.1.0-linux-aarch64.tar.xz"),
            (crash.format("hikarisub") + system.format("deb", "Ubuntu 26.04", "x86_64"), [],
             "hikarisub-symbols-0.1.0-linux-x86_64.tar.xz"),
            (crash.format("HikariSub.exe") + system.format("setup", "Windows 11", "arm64"), [],
             "HikariSub-0.1.0-windows-arm64-symbols.zip"),
            (json.dumps(event), [], "hikarisub-symbols-0.1.0-linux-aarch64.tar.xz"),
            (record, ["--arch", "x86_64"], "hikarisub-symbols-0.1.0-linux-x86_64.tar.xz"),
            (record, [], None),
        ):
            with self.subTest(wanted=wanted), tempfile.TemporaryDirectory() as d:
                report = Path(d, "report.txt")
                report.write_text(text, encoding="utf-8")
                asked = []

                def gh(args, **_):
                    asked.append(args[args.index("--pattern") + 1])
                    raise subprocess.CalledProcessError(1, args)

                with (mock.patch.dict(os.environ, {"XDG_CACHE_HOME": d}), mock.patch("subprocess.run", gh),
                      mock.patch.object(sys, "argv", ["symbolize.py", str(report), *extra]),
                      self.assertRaises(subprocess.CalledProcessError if wanted else SystemExit)):
                    symbolize.main()
                self.assertEqual(asked, [wanted] if wanted else [])

    @unittest.skipUnless(shutil.which("rustc") and (shutil.which("llvm-symbolizer") if os.name == "nt" else
                                                    shutil.which("nm") and (shutil.which("llvm-symbolizer") or
                                                                            shutil.which("addr2line"))),
                         "needs rustc and llvm-symbolizer, or rustc, nm and addr2line off Windows")
    def test_a_rust_frame_symbolizes_to_its_path(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "main.rs").write_text(
                "mod parser {\n    #[inline(never)]\n    pub fn read_frame(bytes: &[u8]) -> usize {\n"
                "        bytes.iter().filter(|b| **b == b'H').count()\n    }\n}\n"
                "#[cfg(windows)]\nunsafe extern \"C\" {\n    static __ImageBase: u8;\n}\n"
                "fn main() {\n    println!(\"{}\", parser::read_frame(std::env::args().next().unwrap().as_bytes()));\n"
                "    #[cfg(windows)]\n    println!(\"{:x}\", (parser::read_frame as fn(&[u8]) -> usize) as usize"
                " - (&raw const __ImageBase) as usize);\n}\n")
            program = "program.exe" if os.name == "nt" else "program"
            subprocess.run(["rustc", "--edition=2024", "-Copt-level=2", "-Cdebuginfo=2", "-o", program, "main.rs"],
                           cwd=root, check=True)
            if os.name == "nt":
                # An MSVC binary keeps its symbols in the PDB, which nm cannot read; the program prints the RVA.
                printed = subprocess.run([str(root / program)], capture_output=True, text=True, check=True).stdout
                offset = int(printed.split()[-1], 16)
            else:
                names = subprocess.run(["nm", "-C", str(root / program)], capture_output=True, text=True,
                                       check=True).stdout
                address = next(int(line.split()[0], 16) for line in names.splitlines()
                               if "parser::read_frame" in line)
                offset = address - symbolize.first_load_vaddr(root / program)
            out = io.StringIO()
            resolved = symbolize.symbolize([(program, offset)], root, out)
        self.assertEqual(resolved, 1, out.getvalue())
        self.assertIn("parser::read_frame", out.getvalue())
        self.assertIn("main.rs:", out.getvalue())

if __name__ == "__main__":
    unittest.main()
