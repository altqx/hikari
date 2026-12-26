"""Downloads pinned by SHA-256, shared by the packaging fetch scripts."""
from __future__ import annotations

import hashlib
import http.client
import io
import tarfile
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path


RETRY_AFTER_SECONDS = (5, 20, 60)


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def read(url: str) -> bytes:
    for wait in (*RETRY_AFTER_SECONDS, None):
        try:
            with urllib.request.urlopen(url, timeout=120) as response:
                return response.read()
        except (OSError, http.client.HTTPException) as error:
            is_final = isinstance(error, urllib.error.HTTPError) and error.code in (401, 403, 404, 410)
            if wait is None or is_final:
                raise
            print(f"{url}: {error}; trying again in {wait} s", flush=True)
            time.sleep(wait)
    raise AssertionError("unreachable")


def download(url: str, expected: str, cache: Path) -> bytes:
    cached = cache / expected
    if cached.is_file():
        data = cached.read_bytes()
        if sha256(data) == expected:
            return data
    data = read(url)
    if sha256(data) != expected:
        raise RuntimeError(f"SHA-256 mismatch for {url}: got {sha256(data)}, pinned {expected}")
    cache.mkdir(parents=True, exist_ok=True)
    cached.write_bytes(data)
    return data


def members(archive: bytes, url: str, names: tuple[str, ...]) -> dict[str, bytes]:
    found: dict[str, bytes] = {}
    if url.endswith((".zip", ".vsix")):
        with zipfile.ZipFile(io.BytesIO(archive)) as z:
            for info in z.infolist():
                name = info.filename.rsplit("/", 1)[-1]
                if name in names and not info.is_dir():
                    found[name] = z.read(info)
    else:
        with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as t:
            for info in t.getmembers():
                name = info.name.rsplit("/", 1)[-1]
                if name in names and info.isfile():
                    extracted = t.extractfile(info)
                    if extracted is not None:
                        found[name] = extracted.read()
    missing = [n for n in names if n not in found]
    if missing:
        raise RuntimeError(f"{url} lacks {', '.join(missing)}")
    return found
