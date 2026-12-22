#!/usr/bin/env python3
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "tools/human/oauth-apps/register.py"
spec = importlib.util.spec_from_file_location("register", SCRIPT)
register = importlib.util.module_from_spec(spec)
spec.loader.exec_module(register)

GITHUB_ID = "Ov23liAAAAAAAAAAAAAA"
GITLAB_ID = "ab" * 32
CODEBERG_ID = "00000000-0000-4000-8000-000000000000"
SECRETS = {
    "github.com": "0123456789abcdef0123456789abcdef01234567",
    "gitlab.com": "gloas-" + "ab" * 32,
    "codeberg.org": "gto_abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrst",
}


def known_everywhere(url, _fields):
    if "codeberg.org" in url:
        return 400, {"error": "unauthorized_client", "error_description": "client is not authorized"}
    return 200, {"device_code": "x"}


class OAuthApps(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.file = Path(folder.name) / "client_ids.json"
        self.file.write_text(json.dumps({host.name: None for host in register.HOSTS}))
        self.said = []

    def run_with(self, answers, send=known_everywhere):
        answers = iter(answers)

        def ask(_question):
            answer = next(answers)
            if answer is KeyboardInterrupt:
                raise KeyboardInterrupt
            return answer

        return register.run(self.file, ask, self.said.append, send)

    def saved(self):
        return json.loads(self.file.read_text())

    def test_a_stopped_run_keeps_what_it_saved_and_the_next_one_goes_on(self):
        with self.assertRaises(KeyboardInterrupt):
            self.run_with([GITHUB_ID, KeyboardInterrupt])
        self.assertEqual(
            self.saved(), {"github.com": GITHUB_ID, "gitlab.com": None, "codeberg.org": None}
        )
        self.assertTrue(self.run_with(["n", GITLAB_ID, CODEBERG_ID]))
        self.assertEqual(
            self.saved(),
            {"github.com": GITHUB_ID, "gitlab.com": GITLAB_ID, "codeberg.org": CODEBERG_ID},
        )

    def test_a_secret_is_never_sent_shown_or_saved(self):
        sent = []

        def send(url, fields):
            sent.append(fields)
            return known_everywhere(url, fields)

        answers = [part for host in register.HOSTS for part in (SECRETS[host.name], "")]
        self.assertFalse(self.run_with(answers, send))
        self.assertEqual(sent, [])
        written = self.file.read_text() + "\n".join(self.said)
        for secret in SECRETS.values():
            self.assertNotIn(secret, written)

    def test_an_id_the_site_refuses_is_not_saved(self):
        refusals = {
            "github.com": (GITHUB_ID, (200, {"error": "device_flow_disabled"})),
            "gitlab.com": (GITLAB_ID, (401, {"error": "invalid_client"})),
            "codeberg.org": (
                CODEBERG_ID,
                (400, {"error": "unauthorized_client", "error_description": "invalid empty client secret"}),
            ),
        }

        def send(url, _fields):
            return next(answer for name, (_, answer) in refusals.items() if name in url)

        answers = [part for client_id, _ in refusals.values() for part in (client_id, "")]
        self.assertFalse(self.run_with(answers, send))
        self.assertEqual(set(self.saved().values()), {None})


if __name__ == "__main__":
    unittest.main()
