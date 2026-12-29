# Test strategy

**Accepted on 2026-09-27 for [test strategy #34](https://github.com/altqx/hikari/issues/34);** [ADR-0015](adr/0015-behavioral-and-native-test-evidence.md) records the decision. The tests run on `cargo nextest` ([build](build.md#check-the-tree-before-pushing)), and [AGENTS.md](../AGENTS.md) says which tests to write. This file holds the rules for fixtures, goldens and completion, and the UI sweep.

## Fixtures, goldens and approvals

Store a fixture manifest with source/license provenance, immutable source hash or generator/seed, expected semantic state/diagnostics, serializer byte contract, dependency/font versions and reproduction command. Synthetic redistributable fixtures form public CI; restricted real-world cases need owner-approved storage and access, not silent omission or public upload. Small fixtures live in Git; large media use declared digest-verified artifacts and explicit offline availability.

Characterize unchanged files and Lua scripts against a pinned legacy executable/source/runtime. Preserve both old observations and new expectations linked to the [approved-departure ledger](compatibility-decisions.md). Unexecuted source findings are not runtime oracles; crashes/data-loss candidates require bounded copies and disposition. Compare semantic output unless exact serialization bytes are the contract, and verify original input hashes remain unchanged.

For libass images, pin fonts, face identities, provider/configuration, renderer/shaping versions, geometry and time. Attachment-only hermetic fixtures and native system-provider fixtures are separate: copying font files does not prove the same fallback policy. For interface images, also pin OS/backend, scale, viewport, style/theme, locale, clock, animation state and data. Prefer geometry/state assertions for interactions; images establish appearance.

Use exact normalized image equality within a qualified deterministic configuration initially. Any tolerance or backend-specific baseline needs a documented reason and independent review of the differences; no universal cross-platform pixel equality is assumed. Baseline updates include before/after/diff, the changed contract or dependency, and review evidence. Agents must not regenerate expectations merely to make failures disappear. New behavior/UX departures need the existing human approval; routine updates implementing an already accepted outcome need not reopen that decision.

## Failures

On failure, retain traces, artifacts and environment metadata. A rerun diagnoses nondeterminism; it does not erase the initial failure. Quarantine requires an identified issue, owner and replacement coverage or explicit acceptance impact. A skipped/unavailable test is unverified, not green evidence.

## Evidence-gated completion

Each implementation ticket must link its accepted behavior and affected inventory/defect entries; ship the smallest meaningful regression evidence for that behavior, including applicable failure/cancellation boundaries; document fixture provenance and exact commands; pass relevant automated checks; and link required native/accessibility/performance observations or explicitly state why they do not apply. Reversible copy/layout-only changes can use focused inspection without invented unit tests. Prototype tickets retain their separate throwaway/human-reaction contract.

**Accepted rule: evidence-gated completion.** Code may merge into `main` after its applicable merge checks while a named native/reference-runner follow-up is pending, but the affected implementation ticket and capability remain incomplete until required evidence passes. A merged change is not a completed capability when its required native, accessibility or performance observations are missing. Release gates remain mandatory.

## UI sweep

Two scripts check a built `hikarisub` on a private Xvfb display. `tools/rewrite/ui_xvfb` starts that display with a D-Bus session of its own, which starts no services such as portals; `UI_XVFB` names another helper. Both scripts use a fresh profile, leave the user's settings and cache alone, and stop if the display has no bus of its own.

They need Xvfb, xdpyinfo, dbus-daemon, ImageMagick, xdotool, Pillow and a build with video (`--features vcpkg`).

```sh
python3 tools/rewrite/ui_command_sweep.py --binary <hikarisub> --out out/ui-sweep --display 114
QT_APPIMAGE=<qt-final AppImage> tools/rewrite/ui_menu_clickthrough.sh --rust <hikarisub> --display 114 --out out/ui-menus
```

- **Command sweep:** opens a sample file with a video, selects a line, runs every command and writes `results.md` and `results.jsonl`. Commands that answer `Disabled` or `error` run a second time in a fresh app, because an earlier command may have closed the video. A crash or hang is recorded and the run goes on without that command. Each command that should open something also gets a screenshot in a fresh app; `ok-no-visible-change` means the picture stayed the same. Links go to `opened-links.txt`, not to a browser.
- **Useful options:** `--no-shots` for the answers alone, `--ids <ID>…` for a few commands, `--menu-only` for the menu bar, and larger `--timeout` and `--stall` values on a busy machine.
- **Menu click-through:** opens the eight menus in qt-final and in the app, and puts them side by side in `side-by-side-<menu>.png`. `--no-qt` opens only the app, without `QT_APPIMAGE`.
- **What still needs a look:** `Disabled` can be right (Close keyframes without keyframes) or mean that the command isn't connected. File pickers don't appear without a desktop portal. The scripts don't open right-click and ⋯ menus.
