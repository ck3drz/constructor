"""Хранилище схем на SQLite (стандартная библиотека, без внешних зависимостей)."""

from __future__ import annotations

import json
import os
import sqlite3
import uuid
from contextlib import contextmanager
from datetime import datetime, timezone

from .model import blank_scheme, normalize_scheme

BASE_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DB_PATH = os.environ.get("SCHEME_DB") or os.path.join(BASE_DIR, "instance", "schemes.db")

SCHEMA = """
CREATE TABLE IF NOT EXISTS schemes (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL DEFAULT '',
    station     TEXT NOT NULL DEFAULT '',
    code        TEXT NOT NULL DEFAULT '',
    data        TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_schemes_updated ON schemes(updated_at DESC);
"""


def now():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


@contextmanager
def connect(path=None):
    """Соединение с базой; коммит при успехе, откат при ошибке."""
    target = path or DB_PATH
    os.makedirs(os.path.dirname(target), exist_ok=True)
    conn = sqlite3.connect(target, timeout=15)
    conn.row_factory = sqlite3.Row
    try:
        yield conn
        conn.commit()
    except Exception:
        conn.rollback()
        raise
    finally:
        conn.close()


def init_db(path=None):
    """Создаёт схему БД, если её ещё нет."""
    with connect(path) as conn:
        conn.executescript(SCHEMA)


# --------------------------------------------------------------------------
# CRUD
# --------------------------------------------------------------------------


def list_schemes(path=None):
    with connect(path) as conn:
        rows = conn.execute(
            "SELECT id, title, station, code, created_at, updated_at, "
            "length(data) AS size FROM schemes ORDER BY updated_at DESC"
        ).fetchall()
    return [dict(r) for r in rows]


def _row_to_scheme(row):
    scheme = normalize_scheme(json.loads(row["data"]))
    return {
        "id": row["id"],
        "created_at": row["created_at"],
        "updated_at": row["updated_at"],
        "scheme": scheme,
    }


def get_scheme(scheme_id, path=None):
    with connect(path) as conn:
        row = conn.execute("SELECT * FROM schemes WHERE id = ?", (scheme_id,)).fetchone()
    return _row_to_scheme(row) if row else None


def create_scheme(scheme=None, path=None):
    scheme = normalize_scheme(scheme) if scheme else blank_scheme()
    scheme_id = uuid.uuid4().hex[:12]
    stamp = now()
    with connect(path) as conn:
        conn.execute(
            "INSERT INTO schemes (id, title, station, code, data, created_at, updated_at) "
            "VALUES (?, ?, ?, ?, ?, ?, ?)",
            (
                scheme_id,
                scheme["meta"]["title"],
                scheme["meta"]["station"],
                scheme["meta"]["code"],
                json.dumps(scheme, ensure_ascii=False),
                stamp,
                stamp,
            ),
        )
    return get_scheme(scheme_id, path)


def update_scheme(scheme_id, scheme, path=None):
    scheme = normalize_scheme(scheme)
    stamp = now()
    with connect(path) as conn:
        cur = conn.execute(
            "UPDATE schemes SET title = ?, station = ?, code = ?, data = ?, updated_at = ? "
            "WHERE id = ?",
            (
                scheme["meta"]["title"],
                scheme["meta"]["station"],
                scheme["meta"]["code"],
                json.dumps(scheme, ensure_ascii=False),
                stamp,
                scheme_id,
            ),
        )
        if cur.rowcount == 0:
            return None
    return get_scheme(scheme_id, path)


def delete_scheme(scheme_id, path=None):
    with connect(path) as conn:
        cur = conn.execute("DELETE FROM schemes WHERE id = ?", (scheme_id,))
    return cur.rowcount > 0


def duplicate_scheme(scheme_id, path=None):
    source = get_scheme(scheme_id, path)
    if not source:
        return None
    scheme = source["scheme"]
    scheme["meta"]["title"] = f"{scheme['meta']['title']} (копия)"
    return create_scheme(scheme, path)


def count_schemes(path=None):
    with connect(path) as conn:
        return conn.execute("SELECT COUNT(*) AS n FROM schemes").fetchone()["n"]


def seed_if_empty(path=None):
    """Загружает демонстрационную схему при первом запуске."""
    from .demo import demo_scheme  # локальный импорт во избежание цикла

    init_db(path)
    if count_schemes(path) == 0:
        create_scheme(demo_scheme(), path)
        return True
    return False
