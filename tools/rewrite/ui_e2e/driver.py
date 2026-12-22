"""Drive the Qt reference app or the GPUI app on a private Xvfb display through real X input."""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import time
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
ANCHOR_DIR = HERE / "anchors"
WIN_W, WIN_H = 1280, 800
QT_APPIMAGE = os.environ.get("QT_APPIMAGE", str(Path.home() / "Applications/HikariSub-qt-final.AppImage"))
MAIN_TITLE = re.compile(r"(^|[-—] )HikariSub$")
PARENT_TTL = 8.0
NOISE_TITLES = re.compile(r"stopped responding|did not start|crash report|closed unexpectedly", re.I)


class StepFailed(Exception):
    """The app ran the action but the observable result is wrong."""


class StepMissing(Exception):
    """The control, menu entry, window or dialog the step needs does not exist."""


class Degraded(StepFailed):
    """The step's user path failed but a fallback got the run to the same state, so later steps still run."""


os.environ.setdefault("MAGICK_THREAD_LIMIT", "2")


def run(cmd, *, check=True, env=None, timeout=90):
    try:
        proc = subprocess.run([str(c) for c in cmd], env=env, timeout=timeout, capture_output=True, text=True)
    except subprocess.TimeoutExpired:
        if check:
            raise
        return subprocess.CompletedProcess(cmd, 124, "", "timeout")
    if check and proc.returncode != 0:
        raise RuntimeError(f"{Path(str(cmd[0])).name} failed ({proc.returncode}): {proc.stderr.strip()[:400]}")
    return proc


@dataclass
class Anchor:
    """A named click target.

    `template` (a PNG under anchors/) is searched first, inside `region` (relative to `window`, or to
    the main window when `window` is unset); the click lands on the match centre plus `offset`.
    `rel` is the fallback point relative to the same window when the template is absent or not found;
    a negative coordinate counts from the window's right or bottom edge. With `relative_to`, `rel` and
    `region` are offsets from that anchor's located centre instead (e.g. a panel header).
    """

    name: str
    template: str | None = None
    region: tuple[int, int, int, int] | None = None
    offset: tuple[int, int] = (0, 0)
    rel: tuple[int, int] | None = None
    window: str | None = None
    relative_to: str | None = None
    threshold: float = 0.1


def load_anchors(kind: str) -> dict[str, Anchor]:
    """Qt anchors are the baseline for both apps; `<kind>.json` entries override them."""
    out: dict[str, Anchor] = {}
    for name in ("qt", kind) if kind != "qt" else ("qt",):
        path = ANCHOR_DIR / f"{name}.json"
        if not path.exists():
            continue
        for key, spec in json.loads(path.read_text()).items():
            if key.startswith("_"):
                continue
            spec = {k: tuple(v) if isinstance(v, list) else v for k, v in spec.items()}
            out[key] = Anchor(name=key, **spec)
    return out


