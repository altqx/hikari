#!/usr/bin/env python3
"""Unit tests for Linux Cargo packaging helpers and manifests.

  python3 -B tests/tools/packaging_tests.py
"""
from __future__ import annotations

import importlib.util
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml

TREE = Path(__file__).resolve().parents[2]


def load_module(name: str, rel_path: str):
    spec = importlib.util.spec_from_file_location(name, TREE / rel_path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


RENDER_DESKTOP = load_module("render_desktop", "packaging/linux/render-desktop.py")
STAGE_PAYLOAD = load_module("stage_payload", "packaging/linux/stage-payload.py")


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
            self.assertIn("text/x-ssa;application/x-subrip;text/x-microdvd;application/x-hikarisub-session;", desktop_text)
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

    def test_stage_payload_stages_binaries_licenses_and_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            bin_dir = root / "target"
            bin_dir.mkdir()
            for name in ("hikarisub", "hikari-media-helper"):
                p = bin_dir / name
                p.write_bytes(b"\x7fELFfake")
                p.chmod(0o755)
            vcpkg = root / "vcpkg"
            for pkg in ("hikari-ffms2", "ffmpeg", "zlib", "dav1d"):
                c = vcpkg / "share" / pkg / "copyright"
                c.parent.mkdir(parents=True)
                c.write_text(f"{pkg} license\n", encoding="utf-8")

            out = root / "tree"
            bundled = STAGE_PAYLOAD.stage_payload(bin_dir, out, vcpkg_prefix=vcpkg)
            self.assertIn("hikarisub", bundled)
            self.assertIn("hikari-media-helper", bundled)
            self.assertIn("LICENSE", bundled)
            self.assertIn("licenses/hikari-ffms2/LICENSE", bundled)
            self.assertIn("licenses/ffmpeg/LICENSE", bundled)
            self.assertIn("licenses/zlib/LICENSE", bundled)
            self.assertIn("licenses/dav1d/LICENSE", bundled)
            self.assertTrue((out / "hikarisub").stat().st_mode & stat.S_IXUSR)
            self.assertEqual(
                (out / "bundled-files.txt").read_text(encoding="utf-8").splitlines(),
                bundled,
            )

            (vcpkg / "share/ffmpeg/copyright").unlink()
            with self.assertRaises(RuntimeError):
                STAGE_PAYLOAD.stage_payload(bin_dir, root / "missing", vcpkg_prefix=vcpkg)

    def test_flatpak_manifest_is_valid_and_declares_gpui_permissions(self) -> None:
        manifest_path = TREE / "packaging/linux/flatpak/io.github.altqx.HikariSub.yaml"
        data = yaml.safe_load(manifest_path.read_text(encoding="utf-8"))
        self.assertEqual(data["id"], "io.github.altqx.HikariSub")
        self.assertEqual(data["runtime"], "org.freedesktop.Platform")
        self.assertEqual(data["command"], "hikarisub")
        args = set(data["finish-args"])
        for expected in ("--socket=wayland", "--socket=fallback-x11", "--device=dri", "--socket=pulseaudio"):
            self.assertIn(expected, args)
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

    def test_shell_scripts_parse_cleanly(self) -> None:
        for rel in (
            "packaging/linux/make-packages.sh",
            "packaging/linux/make-flatpak.sh",
            "packaging/linux/check-payload.sh",
            "packaging/linux/appimage/AppRun",
        ):
            proc = subprocess.run(["bash", "-n", str(TREE / rel)], capture_output=True, text=True)
            self.assertEqual(proc.returncode, 0, f"{rel}: {proc.stderr}")


if __name__ == "__main__":
    unittest.main()
