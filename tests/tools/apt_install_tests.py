#!/usr/bin/env python3
"""Tests for tools/ci/apt-install.sh.

  python3 -B tests/tools/apt_install_tests.py
"""
from __future__ import annotations

import os
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

TREE = Path(__file__).resolve().parents[2]
SCRIPT = TREE / "tools" / "ci" / "apt-install.sh"


def make_fake_apt(directory: Path, body: str) -> Path:
    path = directory / "fake-apt-get.sh"
    path.write_text("#!/usr/bin/env bash\nset -euo pipefail\n" + body, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return path


class AptInstallTests(unittest.TestCase):
    def run_helper(
        self, fake_apt: Path, packages: list[str], extra_env: dict[str, str] | None = None
    ) -> subprocess.CompletedProcess[str]:
        env = os.environ.copy()
        env.update(
            {
                "HIKARI_APT_GET": str(fake_apt),
                "HIKARI_APT_SUDO": "",
                "HIKARI_APT_BACKOFF": "0",
            }
        )
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            ["bash", str(SCRIPT), *packages],
            capture_output=True,
            text=True,
            env=env,
        )

    def test_requires_packages(self) -> None:
        proc = subprocess.run(["bash", str(SCRIPT)], capture_output=True, text=True)
        self.assertEqual(proc.returncode, 2)

    def test_succeeds_first_attempt_without_silencing_errors(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            log = root / "calls.log"
            fake = make_fake_apt(root, f'printf "%s\\n" "$*" >> "{log}"\n')
            proc = self.run_helper(fake, ["valgrind", "ninja-build"])
            self.assertEqual(proc.returncode, 0, proc.stderr)
            calls = log.read_text(encoding="utf-8").splitlines()
            self.assertEqual(
                calls,
                [
                    "update -o Acquire::Retries=3",
                    "install -y --no-install-recommends -o Acquire::Retries=3 valgrind ninja-build",
                ],
            )
            self.assertNotIn("-qq", "\n".join(calls))

    def test_retries_with_fresh_update_after_install_failure(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            log = root / "calls.log"
            state = root / "install-count"
            fake = make_fake_apt(
                root,
                f"""
printf "%s\\n" "$*" >> "{log}"
if [ "$1" = "install" ]; then
    count=0
    [ -f "{state}" ] && count=$(cat "{state}")
    count=$((count + 1))
    echo "$count" > "{state}"
    if [ "$count" -eq 1 ]; then
        echo "E: Unable to locate package valgrind" >&2
        exit 100
    fi
fi
""",
            )
            proc = self.run_helper(fake, ["valgrind"])
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("E: Unable to locate package valgrind", proc.stderr)
            calls = log.read_text(encoding="utf-8").splitlines()
            self.assertEqual(
                calls,
                [
                    "update -o Acquire::Retries=3",
                    "install -y --no-install-recommends -o Acquire::Retries=3 valgrind",
                    "update -o Acquire::Retries=3",
                    "install -y --no-install-recommends -o Acquire::Retries=3 valgrind",
                ],
            )

    def test_retries_after_update_failures_and_stops_after_max_attempts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            log = root / "calls.log"
            fake = make_fake_apt(
                root,
                f"""
printf "%s\\n" "$*" >> "{log}"
echo "Err:1 http://archive.ubuntu.com mirror sync failed" >&2
exit 100
""",
            )
            proc = self.run_helper(fake, ["valgrind"])
            self.assertEqual(proc.returncode, 1)
            self.assertIn("mirror sync failed", proc.stderr)
            calls = log.read_text(encoding="utf-8").splitlines()
            self.assertEqual(len(calls), 3)
            self.assertTrue(all(c.startswith("update ") for c in calls))


if __name__ == "__main__":
    unittest.main()
