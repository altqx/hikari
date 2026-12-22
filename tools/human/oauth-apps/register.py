#!/usr/bin/env python3
import argparse
import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Callable

ROOT = Path(__file__).resolve().parents[3]
CLIENT_IDS = ROOT / "src/vcs/src/hosts/client_ids.json"
REDIRECT = "http://127.0.0.1/callback"
HOMEPAGE = "https://github.com/altqx/hikari"

GOOD, BAD, UNKNOWN = "good", "bad", "unknown"
Answer = tuple[int, dict]
Post = Callable[[str, dict], Answer]


def check_github(client_id: str, post: Post) -> tuple[str, str]:
    status, body = post(
        "https://github.com/login/device/code", {"client_id": client_id, "scope": "read:user"}
    )
    if body.get("device_code"):
        return GOOD, "GitHub knows it, and the device flow is on."
    if body.get("error") == "device_flow_disabled":
        return BAD, "GitHub knows it, but Enable Device Flow is off. Tick it, press Update application, and try again."
    if status == 404:
        return BAD, "GitHub doesn't know this Client ID."
    return UNKNOWN, f"GitHub answered HTTP {status}."


def check_gitlab(client_id: str, post: Post) -> tuple[str, str]:
    status, body = post(
        "https://gitlab.com/oauth/authorize_device", {"client_id": client_id, "scope": "read_user"}
    )
    if body.get("device_code"):
        return GOOD, "GitLab knows it, and it needs no secret."
    if body.get("error") == "invalid_client":
        return BAD, "GitLab doesn't know this Application ID, or Confidential is still ticked."
    if body.get("error") == "invalid_scope":
        return BAD, "GitLab knows it, but the read_user scope isn't ticked."
    return UNKNOWN, f"GitLab answered HTTP {status}."


def check_codeberg(client_id: str, post: Post) -> tuple[str, str]:
    status, body = post(
        "https://codeberg.org/login/oauth/access_token",
        {
            "client_id": client_id,
            "grant_type": "authorization_code",
            "code": "none",
            "redirect_uri": REDIRECT,
            "code_verifier": "none",
        },
    )
    if body.get("error") == "invalid_client":
        return BAD, "Codeberg doesn't know this Client ID."
    if "secret" in str(body.get("error_description", "")).lower():
        return BAD, "Codeberg wants a secret for it. Untick the confidential client box and save."
    if status in (400, 401) and body.get("error"):
        return GOOD, "Codeberg knows it."
    return UNKNOWN, f"Codeberg answered HTTP {status}."


@dataclass(frozen=True)
class Host:
    name: str
    page: str
    steps: tuple[str, ...]
    id_label: str
    id_shape: re.Pattern
    check: Callable[[str, Post], tuple[str, str]]


HOSTS = (
    Host(
        name="github.com",
        page="https://github.com/settings/applications/new",
        steps=(
            "Application name: HikariSub",
            f"Homepage URL: {HOMEPAGE}",
            f"Authorization callback URL: {REDIRECT}",
            "Enable Device Flow: ticked",
            "Expire user access tokens: ticked, if it is shown",
            "Press Register application.",
            "Don't press Generate a new client secret.",
        ),
        id_label="Client ID",
        id_shape=re.compile(r"(Ov|Iv)[A-Za-z0-9.]{16,22}|[0-9a-f]{20}"),
        check=check_github,
    ),
    Host(
        name="gitlab.com",
        page="https://gitlab.com/-/user_settings/applications",
        steps=(
            "Press Add new application.",
            "Name: HikariSub",
            f"Redirect URI: {REDIRECT}",
            "Confidential: NOT ticked",
            "Scopes: api, read_user, write_repository",
            "Press Save application.",
            "GitLab shows a Secret too. Leave it there and don't copy it.",
        ),
        id_label="Application ID",
        id_shape=re.compile(r"[0-9a-f]{64}"),
        check=check_gitlab,
    ),
    Host(
        name="codeberg.org",
        page="https://codeberg.org/user/settings/applications",
        steps=(
            "Find the part for creating a new OAuth2 application.",
            "Application name: HikariSub",
            f"Redirect URIs: {REDIRECT}",
            "The box for a confidential client: NOT ticked",
            "Create the application.",
            "Codeberg may show a Client secret too. Leave it there and don't copy it.",
        ),
        id_label="Client ID",
        id_shape=re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}"),
        check=check_codeberg,
    ),
)


