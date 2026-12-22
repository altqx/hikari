"""Pairs Qt and Rust results per step and writes summary.md, summary.json and index.html."""

from __future__ import annotations

import html
import json
import shutil
from pathlib import Path

from driver import thumbnail, visual_distance

OUTCOMES = ["same", "different", "broken in Rust", "missing in Rust", "blocked in Rust", "Qt reference failed"]
COLOURS = {
    "same": "#2e7d32",
    "different": "#b26a00",
    "broken in Rust": "#c62828",
    "missing in Rust": "#6a1b9a",
    "blocked in Rust": "#555",
    "Qt reference failed": "#1565c0",
}
MAIN = (0, 0, 1280, 822)


def _observed_key(obs: dict) -> dict:
    return {k: v for k, v in obs.items() if k not in ("title", "shown", "window", "prompt", "frame_box")}


def classify(qt: dict | None, rust: dict | None) -> str:
    if qt is None or qt["status"] != "ok":
        return "Qt reference failed"
    if rust is None or rust["status"] == "skipped":
        return "blocked in Rust"
    if rust["status"] == "missing":
        return "missing in Rust"
    if rust["status"] in ("fail", "error"):
        return "broken in Rust"
    if _observed_key(qt.get("observed", {})) != _observed_key(rust.get("observed", {})):
        return "different"
    return "same"


def _load(out: Path, scenario: str, kind: str) -> dict | None:
    path = out / scenario / kind / "result.json"
    return json.loads(path.read_text()) if path.exists() else None


