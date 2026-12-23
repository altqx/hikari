#!/usr/bin/env python3
"""Crashes a packaged HikariSub on purpose and checks that each crash record leads to the function that crashed."""
import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SYMBOLIZE = Path(__file__).with_name("symbolize.py")
CRASHING_FUNCTION = "crash_for_test"
RECORDED = {
    "segv": re.compile(r"^type (SIGSEGV|EXCEPTION_ACCESS_VIOLATION)$", re.M),
    "rust-panic": re.compile(r"^mechanism panic$", re.M),
}


def files_in(folder):
    return sorted(str(p.relative_to(folder)) for p in folder.rglob("*"))


def crash(app, how, evidence, timeout):
    """The text of the record that the app leaves when it crashes this way."""
    errors = evidence / f"{how}-stderr.txt"
    with tempfile.TemporaryDirectory(prefix="hikari-crash-", ignore_cleanup_errors=True) as user:
        env = {k: v for k, v in os.environ.items() if k != "XDG_RUNTIME_DIR"}
        env |= {"HIKARISUB_USER_DIR": user, "HIKARISUB_CRASH_TEST": how, "DO_NOT_TRACK": "1"}
        with open(errors, "wb") as stderr:
            ended = subprocess.run([app], env=env, stdin=subprocess.DEVNULL, stdout=stderr, stderr=stderr,
                                   timeout=timeout)
        said = errors.read_text(encoding="utf-8", errors="replace")
        if ended.returncode == 0:
            sys.exit(f"{how}: the app ended without crashing\n{said}")
        named = re.search(rf"^HIKARISUB_CRASH_TEST={how}: record at (.+?)\r?$", said, re.M)
        if not named or not Path(named[1]).is_file():
            sys.exit(f"{how}: exit {ended.returncode}, but no crash record\n{said}")
        record = Path(shutil.copy(named[1], evidence / f"{how}-record.txt"))
        return record.read_text(encoding="utf-8")


def check(app, how, symbols, evidence, timeout):
    record = crash(app, how, evidence, timeout)
    print(f"== {how}\n{record}")
    if not RECORDED[how].search(record):
        sys.exit(f"{how}: the record is of another crash")
    ran = subprocess.run([sys.executable, SYMBOLIZE, evidence / f"{how}-record.txt", "--symbols", symbols],
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
    print(ran.stdout)
    (evidence / f"{how}-symbolized.txt").write_text(ran.stdout, encoding="utf-8")
    if CRASHING_FUNCTION not in ran.stdout:
        sys.exit(f"{how}: {CRASHING_FUNCTION} is not in the symbolized stack")


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("app", type=Path)
    ap.add_argument("--symbols", type=Path, required=True)
    ap.add_argument("--evidence", type=Path, required=True, help="folder for the records and stacks")
    ap.add_argument("--timeout", type=float, default=180, help="seconds the app gets to crash")
    a = ap.parse_args()
    app = a.app.resolve()
    a.evidence.mkdir(parents=True, exist_ok=True)
    before = files_in(app.parent)
    for how in RECORDED:
        check(app, how, a.symbols, a.evidence, a.timeout)
    if files_in(app.parent) != before:
        sys.exit("crashing the app changed the files beside it")


if __name__ == "__main__":
    main()
