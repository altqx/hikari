import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

shots = Path(sys.argv[1])
dest = Path(sys.argv[2])
QUALITY = 86

BACKDROP = {"dark": ((39, 44, 56), (29, 32, 42)), "light": ((221, 227, 234), (186, 192, 199))}


def load(rel):
    return Image.open(shots / rel).convert("RGB")


def bottom_tile(im):
    w, h = im.size
    return im.crop((0, h - round(w * 502 / 1200), w, h)).resize((1200, 502), Image.LANCZOS)


def windows(theme):
    top, bottom = BACKDROP[theme]
    w, h = 1200, 502
    back = Image.new("RGB", (w, h))
    draw = ImageDraw.Draw(back)
    for y in range(h):
        t = y / (h - 1)
        draw.line([(0, y), (w, y)], fill=tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)))
    for name, (x, y) in (("dialogue", (30, 22)), ("signs", (470, 52))):
        win = load(f"home/windows-{name}-{theme}.png").resize((700, 420), Image.LANCZOS)
        shadow = Image.new("L", (w, h), 0)
        ImageDraw.Draw(shadow).rectangle([x + 4, y + 8, x + 700 + 4, y + 420 + 8], fill=150)
        shadow = shadow.filter(ImageFilter.GaussianBlur(12))
        back.paste(Image.new("RGB", (w, h), (0, 0, 0)), (0, 0), shadow)
        back.paste(win, (x, y))
    return back


def tile(name, theme):
    match name:
        case "hero":
            return load(f"get-started/window-{theme}.png")
        case "layouts":
            return load(f"get-started/typesetting-{theme}.png")
        case "translation":
            return load(f"translation/translation-mode-{theme}.png")
        case "fullscreen":
            return load(f"basics/fullscreen-{theme}.png").resize((1600, 1000), Image.LANCZOS)
        case "typesetting" | "motion-tracking":
            return load(f"home/{name}-{theme}.png")
        case "audio":
            return load(f"readme/audio-{theme}.png")
        case "node-effects":
            return load(f"readme/node-effects-{theme}.png")
        case "projects" | "checking":
            return bottom_tile(load(f"home/{name}-window-{theme}.png"))
        case "ai-review":
            return load(f"home/ai-review-window-{theme}.png").crop((0, 62, 1920, 865)).resize((1200, 502), Image.LANCZOS)
        case "plugins":
            return load(f"home/plugins-window-{theme}.png").crop((0, 24, 1200, 526))
        case "windows":
            return windows(theme)
    raise ValueError(name)


NAMES = ["hero", "projects", "windows", "ai-review", "plugins", "typesetting", "motion-tracking", "node-effects",
         "audio", "translation", "checking", "layouts", "fullscreen"]

dest.mkdir(parents=True, exist_ok=True)
for name in NAMES:
    for theme in ("dark", "light"):
        tile(name, theme).save(dest / f"{name}-{theme}.webp", "WEBP", quality=QUALITY, method=6)
Image.open(shots / "customize/themes.png").convert("RGB").resize((1600, 960), Image.LANCZOS).save(
    dest / "themes.webp", "WEBP", quality=QUALITY, method=6)