class Display:
    """One Xvfb display with its private D-Bus and an openbox window manager."""

    def __init__(self, number: int):
        self.n = number
        self.state = Path(f"/tmp/ui-e2e-{number}")
        self.env: dict[str, str] = {}

    def start(self):
        if Path(f"/tmp/.X11-unix/X{self.n}").exists():
            raise RuntimeError(f"display :{self.n} is in use; choose others with --qt-display and --rust-display")
        self.state.mkdir(parents=True, exist_ok=True)
        # D-Bus hands this on to the portal, whose gtk file chooser needs the display and a desktop it knows.
        session = {**os.environ, "DISPLAY": f":{self.n}", "XDG_SESSION_TYPE": "x11", "XDG_CURRENT_DESKTOP": "GNOME"}
        session.pop("WAYLAND_DISPLAY", None)
        self._spawn("xvfb", ["Xvfb", f":{self.n}", "-screen", "0", "1600x1000x24", "-nolisten", "tcp", "-noreset"],
                    session)
        deadline = time.time() + 20
        while run(["xwininfo", "-root"], env=session, check=False, timeout=10).returncode != 0:
            if time.time() > deadline:
                raise RuntimeError(f"Xvfb :{self.n} did not start; see {self.state / 'xvfb.log'}")
            time.sleep(0.2)
        address, pid = run(["dbus-daemon", "--session", "--fork", "--print-address=1", "--print-pid=1"],
                           env=session).stdout.split()
        (self.state / "dbus.pid").write_text(pid)
        self.env = {**session, "GTK_USE_PORTAL": "1", "DBUS_SESSION_BUS_ADDRESS": address}
        del self.env["XDG_CURRENT_DESKTOP"]
        if "XDG_CURRENT_DESKTOP" in os.environ:
            self.env["XDG_CURRENT_DESKTOP"] = os.environ["XDG_CURRENT_DESKTOP"]
        if shutil.which("openbox"):
            self._spawn("wm", ["openbox", "--sm-disable"], self.env)
            time.sleep(0.7)
        return self

    def _spawn(self, name: str, cmd: list[str], env: dict[str, str]):
        with open(self.state / f"{name}.log", "wb") as log:
            proc = subprocess.Popen(cmd, env=env, stdout=log, stderr=log, start_new_session=True)
        (self.state / f"{name}.pid").write_text(str(proc.pid))

    def stop(self):
        for name in ("qt", "rust", "wm", "dbus", "xvfb"):
            _kill_pid_file(self.state / f"{name}.pid")

    def x(self, *args, check=True, timeout=90):
        return run(["xdotool", *args], env=self.env, check=check, timeout=timeout)

    def shot(self, path: Path) -> Path:
        path.parent.mkdir(parents=True, exist_ok=True)
        run(["import", "-display", f":{self.n}", "-window", "root", path], timeout=90)
        return path

    def windows(self) -> list[dict]:
        proc = self.x("search", "--onlyvisible", "--name", ".", check=False)
        out = []
        for wid in proc.stdout.split():
            g = self.geometry(wid)
            if g and g["w"] > 40 and g["h"] > 40 and g["name"]:
                out.append(g)
        return out

    def geometry(self, wid: str) -> dict | None:
        """Absolute client geometry (xdotool's is off by the frame offset under a reparenting WM)."""
        proc = run(["xwininfo", "-id", wid], env=self.env, check=False, timeout=30)
        text = proc.stdout
        m = re.search(r'xwininfo: Window id: \S+ "(.*)"', text)
        vals = dict(re.findall(r"(Absolute upper-left X|Absolute upper-left Y|Width|Height):\s+(-?\d+)", text))
        if not m or len(vals) < 4:
            return None
        return {
            "wid": wid, "name": m.group(1),
            "x": int(vals["Absolute upper-left X"]), "y": int(vals["Absolute upper-left Y"]),
            "w": int(vals["Width"]), "h": int(vals["Height"]),
        }


def _pid_file_alive(path: Path) -> bool:
    try:
        os.kill(int(path.read_text()), 0)
        return True
    except (OSError, ValueError):
        return False


def _kill_pid_file(path: Path):
    try:
        pid = int(path.read_text())
    except (OSError, ValueError):
        return
    for sig in (15, 9):
        try:
            os.killpg(pid, sig)
        except OSError:
            try:
                os.kill(pid, sig)
            except OSError:
                pass
        for _ in range(20):
            if not _pid_file_alive(path):
                break
            time.sleep(0.1)
    path.unlink(missing_ok=True)


