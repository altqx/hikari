#!/usr/bin/env python3
"""Tests for tools/release/publish-ai-channel.sh.

  python3 -B tests/tools/publish_ai_channel_tests.py
"""
from __future__ import annotations

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

TREE = Path(__file__).resolve().parents[2]
SCRIPT = TREE / "tools" / "release" / "publish-ai-channel.sh"
MANIFEST = "hikari-ai-update.json"
SIGNATURE = f"{MANIFEST}.minisig"
BUNDLE = "hikari-ai-1.2.0.zip"

FAKE_GH = r'''#!/usr/bin/env python3
import hashlib, json, os, shutil, signal, sys
from pathlib import Path

release, state = Path(os.environ["FAKE_RELEASE"]), Path(os.environ["FAKE_STATE"])
args = sys.argv[1:]
verb = args[1]
if verb == "view":
    if "--json" not in args:
        sys.exit(0)
    query = args[args.index("--jq") + 1]
    for asset in sorted(release.iterdir()):
        if "select" not in query:
            print(asset.name)
        elif f'"{asset.name}"' in query:
            print("sha256:" + hashlib.sha256(asset.read_bytes()).hexdigest())
elif verb == "download":
    name = args[args.index("--pattern") + 1]
    shutil.copy(release / name, args[args.index("--dir") + 1])
elif verb == "upload":
    source = Path(args[3])
    (release / source.name).unlink(missing_ok=True)
    plan = json.loads(state.read_text())
    faults = plan.get(source.name, [])
    fault = faults.pop(0) if faults else "ok"
    state.write_text(json.dumps(plan))
    if fault == "stop":
        os.kill(os.getppid(), signal.SIGTERM)
        sys.exit(1)
    if fault == "500":
        sys.exit("HTTP 500")
    shutil.copy(source, release)
'''


class PublishTests(unittest.TestCase):
    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.release, self.built, self.signing, bin_dir = (
            self.root / name for name in ("release", "built", "signing", "bin")
        )
        for folder in (self.release, self.built, self.signing, bin_dir):
            folder.mkdir()
        gh = bin_dir / "gh"
        gh.write_text(FAKE_GH, encoding="utf-8")
        gh.chmod(0o755)
        self.old = self.write(self.release, "1.1.0")
        self.new = self.write(self.signing, "1.2.0")
        (self.built / BUNDLE).write_text("bundle")
        (self.signing / "uploads.txt").write_text(f"{BUNDLE}\n")

    def write(self, folder: Path, version: str) -> dict[str, str]:
        files = {MANIFEST: json.dumps({"version": version}), SIGNATURE: f"signature of {version}"}
        for name, text in files.items():
            (folder / name).write_text(text)
        return files

    def publish(self, faults: dict[str, list[str]], version: str = "1.2.0") -> int:
        state = self.root / "faults.json"
        state.write_text(json.dumps(faults))
        env = os.environ | {
            "PATH": f"{self.root / 'bin'}:{os.environ['PATH']}",
            "FAKE_RELEASE": str(self.release),
            "FAKE_STATE": str(state),
            "HIKARI_PUBLISH_BACKOFF": "0",
            "GITHUB_SHA": "0" * 40,
        }
        command = ["bash", str(SCRIPT), version, str(self.built), str(self.signing)]
        return subprocess.run(command, env=env, capture_output=True, text=True, timeout=60).returncode

    def live(self) -> dict[str, str]:
        return {name: path.read_text() for name in (MANIFEST, SIGNATURE) if (path := self.release / name).exists()}

    def test_server_errors_are_tried_again(self) -> None:
        self.assertEqual(self.publish({BUNDLE: ["500"], MANIFEST: ["500", "500"], SIGNATURE: ["500"]}), 0)
        self.assertEqual(self.live(), self.new)
        self.assertEqual((self.release / BUNDLE).read_text(), "bundle")

    def test_the_published_pair_goes_back_when_either_file_cannot_be_replaced(self) -> None:
        for name in (MANIFEST, SIGNATURE):
            with self.subTest(name):
                self.assertNotEqual(self.publish({name: ["500"] * 5}), 0)
                self.assertEqual(self.live(), self.old)

    def test_the_published_pair_goes_back_when_the_job_is_stopped(self) -> None:
        self.assertEqual(self.publish({SIGNATURE: ["stop"]}), 143)
        self.assertEqual(self.live(), self.old)

    def test_a_release_without_a_manifest_can_be_published_to(self) -> None:
        for name in (MANIFEST, SIGNATURE):
            (self.release / name).unlink()
        self.assertEqual(self.publish({}), 0)
        self.assertEqual(self.live(), self.new)

    def test_an_older_version_changes_nothing(self) -> None:
        self.write(self.signing, "1.0.0")
        self.assertNotEqual(self.publish({}, "1.0.0"), 0)
        self.assertEqual(self.live(), self.old)
        self.assertFalse((self.release / BUNDLE).exists())


if __name__ == "__main__":
    unittest.main()