def build(out: Path, scenarios, *, thumbs=True, meta: dict | None = None) -> dict:
    summary = {"meta": meta or {}, "scenarios": []}
    for sc in scenarios:
        qt = _load(out, sc.name, "qt")
        rust = _load(out, sc.name, "rust")
        if qt is None and rust is None:
            continue
        names = [s["name"] for s in (qt or rust)["steps"]]
        steps = []
        for i, name in enumerate(names):
            q = qt["steps"][i] if qt and i < len(qt["steps"]) else None
            r = rust["steps"][i] if rust and i < len(rust["steps"]) else None
            entry = {"name": name, "qt": q, "rust": r, "outcome": classify(q, r)}
            for kind, res in (("qt", q), ("rust", r)):
                if res and res.get("shot"):
                    src = out / sc.name / kind / res["shot"]
                    if src.exists():
                        thumb = out / sc.name / kind / f"thumb-{res['shot']}"
                        if thumbs and not thumb.exists():
                            thumbnail(src, thumb)
                        entry[f"{kind}_thumb"] = str(thumb.relative_to(out)) if thumb.exists() else None
            if q and r and q.get("shot") and r.get("shot"):
                a, b = out / sc.name / "qt" / q["shot"], out / sc.name / "rust" / r["shot"]
                if a.exists() and b.exists():
                    entry["dssim"] = round(visual_distance(a, b, MAIN), 3)
            steps.append(entry)
        summary["scenarios"].append({
            "name": sc.name, "title": sc.title, "steps": steps,
            "qt_events": (qt or {}).get("events", []), "rust_events": (rust or {}).get("events", []),
        })
    (out / "summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False))
    (out / "summary.md").write_text(markdown(summary))
    (out / "index.html").write_text(render_html(summary))
    return summary


def counts(summary: dict) -> dict[str, int]:
    c = {k: 0 for k in OUTCOMES}
    for sc in summary["scenarios"]:
        for st in sc["steps"]:
            c[st["outcome"]] += 1
    return c


def _status(res: dict | None) -> str:
    return "-" if res is None else res["status"]


def markdown(summary: dict) -> str:
    meta = summary.get("meta", {})
    lines = ["# UI end-to-end: Qt reference vs Rust/GPUI", ""]
    for k, v in meta.items():
        lines.append(f"- **{k}**: {v}")
    c = counts(summary)
    lines += ["", "| " + " | ".join(OUTCOMES) + " |", "|" + "---|" * len(OUTCOMES),
              "| " + " | ".join(str(c[k]) for k in OUTCOMES) + " |", ""]
    lines += ["| Scenario | Step | Qt | Rust | Outcome | DSSIM | Rust note |", "|---|---|---|---|---|---|---|"]
    for sc in summary["scenarios"]:
        for st in sc["steps"]:
            note = (st["rust"] or {}).get("note", "") if st["outcome"] != "same" else ""
            if st["outcome"] == "Qt reference failed":
                note = "Qt: " + (st["qt"] or {}).get("note", "")
            note = note.replace("|", "\\|").replace("\n", " ")[:160]
            lines.append(
                f"| {sc['name']} | {st['name']} | {_status(st['qt'])} | {_status(st['rust'])} | "
                f"{st['outcome']} | {st.get('dssim', '')} | {note} |"
            )
    events = [(sc["name"], k, e) for sc in summary["scenarios"] for k in ("qt", "rust") for e in sc[f"{k}_events"]]
    if events:
        lines += ["", "## Harness events", ""]
        lines += [f"- {name} ({kind}): {e}" for name, kind, e in events]
    return "\n".join(lines) + "\n"


def _cell(res: dict | None) -> str:
    if res is None:
        return "<i>not run</i>"
    bits = [f"<b>{html.escape(res['status'])}</b> <small>{res.get('seconds', 0)}s</small>"]
    if res.get("note"):
        bits.append(f"<div class=note>{html.escape(res['note'])}</div>")
    if res.get("observed"):
        bits.append(f"<pre>{html.escape(json.dumps(res['observed'], indent=1, ensure_ascii=False))}</pre>")
    if res.get("fallbacks"):
        bits.append(f"<div class=fb>anchor fallback: {html.escape(', '.join(res['fallbacks']))}</div>")
    return "".join(bits)


def render_html(summary: dict) -> str:
    c = counts(summary)
    out = [
        "<!doctype html><meta charset=utf-8><title>UI e2e: Qt vs Rust</title><style>",
        "body{font:14px system-ui;margin:20px;background:#fafafa}table{border-collapse:collapse;width:100%}",
        "td,th{border:1px solid #ccc;padding:6px;vertical-align:top}img{width:100%;max-width:560px;display:block}",
        ".o{color:#fff;padding:2px 6px;border-radius:4px;white-space:nowrap}.note{color:#a00}.fb{color:#875}",
        "pre{white-space:pre-wrap;font-size:11px;max-height:160px;overflow:auto;margin:4px 0}",
        "h2{margin-top:32px}</style>",
        "<h1>UI end-to-end: Qt reference vs Rust/GPUI</h1><ul>",
    ]
    for k, v in summary.get("meta", {}).items():
        out.append(f"<li><b>{html.escape(k)}</b>: {html.escape(str(v))}</li>")
    out.append("</ul><p>")
    out.append(" ".join(f"<span class=o style='background:{COLOURS[k]}'>{k}: {c[k]}</span>" for k in OUTCOMES))
    out.append("</p>")
    for sc in summary["scenarios"]:
        out.append(f"<h2 id='{sc['name']}'>{html.escape(sc['title'])} <small>({sc['name']})</small></h2>")
        for kind in ("qt", "rust"):
            for e in sc[f"{kind}_events"]:
                out.append(f"<div class=fb>{kind}: {html.escape(e)}</div>")
        out.append("<table><tr><th>Step</th><th>Qt</th><th>Rust</th></tr>")
        for st in sc["steps"]:
            badge = f"<span class=o style='background:{COLOURS[st['outcome']]}'>{st['outcome']}</span>"
            ds = f"<div><small>DSSIM {st['dssim']}</small></div>" if "dssim" in st else ""
            out.append(f"<tr><td><b>{html.escape(st['name'])}</b><br>{badge}{ds}</td>")
            for kind in ("qt", "rust"):
                img = st.get(f"{kind}_thumb")
                pic = f"<a href='{img}'><img src='{img}' loading=lazy></a>" if img else ""
                out.append(f"<td>{pic}{_cell(st[kind])}</td>")
            out.append("</tr>")
        out.append("</table>")
    return "\n".join(out)


def export_baseline(out: Path, dest: Path):
    """Copy the report with thumbnails only (no full-size screenshots or scratch files)."""
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    for name in ("summary.md", "summary.json", "index.html"):
        shutil.copy(out / name, dest / name)
    for thumb in out.glob("*/*/thumb-*.png"):
        target = dest / thumb.relative_to(out)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(thumb, target)
    for res in out.glob("*/*/result.json"):
        target = dest / res.relative_to(out)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(res, target)