@dataclass
class App:
    """A HikariSub instance (kind 'qt' or 'rust') on a Display, with its own profile."""

    kind: str
    display: Display
    binary: str | None = None
    workdir: Path = field(default_factory=lambda: Path("/tmp"))
    wid: str | None = None
    events: list[str] = field(default_factory=list)

    def __post_init__(self):
        self.anchors = load_anchors(self.kind)
        self.fallbacks: list[str] = []
        self._parents: dict[str, tuple[float, tuple[int, int]]] = {}
        self.workdir.mkdir(parents=True, exist_ok=True)

    @property
    def profile(self) -> Path:
        root = Path(os.environ.get("UI_E2E_PROFILE_ROOT", "/tmp"))
        return root / f"hk-ui-{self.display.n}-{self.kind}"

    @property
    def log(self) -> Path:
        return self.display.state / f"{self.kind}.log"

    @property
    def pid_file(self) -> Path:
        return self.display.state / f"{self.kind}.pid"

    def launch(self, *args, keep_profile=False, wait=240):
        self.kill()
        if not keep_profile:
            shutil.rmtree(self.profile, ignore_errors=True)
        self.profile.mkdir(parents=True, exist_ok=True)
        env = dict(self.display.env)
        env["HIKARISUB_USER_DIR"] = str(self.profile)
        env["XDG_CACHE_HOME"] = str(self.profile / "_cache")
        if self.kind == "qt":
            env.update(QT_QPA_PLATFORM="xcb", QT_AUDIO_BACKEND="alsa")
            if not Path("/dev/fuse").exists():
                env["APPIMAGE_EXTRACT_AND_RUN"] = "1"
            cmd = [self.binary or QT_APPIMAGE, *args]
        else:
            cmd = [self.binary, "--no-single-instance", *args]
        before = {w["wid"] for w in self.display.windows()}
        with open(self.log, "ab") as log:
            log.write(f"\n== ui_e2e launch {time.strftime('%T')}: {cmd}\n".encode())
            log.flush()
            proc = subprocess.Popen(
                [str(c) for c in cmd], env=env, stdout=log, stderr=log, stdin=subprocess.DEVNULL,
                start_new_session=True, cwd=str(self.workdir),
            )
        self.pid_file.write_text(str(proc.pid))
        self._proc = proc
        deadline = time.time() + wait
        self.wid = None
        while time.time() < deadline and self.wid is None:
            if proc.poll() is not None:
                raise StepFailed(f"app exited with code {proc.returncode} before showing a window")
            for w in self.display.windows():
                if w["wid"] not in before and MAIN_TITLE.search(w["name"]):
                    self.wid = w["wid"]
                    break
            time.sleep(0.5)
        if self.wid is None:
            raise StepMissing(f"no HikariSub main window after {wait}s")
        (self.display.state / f"{self.kind}.wid").write_text(self.wid)
        self.display.x("windowmove", "--sync", self.wid, 0, 0, check=False, timeout=5)
        self.display.x("windowsize", "--sync", self.wid, WIN_W, WIN_H, check=False, timeout=5)
        self.focus()
        self.wait_idle(timeout=30)
        return self

    def alive(self) -> bool:
        return getattr(self, "_proc", None) is not None and self._proc.poll() is None

    def exit_code(self):
        proc = getattr(self, "_proc", None)
        return None if proc is None else proc.poll()

    def wait_exit(self, timeout=15) -> bool:
        deadline = time.time() + timeout
        while time.time() < deadline:
            if not self.alive():
                return True
            time.sleep(0.3)
        return False

    def kill(self):
        _kill_pid_file(self.pid_file)
        (self.display.state / f"{self.kind}.wid").unlink(missing_ok=True)
        self.wid = None

    def focus(self, wid: str | None = None):
        wid = wid or self.wid
        if wid:
            self.display.x("windowactivate", "--sync", wid, check=False, timeout=5)
            self.display.x("windowfocus", "--sync", wid, check=False, timeout=5)
            time.sleep(0.15)

    def main_title(self) -> str:
        if not self.wid:
            return ""
        return self.display.x("getwindowname", self.wid, check=False).stdout.strip()

    def window(self, pattern: str) -> dict | None:
        rx = re.compile(pattern, re.I)
        for w in self.display.windows():
            if rx.search(w["name"]):
                return w
        return None

    def other_windows(self) -> list[dict]:
        return [w for w in self.display.windows() if w["wid"] != self.wid]

    def wait_window(self, pattern: str | None = None, timeout=10, exclude=()) -> dict:
        """Wait for a window other than the main one (matching `pattern`), raise and focus it."""
        rx = re.compile(pattern, re.I) if pattern else None
        deadline = time.time() + timeout
        while time.time() < deadline:
            for w in self.other_windows():
                if w["wid"] in exclude or NOISE_TITLES.search(w["name"]):
                    continue
                if rx is None or rx.search(w["name"]):
                    self.focus(w["wid"])
                    return w
            time.sleep(0.3)
        names = [w["name"] for w in self.other_windows()]
        raise StepMissing(f"no window matching /{pattern or '.*'}/ appeared (other windows: {names})")

    def wait_window_gone(self, wid: str, timeout=8) -> bool:
        deadline = time.time() + timeout
        while time.time() < deadline:
            if wid not in {w["wid"] for w in self.display.windows()}:
                return True
            time.sleep(0.3)
        return False

    def dismiss_noise(self):
        """Log and close watchdog/crash windows that are not part of the scenario."""
        for w in self.other_windows():
            if NOISE_TITLES.search(w["name"]):
                self.events.append(f"{time.strftime('%T')} closed unexpected window '{w['name']}'")
                self.display.x("windowclose", w["wid"], check=False)
                time.sleep(0.3)

    def key(self, *chords, delay=0.3):
        for chord in chords:
            self.display.x("key", "--clearmodifiers", chord)
            time.sleep(delay)

    def type(self, text: str, delay_ms=15):
        self.display.x("type", "--clearmodifiers", "--delay", delay_ms, text, timeout=120)
        time.sleep(0.3)

    def menu(self, top: str, *items: str):
        """Open a menu by its Alt mnemonic and walk item mnemonics, e.g. menu('f', 'a') for File > Save as."""
        self.focus()
        self.key(f"alt+{top}", delay=0.6)
        for item in items:
            self.key(item, delay=0.6)

    def click(self, target, button=1, double=False):
        x, y = self.resolve(target)
        self.display.x("mousemove", "--sync", x, y)
        time.sleep(0.08)
        self.display.x("click", "--repeat", 2 if double else 1, "--delay", 80, button)
        time.sleep(0.4)
        return x, y

    def drag(self, start, end, steps=16, hold=0.2):
        x0, y0 = self.resolve(start)
        x1, y1 = self.resolve(end)
        self.display.x("mousemove", "--sync", x0, y0)
        time.sleep(hold)
        self.display.x("mousedown", 1)
        time.sleep(hold)
        for i in range(1, steps + 1):
            self.display.x("mousemove", int(x0 + (x1 - x0) * i / steps), int(y0 + (y1 - y0) * i / steps))
            time.sleep(0.03)
        time.sleep(hold)
        self.display.x("mouseup", 1)
        time.sleep(0.5)

    def _window_box(self, anchor: Anchor) -> tuple[int, int, int, int]:
        if anchor.window:
            w = self.window(anchor.window)
            if w is None:
                raise StepMissing(f"anchor {anchor.name!r} needs window /{anchor.window}/, which is not open")
            return w["x"], w["y"], w["w"], w["h"]
        g = self.display.geometry(self.wid) if self.wid else None
        return (g["x"], g["y"], g["w"], g["h"]) if g else (0, 0, WIN_W, WIN_H)

    def _origin(self, anchor: Anchor) -> tuple[int, int, int, int]:
        """Point that `rel`/`region` offsets start from, plus the span negative offsets count back from."""
        if anchor.relative_to:
            cached = self._parents.get(anchor.relative_to)
            if cached is None or time.time() - cached[0] > PARENT_TTL:
                cached = (time.time(), self.resolve(anchor.relative_to))
                self._parents[anchor.relative_to] = cached
            px, py = cached[1]
            return px, py, 0, 0
        return self._window_box(anchor)

    @staticmethod
    def _offset(origin, dx: int, dy: int) -> tuple[int, int]:
        ox, oy, w, h = origin
        return ox + (w + dx if dx < 0 else dx), oy + (h + dy if dy < 0 else dy)

    def resolve(self, target) -> tuple[int, int]:
        if isinstance(target, tuple):
            return target
        anchor = self.anchors.get(target)
        if anchor is None:
            raise StepMissing(f"no anchor named {target!r}")
        origin = self._origin(anchor)
        if anchor.template:
            hit = self.locate(anchor, origin=origin)
            if hit is not None:
                return hit
        if anchor.rel is None:
            raise StepMissing(f"control {target!r} not found on screen")
        if anchor.template or (self.kind != "qt" and not anchor.relative_to):
            self.fallbacks.append(target)
        return self._offset(origin, *anchor.rel)

    def locate(self, anchor: Anchor | str, origin=None, screen: Path | None = None):
        if isinstance(anchor, str):
            anchor = self.anchors[anchor]
        origin = origin or self._origin(anchor)
        if len(origin) == 2:
            origin = (*origin, 0, 0)
        screen = screen or self.display.shot(self.workdir / "_locate.png")
        region = None
        if anchor.region:
            x, y, w, h = anchor.region
            rx, ry = self._offset(origin, x, y)
            region = (max(0, rx), max(0, ry), w, h)
        found = locate_template(screen, ANCHOR_DIR / anchor.template, region, anchor.threshold)
        if found is None:
            return None
        x, y, w, h = found
        return x + w // 2 + anchor.offset[0], y + h // 2 + anchor.offset[1]

    def resolve_region(self, name: str) -> tuple[int, int, int, int]:
        anchor = self.anchors.get(name)
        if anchor is None or not anchor.region:
            raise StepMissing(f"no region anchor named {name!r}")
        x, y, w, h = anchor.region
        return (*self._offset(self._origin(anchor), x, y), w, h)

    def sees(self, name: str) -> bool:
        """True when the anchor's template is visible (used as a check, not a click)."""
        anchor = self.anchors[name]
        return self.locate(anchor) is not None

    def screenshot(self, path: Path) -> Path:
        return self.display.shot(path)

    def grab(self, name="_grab") -> Path:
        return self.display.shot(self.workdir / f"{name}.png")

    def wait_idle(self, timeout=10, stable_for=0.8) -> bool:
        """Wait until two screenshots `stable_for` seconds apart match (the UI stopped repainting)."""
        a = self.display.shot(self.workdir / "_idle-a.png")
        deadline = time.time() + timeout
        while time.time() < deadline:
            time.sleep(stable_for)
            b = self.display.shot(self.workdir / "_idle-b.png")
            if diff_fraction(a, b) < 0.0005:
                return True
            a.write_bytes(b.read_bytes())
        return False

    def main_region(self) -> tuple[int, int, int, int]:
        g = self.display.geometry(self.wid) if self.wid else None
        return (g["x"], g["y"], g["w"], g["h"]) if g else (0, 0, WIN_W, WIN_H)


