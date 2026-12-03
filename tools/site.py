import shutil
import sys
from pathlib import Path

from PIL import Image

root = Path(sys.argv[1])
shots, gated, readme, dest = root / "shots", root / "gated", root / "w9ds/readme2", root / "site"

GATED = {
    "automation/automation-card": "automation-card",
    "automation/automation-menu": "as1-menu",
    "automation/automation-panel": "automation-panel",
    "automation/automation-runs": "automation-runs",
    "automation/help-open-user-folder": "ud1-help-menu",
    "automation/repeat-menu": "ad2-menu",
    "automation/script-dialog-menu": "script-dialog-more-menu",
    "basics/audio-commit": "audio-panel-commit",
    "basics/audio-more-menu": "menu-audio-more",
    "basics/audio-panel": "audio-panel-default",
    "basics/file-properties": "pu6-properties",
    "basics/grid-folded": "karaoke-grid-1366x768",
    "basics/resample": "pu6-resample",
    "basics/shift-times": "shift-times-shift",
    "basics/style-manager": "sy1-window",
    "basics/styles-panel": "typesetting-styles-panel",
    "basics/timing-postprocessor": "shift-times-postprocessor",
    "checking/added-words": "pu6-added-words",
    "checking/grammar-menu": "gr1-menu",
    "checking/grammar-panel": "gr1-panel",
    "checking/grammar-settings": "gr1-settings",
    "checking/grammar-toast": "gr1-toast",
    "checking/spellchecker": "pu6-spellchecker",
    "customize/hotkey-capture": "popup-hotkey-capture",
    "customize/layout-menu": "switcher-menu",
    "customize/manage-layouts": "manage-layouts",
    "customize/reset-all": "pf1-reset-all",
    "customize/settings-general": "pf1-general",
    "customize/settings-hotkeys": "pf1-hotkeys",
    "customize/view-menu": "view-menu",
    "get-started/getting-started-look": "getting-started-new-look",
    "get-started/getting-started-media": "getting-started-new-media",
    "get-started/getting-started-updates": "getting-started-new-updates",
    "get-started/text-field-menu": "menu-text-field",
    "help/crash-report": "crash-report",
    "help/freeze-report": "freeze-report",
    "help/report-issue-bug": "report-issue-bug",
    "help/report-issue-finish": "report-issue-finish",
    "help/settings-updates": "settings-updates",
    "karaoke/furigana-kanji-timer": "ka4-furigana",
    "karaoke/kanji-timer": "ka3-window",
    "karaoke/ne-add-node": "add-empty-1366x768",
    "karaoke/tap-calibration": "audio-panel-tap-calibration",
    "karaoke/tap-menu": "audio-panel-tap-menu",
    "karaoke/tap-needs-split": "audio-panel-tap-needs-split",
    "karaoke/tap-tapping": "audio-panel-tap-tapping",
    "karaoke/template-editor": "template-editor",
    "karaoke/template-preset-letters": "template-presets-preview-letters",
    "karaoke/template-presets": "template-presets-menu",
    "karaoke/template-problem": "template-problem",
    "karaoke/template-trust": "template-trust",
    "karaoke/template-variables": "template-variables",
    "karaoke/template-video": "template-video",
    "plugins/plugin-manager-installed": "market-move",
    "plugins/plugin-manager-marketplace": "market-browse",
    "plugins/plugin-panel": "panel-chart",
    "plugins/plugin-panel-off": "placeholder-off",
    "translation/tags-from-original": "tags-suggested",
    "translation/translation-matching": "pu2-translation-matching",
    "typesetting/font-catalogs": "font-catalogs",
    "typesetting/font-collector": "pu6-font-collector-check",
    "typesetting/font-picker": "font-picker",
    "typesetting/perspective-plane": "vt3-perspective-plane",
    "typesetting/shapes-editor": "shapes-edition-dialog",
    "typesetting/tags-editor": "tags-edition-dialog-advanced",
    "typesetting/tool-vector-drawing": "drawing-shape-menu",
    "typesetting/visual-tools-bar": "vb1-short-more-options",
}

RELEASE = {
    "basics/fullscreen": "basics/fullscreen",
    "basics/grid": "basics/grid",
    "basics/grid-menu": "basics/grid-menu",
    "basics/line-editor": "basics/line-editor",
    "basics/line-groups": "basics/line-groups",
    "basics/video-menu": "basics/video-menu",
    "customize/karaoke-layout": "customize/karaoke-layout",
    "get-started/typesetting": "get-started/typesetting",
    "get-started/window": "get-started/window",
    "karaoke/furigana-video": "karaoke/furigana-video",
    "karaoke/karaoke-mode": "karaoke/karaoke-mode",
    "translation/translation-mode": "translation/translation-mode",
    "customize/layouts-still": "customize/layouts-still",
    "karaoke/render-cost": "karaoke/render-cost",
    "translation/reference": "translation/reference",
    "typesetting/perspective": "typesetting/perspective",
}

HOME_FROM_README = ["hero", "ai-review", "checking", "motion-tracking", "plugins", "projects", "typesetting", "windows"]


def one(name):
    found = list(gated.rglob(name))
    if len(found) != 1:
        raise SystemExit(f"{name}: {len(found)} matches")
    return found[0]


dest.mkdir(parents=True, exist_ok=True)
for site, prefix in GATED.items():
    (dest / site).parent.mkdir(parents=True, exist_ok=True)
    for theme in ("light", "dark"):
        shutil.copyfile(one(f"{prefix}-{theme}.png"), dest / f"{site}-{theme}.png")
for site, shot in RELEASE.items():
    (dest / site).parent.mkdir(parents=True, exist_ok=True)
    for theme in ("light", "dark"):
        shutil.copyfile(shots / f"{shot}-{theme}.png", dest / f"{site}-{theme}.png")
shutil.copyfile(shots / "customize/themes.png", dest / "customize/themes.png")
(dest / "home").mkdir(exist_ok=True)
for name in HOME_FROM_README:
    for theme in ("light", "dark"):
        Image.open(readme / f"{name}-{theme}.webp").save(dest / f"home/{name}-{theme}.png")
for theme in ("light", "dark"):
    Image.open(shots / f"readme/node-effects-{theme}.png").convert("RGB").crop((0, 62, 1600, 731)).resize(
        (1200, 502), Image.LANCZOS).save(dest / f"home/node-effects-{theme}.png")
CROPS = {"customize/layout-menu": (700, 400), "automation/help-open-user-folder": (640, 290),
         "automation/automation-menu": (860, 316), "automation/repeat-menu": (700, 330),
         "customize/hotkey-capture": (20, 6, 332, 252), "automation/automation-card": (408, 232)}
for site, size in CROPS.items():
    for theme in ("light", "dark"):
        path = dest / f"{site}-{theme}.png"
        Image.open(path).crop(size if len(size) == 4 else (0, 0, *size)).save(path)
print(len(list(dest.rglob("*.png"))))
