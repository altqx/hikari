from __future__ import annotations

import json
import math
import os
import platform
from pathlib import Path
from typing import Any


def current_host() -> dict[str, Any]:
    cpu = platform.processor() or platform.machine() or "unknown"
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.is_file():
        for line in cpuinfo.read_text(encoding="utf-8", errors="replace").splitlines():
            if line.lower().startswith("model name"):
                _, _, rhs = line.partition(":")
                if rhs.strip():
                    cpu = rhs.strip()
                    break
    os_desc = f"{platform.system()} {platform.release()}".strip()
    logical = os.cpu_count() or 1
    compiler = f"python {platform.python_version()}"
    return {
        "cpu": cpu,
        "logicalCores": logical,
        "os": os_desc,
        "compiler": compiler,
        "fingerprint": f"{cpu}|{logical}|{os_desc}|{compiler}",
    }


def percentile(values: list[float], pct: float) -> float:
    if not values:
        raise ValueError("no samples")
    ordered = sorted(values)
    idx = max(0, min(len(ordered) - 1, math.ceil(pct / 100.0 * len(ordered)) - 1))
    return ordered[idx]


def write_report(path: Path, results: list[dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"benchmarks": results}, indent=2) + "\n", encoding="utf-8")


def print_results(results: list[dict[str, Any]]) -> None:
    for item in results:
        print(
            f"{item['name']}: p95 {item['p95']:.2f} ms "
            f"(p50 {item['p50']:.2f} ms, runs={item['runs']})"
        )