def _crop_args(region):
    if not region:
        return []
    x, y, w, h = region
    return ["-crop", f"{w}x{h}+{x}+{y}", "+repage"]


def crop(src: Path, region, dst: Path) -> Path:
    run(["magick", src, *_crop_args(region), dst])
    return dst


def diff_fraction(a: Path, b: Path, region=None, fuzz="6%") -> float:
    """Fraction of pixels that differ by more than `fuzz` (tolerates antialiasing noise)."""
    proc = run(
        ["magick", "(", a, *_crop_args(region), ")", "(", b, *_crop_args(region), ")",
         "-fuzz", fuzz, "-metric", "AE", "-compare", "-format", "%[distortion] %w %h", "info:"],
        check=False,
    )
    out = (proc.stdout or proc.stderr).strip().split()
    try:
        diff, w, h = float(out[0]), int(out[-2]), int(out[-1])
    except (ValueError, IndexError):
        return 1.0
    return diff / max(1, w * h) if diff > 1 else diff


def visual_distance(a: Path, b: Path, region=None) -> float:
    """Perceptual dissimilarity (DSSIM on 50% grayscale); 0 is identical, ~0.5+ is unrelated."""
    proc = run(
        ["magick",
         "(", a, *_crop_args(region), "-colorspace", "Gray", "-resize", "50%", ")",
         "(", b, *_crop_args(region), "-colorspace", "Gray", "-resize", "50%", ")",
         "-metric", "DSSIM", "-compare", "-format", "%[distortion]", "info:"],
        check=False, timeout=120,
    )
    try:
        return float((proc.stdout or proc.stderr).strip().split()[0])
    except (ValueError, IndexError):
        return 1.0


