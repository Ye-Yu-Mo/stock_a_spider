#!/usr/bin/env python3
"""Track C M7 — A-share 5-level order book daily recorder.

Reads quote frames (kind=6) from the read-only local SHM ring
(``trade-cn-quote.shm`` via ``python/trade_cn_shm.py``), flattens the 5-level
book, and writes zstd-compressed Parquet parts plus ``manifest.json`` /
``_cursor.json`` / ``_SUCCESS`` under ``<out_root>/<YYYY-MM-DD>/``.

Offline only: no network, no PostgreSQL, no new listening ports, and the SHM
root is opened strictly read-only (never writes ``trade-cn-*.shm`` or
``trade-cn-symbols.json``).

Usage:
    python3 scripts/trade_cn_book_recorder.py --config recorder.json
    python3 scripts/trade_cn_book_recorder.py --config recorder.json --once
    python3 scripts/trade_cn_book_recorder.py --config recorder.json \
        --finalize-date 2026-12-15
    python3 scripts/trade_cn_book_recorder.py --config recorder.json --prune
    python3 scripts/trade_cn_book_recorder.py --config recorder.json --status
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import signal
import struct
import sys
import time
from datetime import date as date_cls
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
PYTHON_DIR = REPO_ROOT / "python"
if str(PYTHON_DIR) not in sys.path:
    sys.path.insert(0, str(PYTHON_DIR))

import trade_cn_shm as client  # noqa: E402

TOOL_NAME = "trade_cn_book_recorder"
TOOL_VERSION = "0.1.0"
SCHEMA_VERSION = 1
DATASET = "cn/book_quote_5l"

SH_TZ = timezone(timedelta(hours=8))
DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
CANONICAL_SYMBOL_RE = re.compile(r"^(SSE|SZSE):\d{6}$")

# Locked column order (see TODO-M7 + docs/a-online-recording.md).
COLUMNS: List[str] = [
    "ts_exchange_ms",
    "ts_recv_ms",
    "seq",
    "symbol_id",
    "symbol",
    "market",
    "price_e8",
    "open_e8",
    "high_e8",
    "low_e8",
    "prev_close_e8",
    "total_vol",
    "total_amount_e8",
    "in_vol",
    "out_vol",
    "bid_e8",
    "ask_e8",
    "bid_qty",
    "ask_qty",
    "bid1_price_e8",
    "bid2_price_e8",
    "bid3_price_e8",
    "bid4_price_e8",
    "bid5_price_e8",
    "bid1_vol",
    "bid2_vol",
    "bid3_vol",
    "bid4_vol",
    "bid5_vol",
    "ask1_price_e8",
    "ask2_price_e8",
    "ask3_price_e8",
    "ask4_price_e8",
    "ask5_price_e8",
    "ask1_vol",
    "ask2_vol",
    "ask3_vol",
    "ask4_vol",
    "ask5_vol",
    "flags",
]

# DuckDB schema for the Parquet parts (fixed-point integers are BIGINT; missing
# book levels are NULL for both price and volume).
COLUMN_TYPES: List[Tuple[str, str]] = [
    (name, "VARCHAR" if name == "symbol" else "BIGINT") for name in COLUMNS
]
_COLUMN_LIST_SQL = ", ".join(f'"{name}"' for name in COLUMNS)
_INSERT_SQL = (
    "INSERT INTO book_rows VALUES (" + ",".join("?" for _ in COLUMNS) + ")"
)

DEFAULT_CONFIG: Dict[str, Any] = {
    "shm_root": "/dev/shm/trade-cn",
    "out_root": "/home/jas/data/online/trade_cn/book",
    "flush_secs": 5.0,
    "retention_days": 30,
    "poll_ms": 200,
    "shard_rows": 20000,
    "max_part_rows": 20000,
}

_INT_KEYS = ("retention_days", "shard_rows", "max_part_rows")
_NUM_KEYS = ("flush_secs", "poll_ms")
_STR_KEYS = ("shm_root", "out_root")


class ConfigError(Exception):
    """Invalid recorder configuration."""


def log_warn(message: str) -> None:
    print(f"WARN {message}", file=sys.stderr, flush=True)


def log_error(message: str) -> None:
    print(f"ERROR {message}", file=sys.stderr, flush=True)


def _is_number(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _validate_config(raw: Any, require_all: bool) -> Dict[str, Any]:
    if not isinstance(raw, dict):
        raise ConfigError("config root must be a JSON object")
    if require_all:
        missing = [key for key in DEFAULT_CONFIG if key not in raw]
        if missing:
            raise ConfigError(f"config missing fields: {', '.join(sorted(missing))}")
    merged: Dict[str, Any] = dict(DEFAULT_CONFIG)
    for key in DEFAULT_CONFIG:
        if key in raw:
            merged[key] = raw[key]
    for key in _STR_KEYS:
        value = merged[key]
        if not isinstance(value, str) or not value.strip():
            raise ConfigError(f"config field {key} must be a non-empty string")
    for key in _INT_KEYS:
        value = merged[key]
        if isinstance(value, bool) or not isinstance(value, int) or value < 0:
            raise ConfigError(f"config field {key} must be a non-negative integer")
        if key in ("shard_rows", "max_part_rows") and value <= 0:
            raise ConfigError(f"config field {key} must be a positive integer")
    for key in _NUM_KEYS:
        value = merged[key]
        if not _is_number(value) or value <= 0:
            raise ConfigError(f"config field {key} must be a positive number")
    merged["flush_secs"] = float(merged["flush_secs"])
    merged["poll_ms"] = float(merged["poll_ms"])
    return merged


def load_config(path: Path, require_all: bool) -> Dict[str, Any]:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as error:
        raise ConfigError(f"failed to read config {path}: {error}") from error
    try:
        raw = json.loads(text)
    except ValueError as error:
        raise ConfigError(f"config is not valid JSON: {error}") from error
    return _validate_config(raw, require_all=require_all)


def _atomic_write_bytes(path: Path, data: bytes) -> None:
    tmp_path = path.with_name(
        f".{path.name}.tmp-{os.getpid()}-{time.time_ns()}"
    )
    try:
        with open(tmp_path, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_path, path)
    finally:
        if tmp_path.exists():
            try:
                tmp_path.unlink()
            except OSError:
                pass


def _atomic_write_json(path: Path, payload: Any) -> bytes:
    data = json.dumps(payload, ensure_ascii=False, sort_keys=True).encode("utf-8")
    _atomic_write_bytes(path, data)
    return data


def _sql_escape(path: Path) -> str:
    return str(path).replace("'", "''")


def ms_to_shanghai_date(ts_ms: int) -> str:
    return datetime.fromtimestamp(ts_ms / 1000.0, tz=SH_TZ).strftime("%Y-%m-%d")


def parse_date_arg(value: str) -> str:
    if not DATE_RE.match(value):
        raise ValueError(f"invalid date {value!r}, expected YYYY-MM-DD")
    parsed = datetime.strptime(value, "%Y-%m-%d").date()
    if parsed.isoformat() != value:
        raise ValueError(f"invalid date {value!r}, expected YYYY-MM-DD")
    return value


def stream_key_of(frame: Dict[str, Any]) -> str:
    header = frame["header"]
    if header["symbol_id"] != 0:
        return f"symbol_id:{header['symbol_id']}"
    return f"topic:{frame['payload']['kind'] if 'kind' in frame['payload'] else 'quote'}/{frame['payload'].get('symbol', '')}"


def _frame_stream_key(frame: Dict[str, Any]) -> str:
    header = frame["header"]
    if header["symbol_id"] != 0:
        return f"symbol_id:{header['symbol_id']}"
    kind = header.get("kind") or "quote"
    return f"topic:{kind}/{frame['payload'].get('symbol', '')}"


def _load_symbols(shm_root: str) -> Optional[Dict[str, str]]:
    path = os.path.join(shm_root, client.SYMBOLS_FILE)
    try:
        with open(path, "rb") as handle:
            raw = handle.read()
    except FileNotFoundError:
        return None
    except OSError as error:
        log_warn(f"failed to read symbols table {path}: {error}")
        return None
    try:
        parsed = json.loads(raw.decode("utf-8"))
        if not isinstance(parsed, dict) or parsed.get("version") != 1:
            raise ValueError("unsupported symbols version")
        symbols = parsed.get("symbols")
        if not isinstance(symbols, dict):
            raise ValueError("symbols field missing or not an object")
        return {str(k): str(v) for k, v in symbols.items()}
    except Exception as error:  # noqa: BLE001 - malformed table must not crash
        log_warn(f"invalid symbols table {path}: {error}")
        return None


def _build_row(
    frame: Dict[str, Any],
    symbols: Optional[Dict[str, str]],
) -> Optional[Tuple[str, Tuple[Any, ...]]]:
    header = frame["header"]
    payload = frame["payload"]
    symbol_id = int(header["symbol_id"])
    symbol = payload.get("symbol", "")
    if not isinstance(symbol, str):
        return None
    if symbol_id != 0:
        if symbols is not None:
            expected = symbols.get(str(symbol_id))
            if expected is None or expected != symbol:
                return None
    else:
        if not CANONICAL_SYMBOL_RE.match(symbol):
            return None

    ts_exchange_ms = int(header["ts_exchange_ms"])
    ts_recv_ms = int(header["ts_recv_ms"])
    date_ts = ts_exchange_ms if ts_exchange_ms else ts_recv_ms
    date_str = ms_to_shanghai_date(date_ts)

    bids = payload.get("bids") or []
    asks = payload.get("asks") or []
    bid_levels: List[Tuple[Optional[int], Optional[int]]] = []
    ask_levels: List[Tuple[Optional[int], Optional[int]]] = []
    for index in range(5):
        if index < len(bids):
            level = bids[index] or {}
            bid_levels.append(
                (
                    int(level.get("price_e8", 0)),
                    int(level.get("volume", 0)),
                )
            )
        else:
            bid_levels.append((None, None))
        if index < len(asks):
            level = asks[index] or {}
            ask_levels.append(
                (
                    int(level.get("price_e8", 0)),
                    int(level.get("volume", 0)),
                )
            )
        else:
            ask_levels.append((None, None))

    values: List[Any] = [
        ts_exchange_ms,
        ts_recv_ms,
        int(header["seq"]),
        symbol_id,
        symbol,
        int(payload.get("market", 0)),
        int(payload.get("last_e8", 0)),
        int(payload.get("open_e8", 0)),
        int(payload.get("high_e8", 0)),
        int(payload.get("low_e8", 0)),
        int(payload.get("prev_close_e8", 0)),
        int(payload.get("total_vol", 0)),
        int(payload.get("total_amount_e8", 0)),
        int(payload.get("in_vol", 0)),
        int(payload.get("out_vol", 0)),
        int(payload.get("bid_e8", 0)),
        int(payload.get("ask_e8", 0)),
        int(payload.get("bid_qty", 0)),
        int(payload.get("ask_qty", 0)),
    ]
    for price, volume in bid_levels:
        values.append(price)
    for _price, volume in bid_levels:
        values.append(volume)
    for price, volume in ask_levels:
        values.append(price)
    for _price, volume in ask_levels:
        values.append(volume)
    values.append(int(payload.get("flags", 0)))
    return date_str, tuple(values)


def write_parquet_part(path: Path, rows: Sequence[Tuple[Any, ...]]) -> None:
    """Write rows to ``path`` (tmp -> rename) as zstd-compressed Parquet."""
    import duckdb

    tmp_path = path.with_name(
        f".{path.name}.tmp-{os.getpid()}-{time.time_ns()}.parquet"
    )
    schema_sql = ", ".join(f'"{name}" {kind}' for name, kind in COLUMN_TYPES)
    con = duckdb.connect()
    try:
        con.execute(f"CREATE TABLE book_rows ({schema_sql})")
        if rows:
            con.executemany(_INSERT_SQL, list(rows))
        con.execute(
            f"COPY (SELECT {_COLUMN_LIST_SQL} FROM book_rows) TO "
            f"'{_sql_escape(tmp_path)}' (FORMAT PARQUET, COMPRESSION ZSTD)"
        )
    finally:
        con.close()
    try:
        os.replace(tmp_path, path)
    finally:
        if tmp_path.exists():
            try:
                tmp_path.unlink()
            except OSError:
                pass


def _part_files(date_dir: Path) -> List[Path]:
    if not date_dir.is_dir():
        return []
    return sorted(p for p in date_dir.iterdir() if p.name.endswith(".parquet"))


def _scan_parts_for_cursor(date_dir: Path, ring_epoch: int) -> Dict[str, Dict[str, int]]:
    parts = _part_files(date_dir)
    if not parts:
        return {}
    import duckdb

    streams: Dict[str, Dict[str, int]] = {}
    con = duckdb.connect()
    try:
        for part in parts:
            try:
                cur = con.execute(
                    f"SELECT symbol_id, symbol, seq FROM read_parquet('{_sql_escape(part)}')"
                )
                records = cur.fetchall()
            except Exception as error:  # noqa: BLE001
                log_warn(f"cursor rebuild: failed to read {part.name}: {error}")
                continue
            for symbol_id, symbol, seq in records:
                symbol_id = int(symbol_id)
                if symbol_id != 0:
                    key = f"symbol_id:{symbol_id}"
                else:
                    key = f"topic:quote/{symbol}"
                entry = streams.get(key)
                seq = int(seq)
                if entry is None:
                    streams[key] = {"epoch": ring_epoch, "seq": seq}
                elif seq > entry["seq"]:
                    entry["seq"] = seq
    finally:
        con.close()
    return streams


def _scan_part_symbols(path: Path) -> set:
    import duckdb

    con = duckdb.connect()
    try:
        cur = con.execute(
            f"SELECT DISTINCT symbol FROM read_parquet('{_sql_escape(path)}')"
        )
        return {str(row[0]) for row in cur.fetchall() if row[0] is not None}
    finally:
        con.close()


def build_manifest(out_root: Path, date_str: str) -> Dict[str, Any]:
    import duckdb

    date_dir = out_root / date_str
    parts = _part_files(date_dir)
    files: List[Dict[str, Any]] = []
    symbols: set = set()
    min_ex: Optional[int] = None
    max_ex: Optional[int] = None
    min_recv: Optional[int] = None
    max_recv: Optional[int] = None
    total_rows = 0

    con = duckdb.connect()
    try:
        for part in parts:
            data = part.read_bytes()
            sha = hashlib.sha256(data).hexdigest()
            cur = con.execute(
                "SELECT COUNT(*), MIN(ts_exchange_ms), MAX(ts_exchange_ms), "
                "MIN(ts_recv_ms), MAX(ts_recv_ms) "
                f"FROM read_parquet('{_sql_escape(part)}')"
            )
            rows, part_min_ex, part_max_ex, part_min_recv, part_max_recv = (
                cur.fetchone()
            )
            rows = int(rows)
            part_min_ex = int(part_min_ex) if part_min_ex is not None else None
            part_max_ex = int(part_max_ex) if part_max_ex is not None else None
            part_min_recv = int(part_min_recv) if part_min_recv is not None else None
            part_max_recv = int(part_max_recv) if part_max_recv is not None else None
            files.append(
                {
                    "name": part.name,
                    "rows": rows,
                    "sha256": sha,
                    "min_ts": part_min_ex,
                    "max_ts": part_max_ex,
                }
            )
            total_rows += rows
            if part_min_ex is not None:
                min_ex = part_min_ex if min_ex is None else min(min_ex, part_min_ex)
            if part_max_ex is not None:
                max_ex = part_max_ex if max_ex is None else max(max_ex, part_max_ex)
            if part_min_recv is not None:
                min_recv = (
                    part_min_recv if min_recv is None else min(min_recv, part_min_recv)
                )
            if part_max_recv is not None:
                max_recv = (
                    part_max_recv if max_recv is None else max(max_recv, part_max_recv)
                )
            try:
                cur = con.execute(
                    f"SELECT DISTINCT symbol FROM read_parquet('{_sql_escape(part)}')"
                )
                for row in cur.fetchall():
                    if row[0] is not None:
                        symbols.add(str(row[0]))
            except Exception as error:  # noqa: BLE001
                log_warn(f"manifest: failed to read symbols of {part.name}: {error}")
    finally:
        con.close()

    created_at = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")
    return {
        "schema_version": SCHEMA_VERSION,
        "dataset": DATASET,
        "date": date_str,
        "files": files,
        "total_rows": total_rows,
        "min_ts_exchange_ms": min_ex,
        "max_ts_exchange_ms": max_ex,
        "min_ts_recv_ms": min_recv,
        "max_ts_recv_ms": max_recv,
        "symbols": sorted(symbols),
        "created_at": created_at,
        "tool": TOOL_NAME,
        "version": TOOL_VERSION,
    }


def write_manifest(out_root: Path, date_str: str) -> Tuple[Dict[str, Any], bytes]:
    date_dir = out_root / date_str
    date_dir.mkdir(parents=True, exist_ok=True)
    manifest = build_manifest(out_root, date_str)
    data = _atomic_write_json(date_dir / "manifest.json", manifest)
    return manifest, data


def _success_is_current(date_dir: Path, date_str: str) -> bool:
    success_path = date_dir / "_SUCCESS"
    manifest_path = date_dir / "manifest.json"
    if not success_path.is_file() or not manifest_path.is_file():
        return False
    try:
        success = json.loads(success_path.read_text(encoding="utf-8"))
        manifest_bytes = manifest_path.read_bytes()
        manifest = json.loads(manifest_bytes.decode("utf-8"))
    except Exception:  # noqa: BLE001
        return False
    if success.get("manifest_sha256") != hashlib.sha256(manifest_bytes).hexdigest():
        return False
    if success.get("total_rows") != manifest.get("total_rows"):
        return False
    if success.get("date") != date_str or manifest.get("date") != date_str:
        return False
    recorded = {entry.get("name") for entry in manifest.get("files", [])}
    actual = {p.name for p in _part_files(date_dir)}
    if recorded != actual:
        return False
    return True


def finalize_date(out_root: Path, date_str: str) -> Tuple[bool, str]:
    """Write manifest + ``_SUCCESS`` for ``date_str`` (idempotent)."""
    date_dir = out_root / date_str
    if not date_dir.is_dir():
        return False, f"date directory missing: {date_dir}"
    if _success_is_current(date_dir, date_str):
        return True, "already finalized"
    try:
        manifest, manifest_bytes = write_manifest(out_root, date_str)
    except Exception as error:  # noqa: BLE001
        log_error(f"finalize {date_str}: failed to write manifest: {error}")
        return False, f"manifest write failed: {error}"
    payload = {
        "date": date_str,
        "manifest_sha256": hashlib.sha256(manifest_bytes).hexdigest(),
        "total_rows": manifest.get("total_rows", 0),
        "created_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ"),
    }
    try:
        _atomic_write_json(date_dir / "_SUCCESS", payload)
    except Exception as error:  # noqa: BLE001
        log_error(f"finalize {date_str}: failed to write _SUCCESS: {error}")
        return False, f"_SUCCESS write failed: {error}"
    # Ensure _SUCCESS ordering relative to manifest is observable.
    try:
        manifest_mtime = (date_dir / "manifest.json").stat().st_mtime_ns
        success_path = date_dir / "_SUCCESS"
        success_stat = success_path.stat()
        if success_stat.st_mtime_ns < manifest_mtime:
            os.utime(
                success_path,
                ns=(manifest_mtime + 1, manifest_mtime + 1),
            )
    except OSError:
        pass
    return True, "finalized"


class DateContext:
    """Per-day recording state: cursor, pending rows, flush/finalize."""

    def __init__(self, out_root: Path, date_str: str, ring_epoch: int):
        self.out_root = out_root
        self.date_str = date_str
        self.dir_path = out_root / date_str
        self.streams: Dict[str, Dict[str, int]] = {}
        self.cursor_loaded = False
        self.pending: List[Tuple[Any, ...]] = []
        self.rows_written = 0
        self.ring_epoch = ring_epoch
        self.needs_save = False

    @property
    def cursor_path(self) -> Path:
        return self.dir_path / "_cursor.json"

    def load_cursor(self, ring_epoch: int) -> None:
        if self.cursor_loaded:
            return
        self.ring_epoch = ring_epoch
        loaded = False
        if self.cursor_path.is_file():
            try:
                parsed = json.loads(self.cursor_path.read_text(encoding="utf-8"))
                streams = parsed.get("streams", {})
                if isinstance(streams, dict):
                    for key, value in streams.items():
                        if not isinstance(value, dict):
                            continue
                        self.streams[str(key)] = {
                            "epoch": int(value.get("epoch", ring_epoch)),
                            "seq": int(value.get("seq", 0)),
                        }
                    self.rows_written = int(parsed.get("rows_written", 0))
                    loaded = True
            except Exception as error:  # noqa: BLE001
                log_warn(
                    f"cursor for {self.date_str} unreadable ({error}); "
                    "rebuilding from existing parts"
                )
        if not loaded:
            self.streams = _scan_parts_for_cursor(self.dir_path, ring_epoch)
            self.rows_written = self._count_part_rows()
            self.needs_save = True
        self.cursor_loaded = True

    def _count_part_rows(self) -> int:
        total = 0
        parts = _part_files(self.dir_path)
        if not parts:
            return 0
        import duckdb

        con = duckdb.connect()
        try:
            for part in parts:
                try:
                    row = con.execute(
                        f"SELECT COUNT(*) FROM read_parquet('{_sql_escape(part)}')"
                    ).fetchone()
                    total += int(row[0])
                except Exception:  # noqa: BLE001
                    continue
        finally:
            con.close()
        return total

    def get_stream(self, key: str, ring_epoch: int) -> Dict[str, int]:
        state = self.streams.get(key)
        if state is None:
            state = {"epoch": ring_epoch, "seq": 0}
            self.streams[key] = state
            self.needs_save = True
        elif state.get("epoch") != ring_epoch:
            log_warn(
                f"epoch change for {self.date_str} stream {key}: "
                f"{state.get('epoch')} -> {ring_epoch}; resyncing"
            )
            state = {"epoch": ring_epoch, "seq": 0}
            self.streams[key] = state
            self.needs_save = True
        return state

    def save_cursor(self, ring_epoch: int) -> None:
        if not self.dir_path.is_dir():
            return
        payload = {
            "version": 1,
            "date": self.date_str,
            "epoch": ring_epoch,
            "streams": self.streams,
            "rows_written": self.rows_written,
            "updated_at": datetime.now(timezone.utc).strftime(
                "%Y-%m-%dT%H:%M:%S.%fZ"
            ),
        }
        try:
            _atomic_write_json(self.cursor_path, payload)
            self.needs_save = False
        except Exception as error:  # noqa: BLE001
            log_error(f"failed to persist cursor for {self.date_str}: {error}")

    def persist_cursor_if_needed(self, ring_epoch: int) -> None:
        if self.needs_save and self.dir_path.is_dir():
            self.save_cursor(ring_epoch)

    def _next_part_path(self, seq_min: int, seq_max: int) -> Path:
        end = seq_max
        while True:
            candidate = self.dir_path / f"part-{seq_min}-{end}.parquet"
            if not candidate.exists():
                return candidate
            end += 1

    def flush(self, ring_epoch: int) -> bool:
        if not self.pending:
            return True
        try:
            self.dir_path.mkdir(parents=True, exist_ok=True)
            rows = list(self.pending)
            seqs = [int(row[COLUMNS.index("seq")]) for row in rows]
            part_path = self._next_part_path(min(seqs), max(seqs))
            write_parquet_part(part_path, rows)
            self.pending = []
            self.rows_written += len(rows)
            self.save_cursor(ring_epoch)
            write_manifest(self.out_root, self.date_str)
            return True
        except Exception as error:  # noqa: BLE001
            log_error(
                f"flush failed for {self.date_str} "
                f"({len(self.pending)} rows kept for retry): {error}"
            )
            return False

    def finalize(self, ring_epoch: int) -> bool:
        if not self.flush(ring_epoch):
            return False
        ok, message = finalize_date(self.out_root, self.date_str)
        if not ok:
            log_error(f"finalize failed for {self.date_str}: {message}")
        return ok


class Recorder:
    def __init__(self, config: Dict[str, Any]):
        self.config = config
        self.out_root = Path(config["out_root"])
        self._reader: Optional[client.ShmReader] = None
        self._reader_ident: Optional[Tuple[int, int]] = None
        self._reader_epoch: Optional[int] = None
        self._last_position = 0
        self._symbols: Optional[Dict[str, str]] = None
        self._symbols_loaded = False
        self.active_ctx: Optional[DateContext] = None
        self.frame_errors = 0
        self.bad_symbols = 0
        self.duplicates = 0
        self.fallback_frames = 0
        self.records_written = 0

    # -- reader lifecycle -------------------------------------------------

    def _close_reader(self) -> None:
        if self._reader is not None:
            try:
                self._reader.close()
            except Exception:  # noqa: BLE001
                pass
        self._reader = None
        self._reader_ident = None
        self._reader_epoch = None
        self._last_position = 0
        self._symbols_loaded = False
        self._symbols = None

    def _ensure_reader(self) -> Optional[client.ShmReader]:
        shm_root = self.config["shm_root"]
        path = os.path.join(shm_root, "trade-cn-quote.shm")
        try:
            stat = os.stat(path)
        except OSError as error:
            if self._reader is not None:
                self._close_reader()
            log_warn(f"quote shm unavailable: {error}")
            return None
        ident = (stat.st_ino, stat.st_size)
        if self._reader is not None and self._reader_ident == ident:
            return self._reader
        self._close_reader()
        try:
            reader = client.ShmReader(shm_root, "quote")
        except (client.ShmError, OSError) as error:
            self.frame_errors += 1
            log_warn(f"failed to open quote shm: {error}")
            return None
        self._reader = reader
        self._reader_ident = ident
        self._reader_epoch = None
        self._last_position = 0
        self._symbols = _load_symbols(shm_root)
        self._symbols_loaded = True
        return reader

    # -- config updates ---------------------------------------------------

    def apply_config(self, new_config: Dict[str, Any]) -> None:
        old = self.config
        if new_config["out_root"] != old["out_root"]:
            # Flush pending rows into the old output root before switching.
            if self.active_ctx is not None and self.active_ctx.pending:
                epoch = self._reader_epoch or self.active_ctx.ring_epoch
                self.active_ctx.flush(epoch)
            self.active_ctx = None
            self.out_root = Path(new_config["out_root"])
            # Re-read the retained ring so the new output starts with its own cursor.
            self._last_position = 0
        if new_config["shm_root"] != old["shm_root"]:
            self._close_reader()
        self.config = new_config

    # -- frame processing -------------------------------------------------

    def _record_frame(self, frame: Dict[str, Any], ring_epoch: int) -> None:
        built = _build_row(frame, self._symbols if self._symbols_loaded else None)
        if built is None:
            self.bad_symbols += 1
            log_warn("dropping frame with invalid or mismatched symbol")
            return
        date_str, row = built
        if (
            self.active_ctx is None
            or self.active_ctx.out_root != self.out_root
            or self.active_ctx.date_str != date_str
        ):
            if self.active_ctx is not None:
                if not self.active_ctx.finalize(ring_epoch):
                    log_warn(
                        f"could not finalize {self.active_ctx.date_str} "
                        "on date switch"
                    )
            ctx = DateContext(self.out_root, date_str, ring_epoch)
            ctx.load_cursor(ring_epoch)
            self.active_ctx = ctx
        ctx = self.active_ctx
        assert ctx is not None
        key = _frame_stream_key(frame)
        state = ctx.get_stream(key, ring_epoch)
        seq = int(frame["header"]["seq"])
        if seq <= state["seq"]:
            self.duplicates += 1
            return
        if frame["header"]["symbol_id"] == 0:
            self.fallback_frames += 1
        ctx.pending.append(row)
        state["seq"] = seq
        ctx.needs_save = True
        self.records_written += 1
        # Shard/max part boundaries: flush when pending reaches max_part_rows.
        if len(ctx.pending) >= int(self.config["max_part_rows"]):
            ctx.flush(ring_epoch)

    def _process_frames(
        self, frames: Sequence[Dict[str, Any]], ring_epoch: int
    ) -> None:
        for frame in frames:
            self._record_frame(frame, ring_epoch)

    def poll_shm(self) -> int:
        reader = self._ensure_reader()
        if reader is None:
            return 0
        try:
            header = reader.header()
        except (client.ShmError, OSError) as error:
            self.frame_errors += 1
            log_warn(f"quote shm header error: {error}")
            self._close_reader()
            return 0
        epoch = int(header["epoch"])
        if self._reader_epoch != epoch:
            self._reader_epoch = epoch
            self._last_position = 0
        write_count = int(header["write_count"])
        if write_count <= 0:
            return 0
        slot_count = int(header["slot_count"])
        oldest = max(1, write_count - slot_count + 1)
        if self._last_position == 0:
            start = oldest
        elif write_count < self._last_position:
            # Writer reset write_count (ring recreated); resync from retained.
            start = oldest
            self._last_position = 0
        else:
            start = self._last_position + 1
            if start < oldest:
                log_warn(
                    f"quote ring overwritten: positions {start}..{oldest - 1} lost "
                    f"(write_count={write_count}, slot_count={slot_count})"
                )
                start = oldest
        if start > write_count:
            return 0
        frames: List[Dict[str, Any]] = []
        for position in range(start, write_count + 1):
            index = (position - 1) % slot_count
            try:
                frame = reader._read_slot(index)  # read-only mmap access
            except (client.ShmError, OSError) as error:
                self.frame_errors += 1
                log_warn(f"bad frame at position {position}: {error}")
                continue
            if frame is not None:
                frames.append(frame)
        self._last_position = write_count
        self._process_frames(frames, epoch)
        return len(frames)

    # -- modes ------------------------------------------------------------

    def flush_active(self) -> bool:
        if self.active_ctx is None:
            return True
        epoch = self._reader_epoch or self.active_ctx.ring_epoch
        return self.active_ctx.flush(epoch)

    def run_once(self) -> bool:
        self.poll_shm()
        ok = self.flush_active()
        if self.active_ctx is not None:
            epoch = self._reader_epoch or self.active_ctx.ring_epoch
            self.active_ctx.persist_cursor_if_needed(epoch)
        return ok

    def finalize_date_arg(self, date_str: str) -> bool:
        ok, message = finalize_date(self.out_root, date_str)
        if not ok:
            log_error(f"finalize {date_str}: {message}")
        return ok

    def prune(self) -> int:
        retention_days = int(self.config["retention_days"])
        today = datetime.now(SH_TZ).date()
        cutoff = today - timedelta(days=retention_days)
        removed = 0
        if not self.out_root.is_dir():
            return 0
        for entry in sorted(self.out_root.iterdir()):
            if not entry.is_dir() or not DATE_RE.match(entry.name):
                continue
            try:
                parsed = datetime.strptime(entry.name, "%Y-%m-%d").date()
            except ValueError:
                continue
            if parsed.isoformat() != entry.name:
                continue
            if parsed >= cutoff:
                continue
            if not (entry / "_SUCCESS").is_file():
                log_warn(
                    f"prune: keeping {entry.name} without _SUCCESS (fail-closed)"
                )
                continue
            try:
                shutil.rmtree(entry)
                removed += 1
            except OSError as error:
                log_warn(f"prune: failed to remove {entry}: {error}")
        return removed

    def status(self) -> Dict[str, Any]:
        dates: List[Dict[str, Any]] = []
        if self.out_root.is_dir():
            for entry in sorted(self.out_root.iterdir()):
                if not entry.is_dir() or not DATE_RE.match(entry.name):
                    continue
                parts = _part_files(entry)
                total_bytes = sum(p.stat().st_size for p in parts)
                total_rows: Optional[int] = None
                manifest_path = entry / "manifest.json"
                if manifest_path.is_file():
                    try:
                        manifest = json.loads(
                            manifest_path.read_text(encoding="utf-8")
                        )
                        total_rows = int(manifest.get("total_rows", 0))
                    except Exception:  # noqa: BLE001
                        total_rows = None
                dates.append(
                    {
                        "date": entry.name,
                        "success": (entry / "_SUCCESS").is_file(),
                        "parts": len(parts),
                        "rows": total_rows,
                        "bytes": total_bytes,
                    }
                )
        return {
            "tool": TOOL_NAME,
            "version": TOOL_VERSION,
            "out_root": str(self.out_root),
            "retention_days": int(self.config["retention_days"]),
            "dates": dates,
        }

    def run_continuous(self, config_path: Path) -> int:
        stop = {"flag": False}

        def _handle_signal(_signum: int, _frame: Any) -> None:
            stop["flag"] = True

        old_handlers = {}
        for sig in (signal.SIGTERM, signal.SIGINT):
            try:
                old_handlers[sig] = signal.signal(sig, _handle_signal)
            except (ValueError, OSError):
                pass
        try:
            last_config_mtime = self._config_mtime(config_path)
            last_flush = time.monotonic()
            while not stop["flag"]:
                mtime = self._config_mtime(config_path)
                if mtime is not None and mtime != last_config_mtime:
                    last_config_mtime = mtime
                    try:
                        new_config = load_config(config_path, require_all=True)
                    except ConfigError as error:
                        log_warn(
                            f"config reload rejected (invalid config), "
                            f"keeping previous values: {error}"
                        )
                    else:
                        self.apply_config(new_config)
                self.poll_shm()
                now = time.monotonic()
                ctx = self.active_ctx
                if ctx is not None and ctx.pending:
                    if (
                        now - last_flush >= float(self.config["flush_secs"])
                        or len(ctx.pending) >= int(self.config["max_part_rows"])
                    ):
                        if self.flush_active():
                            last_flush = now
                elif ctx is not None:
                    epoch = self._reader_epoch or ctx.ring_epoch
                    ctx.persist_cursor_if_needed(epoch)
                sleep_secs = float(self.config["poll_ms"]) / 1000.0
                deadline = time.monotonic() + sleep_secs
                while not stop["flag"] and time.monotonic() < deadline:
                    time.sleep(min(0.05, max(0.0, deadline - time.monotonic())))
            self.flush_active()
        finally:
            for sig, handler in old_handlers.items():
                try:
                    signal.signal(sig, handler)
                except (ValueError, OSError):
                    pass
            self._close_reader()
        return 0

    @staticmethod
    def _config_mtime(config_path: Path) -> Optional[int]:
        try:
            return config_path.stat().st_mtime_ns
        except OSError:
            return None


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Track C A-share 5-level quote SHM book recorder"
    )
    parser.add_argument("--config", required=True, help="JSON configuration file")
    parser.add_argument(
        "--once",
        action="store_true",
        help="read current ring increment, flush, and exit",
    )
    parser.add_argument(
        "--finalize-date",
        metavar="YYYY-MM-DD",
        help="write manifest + _SUCCESS for a completed trading day",
    )
    parser.add_argument(
        "--prune",
        action="store_true",
        help="remove expired date directories that carry _SUCCESS",
    )
    parser.add_argument(
        "--status",
        action="store_true",
        help="print a read-only summary JSON and exit",
    )
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    config_path = Path(args.config)
    try:
        config = load_config(config_path, require_all=False)
    except ConfigError as error:
        log_warn(f"invalid config at startup ({error}); using defaults")
        config = _validate_config(dict(DEFAULT_CONFIG), require_all=False)

    recorder = Recorder(config)
    try:
        if args.status:
            summary = recorder.status()
            print(
                json.dumps(summary, ensure_ascii=False, sort_keys=True),
                flush=True,
            )
            return 0
        if args.finalize_date:
            try:
                date_str = parse_date_arg(args.finalize_date)
            except ValueError as error:
                log_error(str(error))
                return 2
            ok = recorder.finalize_date_arg(date_str)
            return 0 if ok else 1
        if args.once:
            ok = recorder.run_once()
            if args.prune:
                recorder.prune()
            return 0 if ok else 1
        if args.prune:
            recorder.prune()
            return 0
        return recorder.run_continuous(config_path)
    finally:
        recorder._close_reader()


if __name__ == "__main__":
    sys.exit(main())
