#!/usr/bin/env python3
"""Unit tests for Linux Cargo packaging helpers and manifests.

  python3 -B tests/tools/packaging_tests.py
"""
from __future__ import annotations

import importlib.util
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import yaml

TREE = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(TREE / "packaging"))
import language_data  # noqa: E402
import notices  # noqa: E402


def load_module(name: str, rel_path: str):
    spec = importlib.util.spec_from_file_location(name, TREE / rel_path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


RENDER_DESKTOP = load_module("render_desktop", "packaging/linux/render-desktop.py")
STAGE_PAYLOAD = load_module("stage_payload", "packaging/linux/stage-payload.py")
CHECK_HELPERS = load_module("check_helpers", "tests/packaging/check-helpers.py")
PACK_DOCS = load_module("pack_docs_zip", "packaging/linux/pack-docs-zip.py")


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


class LinuxPackagingTests(unittest.TestCase):
    def test_render_desktop_fills_placeholders_for_prerelease_and_stable(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_pre = Path(td) / "pre"
            desktop, metainfo = RENDER_DESKTOP.render_files(
                "0.1.0-beta.7", out_pre, exec_cmd="hikarisub", release_date="2026-12-11"
            )
            desktop_text = desktop.read_text(encoding="utf-8")
            metainfo_text = metainfo.read_text(encoding="utf-8")
            self.assertIn("Exec=hikarisub %u", desktop_text)
            self.assertIn("text/x-ssa;application/x-subrip;text/x-microdvd;text/x-hikarisub-source;application/x-hikarisub-session;", desktop_text)
            self.assertIn("x-scheme-handler/hikarisub;", desktop_text)
            self.assertIn("[Desktop Action open-folder]", desktop_text)
            self.assertNotIn("@HIKARISUB_", desktop_text)
            self.assertIn('version="0.1.0-beta.7" date="2026-12-11" type="development"', metainfo_text)
            self.assertNotIn("@HIKARISUB_", metainfo_text)

            out_stable = Path(td) / "stable"
            _, stable_meta = RENDER_DESKTOP.render_files(
                "0.1.0", out_stable, exec_cmd="hikarisub", release_date="2026-12-11"
            )
            self.assertIn('version="0.1.0" date="2026-12-11" type="stable"', stable_meta.read_text(encoding="utf-8"))

            with self.assertRaises(ValueError):
                RENDER_DESKTOP.render_files("0.1.0+meta", Path(td) / "bad", release_date="2026-12-11")

    def test_release_date_comes_from_a_commit_or_fails(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            env = {
                "PATH": os.environ["PATH"],
                "GIT_CONFIG_NOSYSTEM": "1",
                "HOME": td,
                "GIT_AUTHOR_NAME": "t",
                "GIT_AUTHOR_EMAIL": "t@example.com",
                "GIT_COMMITTER_NAME": "t",
                "GIT_COMMITTER_EMAIL": "t@example.com",
                "GIT_COMMITTER_DATE": "2026-12-11T12:00:00Z",
                "GIT_TEST_ASSUME_DIFFERENT_OWNER": "1",
            }
            subprocess.run(["git", "init", "-q", str(repo)], check=True, env=env)
            with mock.patch.dict(os.environ, env, clear=True):
                with self.assertRaises(subprocess.CalledProcessError):
                    RENDER_DESKTOP.git_commit_date(repo)
                subprocess.run(
                    ["git", "-c", f"safe.directory={repo.resolve()}", "-C", str(repo),
                     "commit", "-q", "--allow-empty", "-m", "release"],
                    check=True,
                )
                self.assertEqual(RENDER_DESKTOP.git_commit_date(repo), "2026-12-11")

    def test_stage_payload_stages_binaries_licenses_and_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            bin_dir = root / "target"
            bin_dir.mkdir()
            for name in ("hikarisub", "hikari-media-helper", "hikari-plugin-host", "hikari-lua-helper"):
                p = bin_dir / name
                p.write_bytes(b"\x7fELFfake")
                p.chmod(0o755)
            native_mod = bin_dir / "automation-native" / "BM" / "BadMutex" / "libBadMutex.so"
            native_mod.parent.mkdir(parents=True)
            native_mod.write_bytes(b"\x7fELFmod")
            vcpkg = root / "vcpkg"
            for pkg in (*STAGE_PAYLOAD.REQUIRED_VCPKG_LICENSES, "dav1d"):
                c = vcpkg / "share" / pkg / "copyright"
                c.parent.mkdir(parents=True)
                c.write_text(f"{pkg} license\n", encoding="utf-8")

            addon = root / "libhikari_webview.so"
            addon.write_bytes(b"\x7fELFaddon")
            vsfm = root / "vsfiltermod"
            vsfm.mkdir()
            (vsfm / "vsfiltermod.so").write_bytes(b"\x7fELFvsfm")
            (vsfm / "LICENSE").write_text("GPL\n", encoding="utf-8")
            language = fake_language_data("linux-x86_64", root, vcpkg)
            rust_notices = fake_rust_notices(root)
            out = root / "tree"
            bundled = STAGE_PAYLOAD.stage_payload(
                bin_dir, out, language, rust_notices, vcpkg_prefix=vcpkg, webview_addon=addon, vsfiltermod=vsfm
            )
            self.assertIn("hikarisub", bundled)
            self.assertIn("hikari-media-helper", bundled)
            self.assertIn("hikari-plugin-host", bundled)
            self.assertIn("hikari-lua-helper", bundled)
            self.assertIn("libhikari_webview.so", bundled)
            self.assertIn("automation-native/BM/BadMutex/libBadMutex.so", bundled)
            self.assertIn("bundled-files.sha256", bundled)
            self.assertIn("LICENSE", bundled)
            self.assertIn("licenses/hikari-ffms2/LICENSE", bundled)
            self.assertIn("licenses/ffmpeg/LICENSE", bundled)
            self.assertIn("licenses/zlib/LICENSE", bundled)
            self.assertIn("licenses/dav1d/LICENSE", bundled)
            self.assertIn("licenses/luajit/LICENSE", bundled)
            self.assertIn("licenses/pcre2/LICENSE", bundled)
            self.assertIn("Csri/vsfiltermod.so", bundled)
            self.assertIn("licenses/vsfiltermod/LICENSE", bundled)
            self.assertIn("licenses/vsfiltermod/CSRI.txt", bundled)
            self.assertFalse((out / "Csri/vsfiltermod.so").stat().st_mode & stat.S_IXUSR)
            self.assertTrue((out / "hikarisub").stat().st_mode & stat.S_IXUSR)
            self.assertTrue((out / "hikari-lua-helper").stat().st_mode & stat.S_IXUSR)
            self.assertFalse((out / "libhikari_webview.so").stat().st_mode & stat.S_IXUSR)
            self.assertFalse((out / "automation-native/BM/BadMutex/libBadMutex.so").stat().st_mode & stat.S_IXUSR)
            self.assertIn("20 dictionary files", CHECK_HELPERS.check_bundled_automation(out))
            CHECK_HELPERS.check_notices(out)
            for name in ("ill-clipper2/LICENSE", "rust/THIRD-PARTY.txt"):
                notice = out / "licenses" / name
                kept = notice.read_bytes()
                notice.unlink()
                with self.assertRaisesRegex(RuntimeError, notice.name):
                    CHECK_HELPERS.check_notices(out)
                notice.write_bytes(kept)
            self.assertEqual(
                (out / "bundled-files.txt").read_text(encoding="utf-8").splitlines(),
                bundled,
            )

            for path in (
                "Dictionary/pl.dic",
                "Dictionary/ru_RU.dic",
                "Dictionary/id_ID.dic",
                "Dictionary/vi_VN.dic",
                "Dictionary/pt_BR.dic",
                "Dictionary/pt_PT.dic",
                "Dictionary/unidic-lite/sys.dic",
                "licenses/dictionaries/ta_IN/COPYING",
                "licenses/dictionaries/ru_RU/README_ru_RU.txt",
                "licenses/dictionaries/id_ID/LICENSE-dict",
                "licenses/dictionaries/vi_VN/LICENSES-en.txt",
                "licenses/dictionaries/pt_BR/README_pt_BR.txt",
                "licenses/dictionaries/pt_PT/LICENSES.txt",
                "licenses/mecab/LICENSE",
                "licenses/unidic/LICENSE",
                "licenses/harper/LICENSE",
                "licenses/harper/THIRD-PARTY.txt",
            ):
                self.assertIn(path, bundled)
            self.assertTrue((out / "harper-ls").stat().st_mode & stat.S_IXUSR)

            for lost in (
                language / "Dictionary/th_TH.aff",
                language / "harper-ls",
                vcpkg / "share/hikari-unidic-lite/dicdir/sys.dic",
                vcpkg / "share/ffmpeg/copyright",
                rust_notices / "THIRD-PARTY.txt",
            ):
                kept = lost.read_bytes()
                lost.unlink()
                with self.assertRaisesRegex(RuntimeError, lost.name):
                    STAGE_PAYLOAD.stage_payload(bin_dir, root / "missing", language, rust_notices, vcpkg_prefix=vcpkg)
                lost.write_bytes(kept)

            arm64_lang = fake_language_data("linux-aarch64", root / "arm64-lang", vcpkg)
            arm64_bundled = STAGE_PAYLOAD.stage_payload(
                bin_dir,
                root / "tree-arm64",
                arm64_lang,
                rust_notices,
                vcpkg_prefix=vcpkg,
                webview_addon=addon,
                vsfiltermod=vsfm,
                arch="aarch64",
            )
            self.assertIn("harper-ls", arm64_bundled)
            self.assertIn("Csri/vsfiltermod.so", arm64_bundled)

    def test_rust_notices_follow_shipped_programs_and_need_a_text(self) -> None:
        tree = "0app v1.0.0 (/src/app)\n1shared v2.0.0\n2deep v3.0.0\n\n0bench v1.0.0 (/b)\n1only-bench v1.0.0\n1shared v2.0.0 (*)\n"
        self.assertEqual(
            notices.reachable(tree, ("app",)), {("app", "1.0.0"), ("shared", "2.0.0"), ("deep", "3.0.0")}
        )
        with self.assertRaisesRegex(RuntimeError, "renamed"):
            notices.reachable(tree, ("app", "renamed"))

        with tempfile.TemporaryDirectory() as td:
            folder = Path(td) / "crate"
            folder.mkdir()
            crate = {
                "name": "no-text",
                "version": "1.0.0",
                "license": "MIT",
                "license_file": None,
                "repository": "https://example.invalid/no-text",
                "manifest_path": str(folder / "Cargo.toml"),
            }
            with self.assertRaisesRegex(RuntimeError, "no-text"):
                notices.notices([crate], [crate], Path(td))
            (folder / "LICENSE-MIT").write_text("The text\n", encoding="utf-8")
            self.assertIn("The text", notices.notices([crate], [crate], Path(td)))

    def test_flatpak_manifest_is_valid_and_declares_gpui_permissions(self) -> None:
        manifest_path = TREE / "packaging/linux/flatpak/io.github.altqx.HikariSub.yaml"
        data = yaml.safe_load(manifest_path.read_text(encoding="utf-8"))
        self.assertEqual(data["id"], "io.github.altqx.HikariSub")
        self.assertEqual(data["runtime"], "org.gnome.Platform")
        self.assertEqual(data["runtime-version"], "48")
        self.assertEqual(data["sdk"], "org.gnome.Sdk")
        self.assertEqual(data["command"], "hikarisub")
        args = set(data["finish-args"])
        for expected in ("--share=network", "--socket=wayland", "--socket=fallback-x11", "--device=dri", "--socket=pulseaudio"):
            self.assertIn(expected, args)
        bus_access = {arg for arg in args if "-name=" in arg or "-bus" in arg}
        self.assertEqual(
            bus_access,
            {"--talk-name=org.freedesktop.Notifications", "--talk-name=org.freedesktop.secrets"},
        )
        cmds = "\n".join(data["modules"][0]["build-commands"])
        self.assertIn("package-kind.txt", cmds)
        self.assertIn("flatpak", cmds)

    def test_host_libs_and_distro_maps_cover_vulkan_and_gpui_sonames(self) -> None:
        host_libs = (TREE / "packaging/linux/appimage/host-libs.txt").read_text(encoding="utf-8")
        self.assertIn("libvulkan.so*", host_libs)
        for map_name in ("deps-arch.map", "deps-deb.map"):
            text = (TREE / "packaging/linux" / map_name).read_text(encoding="utf-8")
            for soname in ("libxcb.so.1", "libxkbcommon.so.0", "libxkbcommon-x11.so.0", "libvulkan.so.1"):
                self.assertIn(soname, text, f"{soname} missing in {map_name}")
        deb_map = (TREE / "packaging/linux/deps-deb.map").read_text(encoding="utf-8")
        self.assertIn("recommends libwebkit2gtk-4.1-0", deb_map)
        rpm_map = (TREE / "packaging/linux/deps-rpm.map").read_text(encoding="utf-8")
        self.assertIn("recommends libwebkit2gtk-4.1.so.0()(64bit)", rpm_map)
        arch_map = (TREE / "packaging/linux/deps-arch.map").read_text(encoding="utf-8")
        self.assertIn("optdepends webkit2gtk-4.1:", arch_map)
        self.assertIn("optdepends gtk3:", arch_map)

    def test_check_helpers_handshakes_and_timeout_cleanup(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            media = root / "hikari-media-helper"
            media.write_text(
                "#!/usr/bin/env python3\n"
                "import struct, sys\n"
                "hdr = struct.Struct('<4sIHHQQQ')\n"
                "name = b'hikari-media-helper'\n"
                f"version = {CHECK_HELPERS.protocol_version('media-protocol')}\n"
                "sys.stdout.buffer.write(hdr.pack(b'HKRI', len(name), 1, version, 0, 0, 0) + name)\n"
                "sys.stdout.buffer.flush()\n"
                "data = sys.stdin.buffer.read(hdr.size)\n"
                "magic, length, kind, *_ = hdr.unpack(data)\n"
                "sys.exit(0 if (magic == b'HKRI' and kind == 2 and length == 0) else 3)\n",
                encoding="utf-8",
            )
            media.chmod(0o755)

            plugin = root / "hikari-plugin-host"
            plugin.write_text(
                "#!/usr/bin/env python3\n"
                "import json, struct, sys\n"
                "if sys.argv[1:] != ['--serve']:\n"
                "    sys.exit(2)\n"
                "hdr = struct.Struct('<4sIHHQQQ')\n"
                "raw = sys.stdin.buffer.read(hdr.size)\n"
                "magic, length, kind, code, sess, run, req = hdr.unpack(raw)\n"
                "payload = json.loads(sys.stdin.buffer.read(length).decode())\n"
                "assert magic == b'HKRI' and kind == 10 and payload == {'op': 'shutdown'}\n"
                "reply = json.dumps({'ok': True, 'result': {}}).encode()\n"
                "sys.stdout.buffer.write(hdr.pack(b'HKRI', len(reply), 14, 0, sess, run, req) + reply)\n"
                "sys.stdout.buffer.flush()\n",
                encoding="utf-8",
            )
            plugin.chmod(0o755)

            lua = root / "hikari-lua-helper"
            lua.write_text(
                "#!/usr/bin/env python3\n"
                "import struct, sys\n"
                "hdr = struct.Struct('<4sIHHQQQ')\n"
                "name = b'hikari-lua-helper'\n"
                f"version = {CHECK_HELPERS.protocol_version('lua-protocol')}\n"
                "sys.stdout.buffer.write(hdr.pack(b'HKRI', len(name), 1, version, 0, 0, 0) + name)\n"
                "sys.stdout.buffer.flush()\n"
                "data = sys.stdin.buffer.read(hdr.size)\n"
                "magic, length, kind, *_ = hdr.unpack(data)\n"
                "sys.exit(0 if (magic == b'HKRI' and kind == 2 and length == 0) else 3)\n",
                encoding="utf-8",
            )
            lua.chmod(0o755)
            script = root / "Automation" / "automation" / "Autoload" / "sample.lua"
            script.parent.mkdir(parents=True)
            script.write_text("-- sample\n", encoding="utf-8")
            import hashlib

            digest = hashlib.sha256(script.read_bytes()).hexdigest()
            (root / "bundled-files.sha256").write_text(
                f"{digest} Automation/automation/Autoload/sample.lua\n",
                encoding="utf-8",
            )
            mod = root / "automation-native" / "BM" / "BadMutex" / "libBadMutex.so"
            mod.parent.mkdir(parents=True)
            mod.write_bytes(b"\x7fELFmod")

            for name in CHECK_HELPERS.NOTICES:
                notice = root / "licenses" / name
                notice.parent.mkdir(parents=True, exist_ok=True)
                notice.write_text(name, encoding="utf-8")

            results = CHECK_HELPERS.check_helpers(root, helpers=("media", "plugin", "lua"), timeout=5.0)
            self.assertEqual(len(results), 5)
            self.assertRegex(results[0], r"^hikari-media-helper: HELLO v\d+ / WELCOME OK")
            self.assertIn("hikari-plugin-host: --serve shutdown handshake OK", results[1])
            self.assertRegex(results[2], r"^hikari-lua-helper: HELLO v\d+ / WELCOME OK")
            self.assertIn("bundled-files.sha256 OK (1 scripts, 0 dictionary files, 1 native modules)", results[3])

            script.write_text("-- tampered\n", encoding="utf-8")
            with self.assertRaisesRegex(RuntimeError, "sha256 mismatch"):
                CHECK_HELPERS.check_bundled_automation(root)

            hung = root / "hikari-media-helper"
            hung.write_text(
                "#!/usr/bin/env python3\nimport time\ntime.sleep(30)\n",
                encoding="utf-8",
            )
            hung.chmod(0o755)
            started = time.monotonic()
            with self.assertRaisesRegex(RuntimeError, "timed out"):
                CHECK_HELPERS.check_helpers(root, helpers=("media",), timeout=0.2)
            self.assertLess(time.monotonic() - started, 2.0)

    def test_shell_scripts_parse_cleanly(self) -> None:
        for rel in (
            "packaging/linux/make-packages.sh",
            "packaging/linux/make-flatpak.sh",
            "packaging/linux/check-payload.sh",
            "packaging/linux/appimage/AppRun",
            "tools/release/host-sonames.sh",
            "tests/packaging/linux/container-test.sh",
            "tests/packaging/linux/aur-test.sh",
        ):
            proc = subprocess.run(["bash", "-n", str(TREE / rel)], capture_output=True, text=True)
            self.assertEqual(proc.returncode, 0, f"{rel}: {proc.stderr}")

    def test_host_sonames_skips_optional_webview_addon(self) -> None:
        if not Path("/bin/sh").exists() or not Path("/usr/bin/readelf").exists():
            self.skipTest("requires /bin/sh and readelf")
        with tempfile.TemporaryDirectory() as tmp:
            tree = Path(tmp) / "payload"
            tree.mkdir()
            shutil.copy2("/bin/sh", tree / "libhikari_webview.so")
            proc = subprocess.run(
                [str(TREE / "tools/release/host-sonames.sh"), str(tree)],
                capture_output=True,
                text=True,
                check=True,
            )
            self.assertEqual(proc.stdout.strip(), "")

    def test_pack_docs_zip_validates_and_writes_deterministic_archive(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            docs = root / "docs"
            docs.mkdir()
            meta = {
                "schema": 1,
                "application": "HikariSub",
                "version": "0.1.0-beta.7",
                "commit": "0" * 40,
                "site": "https://hikarisub.org",
                "api": 1,
                "files": list(PACK_DOCS.DOCS_FILES[1:]),
            }
            (docs / "meta.json").write_text(json.dumps(meta) + "\n", encoding="utf-8")
            for name in ("commands.json", "settings.json", "guide-links.json", "api.json"):
                (docs / name).write_text("{}\n", encoding="utf-8")
            (docs / "api.md").write_text("# API\n", encoding="utf-8")
            (docs / "hikari.lua").write_text("---@meta\n", encoding="utf-8")
            (docs / "hikari.d.ts").write_text("export {};\n", encoding="utf-8")

            zip1 = root / "out" / "hikarisub-docs-0.1.0-beta.7.zip"
            zip2 = root / "out" / "hikarisub-docs-0.1.0-beta.7-again.zip"
            members = PACK_DOCS.pack_docs_zip(docs, zip1, expected_version="0.1.0-beta.7")
            PACK_DOCS.pack_docs_zip(docs, zip2, expected_version="0.1.0-beta.7")
            self.assertEqual(members, list(PACK_DOCS.DOCS_FILES))
            self.assertEqual(zip1.read_bytes(), zip2.read_bytes())

            with zipfile.ZipFile(zip1, "r") as zf:
                self.assertEqual(zf.namelist(), list(PACK_DOCS.DOCS_FILES))
                self.assertEqual(json.loads(zf.read("meta.json").decode("utf-8"))["version"], "0.1.0-beta.7")

            with self.assertRaisesRegex(RuntimeError, "does not match expected"):
                PACK_DOCS.pack_docs_zip(docs, zip1, expected_version="0.1.0-beta.8")

            (docs / "api.json").write_text("{bad json", encoding="utf-8")
            with self.assertRaisesRegex(RuntimeError, "invalid JSON"):
                PACK_DOCS.pack_docs_zip(docs, zip1, expected_version="0.1.0-beta.7")
            (docs / "api.json").write_text("{}\n", encoding="utf-8")

            (docs / "hikari.lua").unlink()
            (docs / "hikari.lua").symlink_to(docs / "api.md")
            with self.assertRaisesRegex(RuntimeError, "missing or symlink"):
                PACK_DOCS.pack_docs_zip(docs, zip1, expected_version="0.1.0-beta.7")


if __name__ == "__main__":
    unittest.main()