def mean_luma(img: Path, region=None) -> float:
    proc = run(["magick", img, *_crop_args(region), "-colorspace", "Gray", "-format", "%[fx:mean]", "info:"])
    return float(proc.stdout.strip())


def content_box(img: Path, region, fuzz="12%") -> tuple[int, int, int, int] | None:
    """Bounding box (absolute x,y,w,h) of non-background pixels inside region."""
    proc = run(["magick", img, *_crop_args(region), "-fuzz", fuzz, "-format", "%@", "info:"], check=False)
    m = re.match(r"(\d+)x(\d+)\+(\d+)\+(\d+)", proc.stdout.strip())
    if not m:
        return None
    w, h, x, y = map(int, m.groups())
    if w < 8 or h < 8:
        return None
    return region[0] + x, region[1] + y, w, h


def diff_box(a: Path, b: Path, region, fuzz="10%") -> tuple[int, int, int, int] | None:
    """Bounding box (absolute x,y,w,h) of what changed between two screenshots inside region."""
    proc = run(
        ["magick", "(", a, *_crop_args(region), ")", "(", b, *_crop_args(region), ")",
         "-compose", "difference", "-composite", "-colorspace", "Gray", "-threshold", fuzz,
         "-format", "%@", "info:"],
        check=False,
    )
    m = re.match(r"(\d+)x(\d+)\+(\d+)\+(\d+)", proc.stdout.strip())
    if not m:
        return None
    w, h, x, y = map(int, m.groups())
    if w < 3 or h < 3 or (w >= region[2] - 1 and h >= region[3] - 1):
        return None
    return region[0] + x, region[1] + y, w, h