def post(url: str, fields: dict) -> Answer:
    request = urllib.request.Request(
        url,
        data=urllib.parse.urlencode(fields).encode(),
        headers={"Accept": "application/json", "User-Agent": "oauth-app-check"},
    )
    try:
        with urllib.request.urlopen(request, timeout=20) as response:
            status, body = response.status, response.read()
    except urllib.error.HTTPError as error:
        status, body = error.code, error.read()
    try:
        parsed = json.loads(body)
    except ValueError:
        parsed = {}
    return status, parsed if isinstance(parsed, dict) else {}


def load(file: Path) -> dict[str, str | None]:
    saved = json.loads(file.read_text(encoding="utf-8"))
    return {host.name: saved.get(host.name) for host in HOSTS}


def save(file: Path, ids: dict[str, str | None]) -> None:
    staged = file.with_suffix(".json.new")
    staged.write_text(json.dumps(ids, indent=2) + "\n", encoding="utf-8")
    os.replace(staged, file)


def ask_yes(ask: Callable[[str], str], question: str) -> bool:
    return ask(f"{question} [y/N] ").strip().lower() in ("y", "yes")


def register(host: Host, ask: Callable[[str], str], say: Callable[[str], None], send: Post) -> str | None:
    say(f"\nOpen {host.page}")
    say("Sign in with the account that should own the app, then fill in the form:")
    for number, step in enumerate(host.steps, 1):
        say(f"  {number}. {step}")
    while True:
        typed = ask(f"\nPaste the {host.id_label} (public, not a secret), or press Enter to skip: ").strip()
        if not typed:
            return None
        if not host.id_shape.fullmatch(typed):
            say(f"That isn't a {host.id_label} from {host.name}, so it was not saved.")
            say("If it was the client secret: HikariSub never needs it. Renew or delete it on the site.")
            continue
        try:
            verdict, why = host.check(typed, send)
        except OSError as error:
            verdict, why = UNKNOWN, f"{host.name} couldn't be reached: {error}"
        say(why)
        if verdict == GOOD:
            return typed
        if verdict == UNKNOWN and ask_yes(ask, "Save it without the check?"):
            return typed


def run(file: Path, ask: Callable[[str], str], say: Callable[[str], None], send: Post) -> bool:
    ids = load(file)
    say("This registers HikariSub as an app on github.com, gitlab.com and codeberg.org.")
    say("Each ID is saved at once. You can stop with Ctrl+C at any time and run this again.")
    for host in HOSTS:
        current = ids[host.name]
        say(f"\n== {host.name} ==")
        if current and not ask_yes(ask, f"It already has {current}. Replace it?"):
            continue
        new = register(host, ask, say, send)
        if new:
            ids[host.name] = new
            save(file, ids)
            say(f"Saved for {host.name}.")
    missing = [name for name, value in ids.items() if not value]
    if missing:
        say(f"\nStill missing: {', '.join(missing)}. Run this again when you are ready.")
    else:
        say("\nAll three are saved. The IDs are public: commit src/vcs/src/hosts/client_ids.json.")
    return not missing


def report(file: Path, say: Callable[[str], None], send: Post) -> bool:
    ids, all_good = load(file), True
    for host in HOSTS:
        client_id = ids[host.name]
        if not client_id:
            say(f"{host.name}: missing")
            all_good = False
            continue
        try:
            verdict, why = host.check(client_id, send)
        except OSError as error:
            verdict, why = UNKNOWN, f"couldn't be reached: {error}"
        say(f"{host.name}: {client_id} - {why}")
        all_good &= verdict == GOOD
    return all_good


def main() -> int:
    parser = argparse.ArgumentParser(description="Registers HikariSub's OAuth apps and saves their public client IDs.")
    parser.add_argument("--check", action="store_true", help="only check the saved IDs")
    args = parser.parse_args()
    try:
        if args.check:
            return 0 if report(CLIENT_IDS, print, post) else 1
        return 0 if run(CLIENT_IDS, input, print, post) else 1
    except (KeyboardInterrupt, EOFError):
        print("\nStopped. What was saved stays saved; run this again to go on.")
        return 1


if __name__ == "__main__":
    sys.exit(main())
