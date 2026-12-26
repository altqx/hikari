#!/usr/bin/env python3
from __future__ import annotations

import hashlib
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def load_module(name: str, rel_path: str):
    spec = importlib.util.spec_from_file_location(name, ROOT / rel_path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


ASSET = load_module("asset_source", "tools/sdk/asset-source.py")
PROVISION = load_module("provision_vcpkg", "tools/sdk/provision-vcpkg.py")


class AssetSourceTests(unittest.TestCase):
    def test_gnu_url_adds_mirrors_and_fallback_with_short_first_timeout(self) -> None:
        sha = "A" * 128
        urls, first_timeout = ASSET.candidate_urls(
            "https://ftp.gnu.org/gnu/autoconf/autoconf-2.72.tar.xz", sha
        )
        self.assertEqual(first_timeout, 30)
        self.assertEqual(urls[0], "https://ftp.gnu.org/gnu/autoconf/autoconf-2.72.tar.xz")
        self.assertIn("https://mirrors.kernel.org/gnu/autoconf/autoconf-2.72.tar.xz", urls)
        self.assertIn("https://fossies.org/linux/privat/autoconf-2.72.tar.xz", urls)
        self.assertEqual(urls[-1], f"{ASSET.MIRROR_BASE}/{'a' * 128}")

    def test_non_gnu_url_uses_long_timeout_and_fallback(self) -> None:
        sha = "0123" * 32
        urls, first_timeout = ASSET.candidate_urls("https://example.invalid/foo.tar.gz", sha)
        self.assertEqual(first_timeout, 600)
        self.assertEqual(urls, ["https://example.invalid/foo.tar.gz", f"{ASSET.MIRROR_BASE}/{sha}"])

    def test_download_verified_accepts_matching_sha512_and_rejects_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            src = tmp_path / "payload.bin"
            payload = b"hikari-vcpkg-asset-test"
            src.write_bytes(payload)
            digest = hashlib.sha512(payload).hexdigest()

            dst = tmp_path / "out.bin"
            chosen = ASSET.download_verified(src.as_uri(), digest, dst)
            self.assertEqual(chosen, src.as_uri())
            self.assertEqual(dst.read_bytes(), payload)

            bad_dst = tmp_path / "bad.bin"
            old_base = ASSET.MIRROR_BASE
            ASSET.MIRROR_BASE = (tmp_path / "missing-mirror").as_uri()
            try:
                with self.assertRaises(RuntimeError):
                    ASSET.download_verified(src.as_uri(), "0" * 128, bad_dst)
            finally:
                ASSET.MIRROR_BASE = old_base
            self.assertFalse(bad_dst.exists())


class ProvisionVcpkgTests(unittest.TestCase):
    def test_default_triplets(self) -> None:
        self.assertEqual(PROVISION.default_triplet("linux"), "x64-hikari-linux-release")
        self.assertEqual(PROVISION.default_triplet("windows"), "x64-hikari-windows-release")
        self.assertEqual(PROVISION.default_triplet("linux", "arm64"), "arm64-hikari-linux-release")
        self.assertEqual(PROVISION.default_triplet("windows", "arm64"), "arm64-hikari-windows-release")
        self.assertEqual(PROVISION.tool_lock_key("linux", "x64"), "linux")
        self.assertEqual(PROVISION.tool_lock_key("linux", "arm64"), "linux-arm64")
        self.assertEqual(PROVISION.tool_lock_key("windows", "x64"), "windows")
        self.assertEqual(PROVISION.tool_lock_key("windows", "arm64"), "windows-arm64")

    def test_vcpkg_work_dirs_stay_outside_vcpkg_checkout(self) -> None:
        sdk_dir = Path("/tmp/hikari-sdk")
        vcpkg_root = sdk_dir / "vcpkg"
        for work_dir in PROVISION.vcpkg_work_dirs(sdk_dir):
            self.assertNotIn(vcpkg_root, work_dir.parents)
            self.assertEqual(work_dir.parent, sdk_dir / "vcpkg-work")

    def test_git_cmd_and_env_mark_vcpkg_root_as_safe_directory(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            vcpkg_root = Path(tmp) / "vcpkg"
            vcpkg_root.mkdir()
            safe_dir = vcpkg_root.resolve().as_posix()

            cmd = PROVISION.git_cmd(vcpkg_root, ["rev-parse", "HEAD"])
            self.assertEqual(
                cmd,
                [
                    "git",
                    "-c",
                    "credential.helper=",
                    "-c",
                    f"safe.directory={safe_dir}",
                    "-C",
                    str(vcpkg_root),
                    "rev-parse",
                    "HEAD",
                ],
            )

            fresh = PROVISION.git_safe_env({}, vcpkg_root)
            self.assertEqual(fresh["GIT_CONFIG_COUNT"], "1")
            self.assertEqual(fresh["GIT_CONFIG_KEY_0"], "safe.directory")
            self.assertEqual(fresh["GIT_CONFIG_VALUE_0"], safe_dir)

            existing = PROVISION.git_safe_env(
                {
                    "GIT_CONFIG_COUNT": "1",
                    "GIT_CONFIG_KEY_0": "advice.detachedHead",
                    "GIT_CONFIG_VALUE_0": "false",
                },
                vcpkg_root,
            )
            self.assertEqual(existing["GIT_CONFIG_COUNT"], "2")
            self.assertEqual(existing["GIT_CONFIG_KEY_0"], "advice.detachedHead")
            self.assertEqual(existing["GIT_CONFIG_KEY_1"], "safe.directory")
            self.assertEqual(existing["GIT_CONFIG_VALUE_1"], safe_dir)

    def test_asset_sources_env_appends_to_existing(self) -> None:
        script = Path("/repo/tools/sdk/asset-source.py")
        val = PROVISION.asset_sources_env(None, "/usr/bin/python3", script)
        self.assertEqual(val, 'x-script,"/usr/bin/python3" "/repo/tools/sdk/asset-source.py" {url} {sha512} {dst}')
        chained = PROVISION.asset_sources_env("x-azurl,https://cache.invalid", "C:\\py\\python.exe", script)
        self.assertTrue(chained.startswith("x-azurl,https://cache.invalid;x-script,"))
        self.assertIn('"C:/py/python.exe"', chained)

    def test_find_override_tree_resolves_locked_ffmpeg_version(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            vcpkg_root = Path(tmp)
            db = vcpkg_root / "versions/f-/ffmpeg.json"
            db.parent.mkdir(parents=True)
            db.write_text(
                json.dumps(
                    {
                        "versions": [
                            {"version": "7.1.2", "port-version": 4, "git-tree": "oldtree"},
                            {"version": "7.1.2", "port-version": 5, "git-tree": "goodtree"},
                        ]
                    }
                ),
                encoding="utf-8",
            )
            self.assertEqual(PROVISION.find_override_tree(vcpkg_root, "ffmpeg", "7.1.2", 5), "goodtree")
            with self.assertRaises(RuntimeError):
                PROVISION.find_override_tree(vcpkg_root, "ffmpeg", "7.1.2", 9)

    def test_verify_installed_prefix_checks_headers_libass_macros_and_libs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            prefix = Path(tmp)
            inc = prefix / "include"
            lib = prefix / "lib"
            lib.mkdir(parents=True)
            for h in PROVISION.EXPECTED_HEADERS:
                p = inc / h
                p.parent.mkdir(parents=True, exist_ok=True)
                content = "\n".join(f"#define {m} 1" for m in PROVISION.LIBASS_FORK_MACROS) if h == "ass/ass.h" else ""
                p.write_text(content, encoding="utf-8")
            for name in (
                "libhikari-ffms2.a",
                "libavcodec.a",
                "libavformat.a",
                "libavutil.a",
                "libswresample.a",
                "libswscale.a",
                "libass.a",
                "libva.a",
                "libluajit-5.1.a",
                "libhikari-cmath.a",
                "libhunspell-1.7.a",
                "libClipper2.a",
                "libmecab.a",
                "libpcre2-8.a",
                "libSoundTouch.a",
            ):
                (lib / name).write_bytes(b"")
            for rel in PROVISION.EXPECTED_TOOLS["linux"]:
                tool = prefix / rel
                tool.parent.mkdir(parents=True, exist_ok=True)
                tool.write_bytes(b"")

            PROVISION.verify_installed_prefix(prefix, "linux")

            header = inc / "ass/ass.h"
            original = header.read_text(encoding="utf-8")
            header.write_text(original.replace("#define LIBASS_HAS_FRAME_DISPATCH 1", ""), encoding="utf-8")
            with self.assertRaisesRegex(RuntimeError, "LIBASS_HAS_FRAME_DISPATCH"):
                PROVISION.verify_installed_prefix(prefix, "linux")
            header.write_text(original, encoding="utf-8")

            (prefix / "tools/ffmpeg/ffmpeg").unlink()
            with self.assertRaises(RuntimeError) as ctx:
                PROVISION.verify_installed_prefix(prefix, "linux")
            self.assertIn("tools/ffmpeg/ffmpeg", str(ctx.exception))
            (prefix / "tools/ffmpeg/ffmpeg").write_bytes(b"")

            (lib / "libhikari-ffms2.a").unlink()
            with self.assertRaises(RuntimeError) as ctx:
                PROVISION.verify_installed_prefix(prefix, "linux")
            self.assertIn("hikari-ffms2", str(ctx.exception))


if __name__ == "__main__":
    unittest.main()