def _subimage(screen_args, template_args, timeout=120):
    proc = run(
        ["magick", "compare", "-metric", "RMSE", "-subimage-search", "-dissimilarity-threshold", "1",
         "(", *screen_args, ")", "(", *template_args, ")", "null:"],
        check=False, timeout=timeout,
    )
    m = re.search(r"\(([\d.e+-]+)\)\s*@\s*(\d+),(\d+)", proc.stderr + " " + proc.stdout)
    if not m:
        return None
    return float(m.group(1)), int(m.group(2)), int(m.group(3))


def locate_template(screen: Path, template: Path, region=None, threshold=0.1):
    """Find `template` in `screen` (optionally inside absolute region x,y,w,h); returns x,y,w,h or None.

    A 4x-downscaled search finds the candidate and a full-resolution search around it confirms it,
    which keeps a full-screen search to a few seconds instead of minutes."""
    if not template.exists():
        return None
    tw, th = image_size(template)
    sw, sh = image_size(screen)
    rx, ry, rw, rh = region if region else (0, 0, sw, sh)
    rw, rh = min(rw, sw - rx), min(rh, sh - ry)
    if rw < tw or rh < th:
        return None
    scale = 4 if min(tw, th) >= 32 else 2 if min(tw, th) >= 12 else 1
    pct = f"{100 / scale:g}%"
    coarse = _subimage(
        [screen, "-crop", f"{rw}x{rh}+{rx}+{ry}", "+repage", "-resize", pct], [template, "-resize", pct]
    )
    if coarse is None:
        return None
    cx, cy = rx + coarse[1] * scale, ry + coarse[2] * scale
    pad = 2 * scale + 4
    fx, fy = max(0, cx - pad), max(0, cy - pad)
    fw, fh = min(sw - fx, tw + 2 * pad), min(sh - fy, th + 2 * pad)
    fine = _subimage([screen, "-crop", f"{fw}x{fh}+{fx}+{fy}", "+repage"], [template])
    if fine is None or fine[0] > threshold:
        return None
    return fx + fine[1], fy + fine[2], tw, th


def image_size(path: Path) -> tuple[int, int]:
    w, h = run(["magick", "identify", "-format", "%w %h", path]).stdout.split()
    return int(w), int(h)


def thumbnail(src: Path, dst: Path, width=960, colors=128) -> Path:
    """Report-sized PNG: trims the unused right/bottom of the 1600x1000 screen, then quantizes."""
    run(["magick", src, "-crop", "1300x900+0+0", "+repage", "-resize", f"{width}x>", "-strip",
         "-colors", str(colors), "-define", "png:compression-level=9", dst])
    return dst
