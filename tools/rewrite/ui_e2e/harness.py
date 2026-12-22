"""Runs a scenario's steps against one app and records outcome, observations and a screenshot per step."""

from __future__ import annotations

import json
import os
import shutil
import time
import traceback
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Literal

import fixtures
from driver import App, Degraded, StepFailed, StepMissing


@dataclass
class StepResult:
    name: str
    status: Literal["ok", "fail", "missing", "error", "skipped"]
    note: str = ""
    observed: dict = field(default_factory=dict)
    shot: str | None = None
    seconds: float = 0.0
    fallbacks: list[str] = field(default_factory=list)


@dataclass
class Step:
    name: str
    fn: object
    critical: bool = False


class Ctx:
    """What a step function sees: the app, the scenario's fixtures and a per-run scratch dir."""

    def __init__(self, app: App, work: Path, media: dict[str, Path]):
        self.app = app
        self.work = work
        self.media = media
        self.doc = work / "fixture.ass"
        self.vars: dict = {}
        self.kept_shot: Path | None = None

    def keep_shot(self, path: Path):
        """Use this capture as the step's screenshot (for transient UI such as toasts)."""
        self.kept_shot = path

    def expect(self, cond, message: str):
        if not cond:
            raise StepFailed(message)

    def read_events(self, path: Path | None = None) -> list[dict]:
        path = path or self.doc
        if not path.exists():
            raise StepFailed(f"{path.name} does not exist")
        return fixtures.parse_events(path)


def summarize_events(rows: list[dict]) -> list[str]:
    return [f"{r.get('Start')}|{r.get('End')}|{r.get('Style')}|{r.get('Text')}" for r in rows]


class Scenario:
    def __init__(self, name: str, title: str, build):
        self.name = name
        self.title = title
        self.build = build

    def steps(self) -> list[Step]:
        out: list[Step] = []

        def step(name, critical=False):
            def wrap(fn):
                out.append(Step(name, fn, critical))
                return fn

            return wrap

        self.build(step)
        return out


def run_scenario(scenario: Scenario, app: App, out: Path, media_src: dict[str, Path]) -> dict:
    run_dir = out / scenario.name / app.kind
    shutil.rmtree(run_dir, ignore_errors=True)
    work = run_dir / "work"
    work.mkdir(parents=True)
    media = {}
    for key, src in media_src.items():
        dst = work / src.name
        if key == "ass":
            shutil.copy(src, dst)
        else:
            os.link(src, dst)
        media[key] = dst
    app.workdir = run_dir / "scratch"
    app.workdir.mkdir(parents=True, exist_ok=True)
    app.events = []
    ctx = Ctx(app, work, media)
    results: list[StepResult] = []
    aborted = None
    started = time.time()
    for idx, st in enumerate(scenario.steps(), 1):
        shot = run_dir / f"{idx:02d}.png"
        if aborted:
            results.append(StepResult(st.name, "skipped", f"after: {aborted}"))
            continue
        app.fallbacks = []
        t0 = time.time()
        status, note, observed, degraded = "ok", "", {}, False
        try:
            observed = st.fn(ctx) or {}
            if isinstance(observed, str):
                note, observed = observed, {}
        except Degraded as exc:
            status, note, degraded = "fail", str(exc), True
        except StepFailed as exc:
            status, note = "fail", str(exc)
        except StepMissing as exc:
            status, note = "missing", str(exc)
        except Exception as exc:  # noqa: BLE001
            status, note = "error", f"{type(exc).__name__}: {exc}"
            (run_dir / f"{idx:02d}.trace.txt").write_text(traceback.format_exc())
        if status != "ok" and app.kind and not app.alive() and app.exit_code() is not None:
            note += f" [app exited with code {app.exit_code()}]"
        try:
            if ctx.kept_shot and ctx.kept_shot.exists():
                shutil.copy(ctx.kept_shot, shot)
                ctx.kept_shot = None
            else:
                app.wait_idle(timeout=4, stable_for=0.5)
                app.screenshot(shot)
        except Exception:  # noqa: BLE001
            shot = None
        res = StepResult(
            st.name, status, note.strip(), observed, shot.name if shot else None,
            round(time.time() - t0, 1), list(dict.fromkeys(app.fallbacks)),
        )
        results.append(res)
        if status != "ok" and st.critical and not degraded:
            aborted = st.name
    try:
        app.kill()
    except Exception:  # noqa: BLE001
        pass
    record = {
        "scenario": scenario.name,
        "title": scenario.title,
        "app": app.kind,
        "seconds": round(time.time() - started, 1),
        "events": app.events,
        "steps": [asdict(r) for r in results],
    }
    (run_dir / "result.json").write_text(json.dumps(record, indent=2, ensure_ascii=False))
    return record
