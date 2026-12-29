from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

TREE = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(TREE / "packaging"))
import language_data  # noqa: E402
import notices  # noqa: E402


def load_module(name: str, rel_path: str):
    spec = importlib.util.spec_from_file_location(name, TREE / rel_path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def fake_language_data(platform: str, root: Path, vcpkg: Path) -> Path:
    sources = [root / "language" / path for path, _, _ in language_data.read_lock(platform)]
    sources += [vcpkg / "share" / src for src, _ in language_data.VCPKG_FILES]
    for src in sources:
        src.parent.mkdir(parents=True, exist_ok=True)
        src.write_text(src.name, encoding="utf-8")
    return root / "language"


def fake_rust_notices(root: Path) -> Path:
    folder = root / "rust-notices"
    folder.mkdir()
    for name in (notices.THIRD_PARTY, notices.STANDARD_LIBRARY):
        (folder / name).write_text(name, encoding="utf-8")
    return folder
