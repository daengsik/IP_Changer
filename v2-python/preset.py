from __future__ import annotations

import json
import os
import shutil
import threading
import time
from pathlib import Path
from typing import Optional


_PRESET_COUNT = 12
_HISTORY_MAX = 50


def _get_app_folder() -> Path:
    folder = Path(os.getenv("APPDATA") or os.path.expanduser("~")) / "IPChanger"
    folder.mkdir(parents=True, exist_ok=True)
    return folder


def load_config() -> dict:
    path = _get_app_folder() / "config.json"
    try:
        with open(path, "r", encoding="utf-8") as f:
            return json.load(f)
    except (FileNotFoundError, json.JSONDecodeError, OSError):
        return {}


def save_config(data: dict) -> None:
    path = _get_app_folder() / "config.json"
    tmp = path.with_suffix(".json.tmp")
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(data, f, ensure_ascii=False, indent=4)
    os.replace(tmp, path)


DEFAULT_PRESETS: list[dict] = [
    {
        "name": f"프리셋 {i + 1}",
        "ip_addr": f"192.168.{i + 1}.100",
        "subnet": "255.255.255.0",
        "gateway": f"192.168.{i + 1}.1",
        "dns": "",
    }
    for i in range(_PRESET_COUNT)
]

_REQUIRED_KEYS = {"name", "ip_addr", "subnet", "gateway", "dns"}

_cache_lock = threading.Lock()
_preset_cache: Optional[list[dict]] = None


def get_preset_path() -> Path:
    return _get_app_folder() / "preset.json"


def _backup_path() -> Path:
    return _get_app_folder() / "preset.json.bak"


def _is_valid(data: object) -> bool:
    return (
        isinstance(data, list)
        and len(data) >= _PRESET_COUNT
        and all(_REQUIRED_KEYS.issubset(item.keys()) for item in data[:_PRESET_COUNT])
    )


def _normalize(item: dict) -> dict:
    return {
        "name":    str(item.get("name") or "").strip(),
        "ip_addr": str(item.get("ip_addr") or "").strip(),
        "subnet":  str(item.get("subnet") or "").strip(),
        "gateway": str(item.get("gateway") or "").strip(),
        "dns":     str(item.get("dns") or "").strip(),
    }


def init_presets() -> None:
    path = get_preset_path()
    if path.exists():
        try:
            with open(path, "r", encoding="utf-8") as f:
                data = json.load(f)
            if _is_valid(data):
                return
        except (json.JSONDecodeError, OSError):
            pass
        bak = _backup_path()
        if bak.exists():
            try:
                with open(bak, "r", encoding="utf-8") as f:
                    data = json.load(f)
                if _is_valid(data):
                    save_presets(data, _make_backup=False)
                    return
            except (json.JSONDecodeError, OSError):
                pass
    save_presets(list(DEFAULT_PRESETS), _make_backup=False)


def load_presets(*, force_disk: bool = False) -> list[dict]:
    global _preset_cache
    with _cache_lock:
        if _preset_cache is not None and not force_disk:
            return [dict(p) for p in _preset_cache]

    path = get_preset_path()
    try:
        with open(path, "r", encoding="utf-8") as f:
            data = json.load(f)
        if _is_valid(data):
            data = [_normalize(it) for it in data[:_PRESET_COUNT]]
            with _cache_lock:
                _preset_cache = data
            return [dict(p) for p in data]
    except (FileNotFoundError, json.JSONDecodeError, OSError):
        pass

    fallback = list(DEFAULT_PRESETS)
    save_presets(fallback, _make_backup=False)
    return fallback


def save_presets(data: list[dict], *, _make_backup: bool = True) -> None:
    global _preset_cache
    normalized = [_normalize(it) for it in data[:_PRESET_COUNT]]
    while len(normalized) < _PRESET_COUNT:
        normalized.append(dict(DEFAULT_PRESETS[len(normalized)]))

    path = get_preset_path()
    if _make_backup and path.exists():
        try:
            shutil.copy2(path, _backup_path())
        except OSError:
            pass

    tmp = path.with_suffix(".json.tmp")
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(normalized, f, ensure_ascii=False, indent=4)
    os.replace(tmp, path)

    with _cache_lock:
        _preset_cache = normalized


def _history_path() -> Path:
    return _get_app_folder() / "history.json"


def append_history(entry: dict) -> None:
    path = _history_path()
    items: list[dict] = []
    try:
        with open(path, "r", encoding="utf-8") as f:
            loaded = json.load(f)
        if isinstance(loaded, list):
            items = loaded
    except (FileNotFoundError, json.JSONDecodeError, OSError):
        pass

    entry = dict(entry)
    entry.setdefault("ts", time.time())
    items.insert(0, entry)
    items = items[:_HISTORY_MAX]

    tmp = path.with_suffix(".json.tmp")
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(items, f, ensure_ascii=False, indent=2)
    os.replace(tmp, path)


def load_history() -> list[dict]:
    try:
        with open(_history_path(), "r", encoding="utf-8") as f:
            data = json.load(f)
        return data if isinstance(data, list) else []
    except (FileNotFoundError, json.JSONDecodeError, OSError):
        return []


def pop_last_undoable(adapter: str) -> Optional[dict]:
    items = load_history()
    for i, e in enumerate(items):
        if e.get("adapter") == adapter and e.get("before") is not None:
            popped = items.pop(i)
            tmp = _history_path().with_suffix(".json.tmp")
            with open(tmp, "w", encoding="utf-8") as f:
                json.dump(items, f, ensure_ascii=False, indent=2)
            os.replace(tmp, _history_path())
            return popped
    return None
