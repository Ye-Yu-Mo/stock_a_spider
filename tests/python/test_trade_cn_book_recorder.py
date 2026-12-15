#!/usr/bin/env python3
"""M7 red tests — Track C 5-level book quote recorder (`scripts/trade_cn_book_recorder.py`).

Offline unittest suite; no network, no PostgreSQL. Parquet files are read back
with duckdb (CI installs the duckdb wheel).

Run from the repository root:
    python3 -m unittest discover -s tests/python -p 'test_*.py' -v

Contract exercised by these tests (see TODO-M7.md + docs/a-online-frame-contract.md):
  * CLI: ``--config <json>`` with ``--once`` | ``--finalize-date YYYY-MM-DD`` |
    ``--prune``. Read-only on the SHM root (never writes trade-cn-*.shm or
    trade-cn-symbols.json).
  * Config JSON keys: ``shm_root``, ``out_root``, ``flush_secs``,
    ``retention_days``, ``poll_ms``, ``shard_rows``, ``max_part_rows`` (all but
    ``shm_root``/``out_root`` have defaults). Reloaded when mtime changes;
    invalid JSON keeps the previous values and logs a warning to stderr.
  * Output layout: ``<out_root>/<YYYY-MM-DD>/part-<seq-start>-<seq-end>.parquet``
    (zstd), ``manifest.json``, ``_cursor.json``, and ``_SUCCESS`` only after an
    explicit finalize (``--finalize-date`` or date switch to the next day).
  * Date is ``ts_exchange_ms`` in Asia/Shanghai; if missing/0, ``ts_recv_ms``
    selects the date.
  * Column order / fixed-point / flattened 5 levels is locked below. Missing
    book levels are NULL (None) for both price and volume.
  * ``manifest.json``: schema_version=1, dataset="cn/book_quote_5l", date,
    files[{name, rows, sha256, min_ts, max_ts}], total_rows,
    min_ts_exchange_ms, max_ts_exchange_ms, min_ts_recv_ms, max_ts_recv_ms,
    symbols (list of canonical symbols), created_at, tool, version.
    Per-file ``min_ts``/``max_ts`` are the file's min/max ``ts_exchange_ms``.
  * ``_SUCCESS`` is JSON with at least ``date``, ``manifest_sha256`` (sha256 of
    manifest.json bytes) and ``total_rows``.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "python"))

import trade_cn_shm as client  # noqa: E402

SCRIPT = REPO_ROOT / "scripts" / "trade_cn_book_recorder.py"
DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
PART_RE = re.compile(r"^part-\d+-\d+\.parquet$")

SH_TZ = timezone(timedelta(hours=8))
SHM_HEADER = struct.Struct(">4sBBHIIQQQQ16s")
SLOT_HEADER = struct.Struct(">QII")
FRAME_PREFIX = struct.Struct(">IBBBHQqqHI")

SYMBOLS_JSON = json.dumps(
    {"version": 1, "symbols": {"1": "SSE:560010", "2": "SZSE:000001"}},
    separators=(",", ":"),
    sort_keys=True,
).encode()

EXPECTED_COLUMNS = [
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


# ---------------------------------------------------------------------------
# Helpers: timestamps, protobuf/frame/ring synthesis, recorder invocation
# ---------------------------------------------------------------------------


def sh_ts(
    year: int,
    month: int,
    day: int,
    hour: int = 10,
    minute: int = 0,
    second: int = 0,
    ms: int = 0,
) -> int:
    """Epoch milliseconds for an Asia/Shanghai wall clock time."""
    dt = datetime(year, month, day, hour, minute, second, ms * 1000, tzinfo=SH_TZ)
    return int(dt.timestamp() * 1000)


DAY1 = "2026-12-15"
DAY2 = "2026-12-16"


def _varint(value: int) -> bytes:
    value &= (1 << 64) - 1
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def _field_varint(field_no: int, value: int) -> bytes:
    return _varint((field_no << 3) | 0) + _varint(value)


def _field_bytes(field_no: int, data: bytes) -> bytes:
    return _varint((field_no << 3) | 2) + _varint(len(data)) + data


def _level_msg(price_e8: int, volume: int) -> bytes:
    return _field_varint(1, price_e8) + _field_varint(2, volume)


def encode_quote_payload(
    symbol: str,
    *,
    last_e8: int = 1234567890,
    open_e8: int = 1230000000,
    high_e8: int = 1240000000,
    low_e8: int = 1225000000,
    bid_e8: int = 1234500000,
    ask_e8: int = 1234600000,
    bid_qty: int = 1500,
    ask_qty: int = 1200,
    total_vol: int = 100000,
    total_amount_e8: int = 123400000000000,
    prev_close_e8: int = 1231000000,
    market: int = 3,
    flags: int = 1,
    in_vol: int = 40000,
    out_vol: int = 60000,
    bids: list[tuple[int, int]] | None = None,
    asks: list[tuple[int, int]] | None = None,
) -> bytes:
    if bids is None:
        bids = [
            (1234500000, 300),
            (1234400000, 500),
            (1234300000, 200),
            (1234200000, 100),
            (1234100000, 400),
        ]
    if asks is None:
        asks = [
            (1234600000, 200),
            (1234700000, 300),
            (1234800000, 100),
            (1234900000, 500),
            (1235000000, 600),
        ]
    body = _field_bytes(1, symbol.encode("utf-8"))
    int_fields = {
        2: last_e8,
        3: open_e8,
        4: high_e8,
        5: low_e8,
        6: bid_e8,
        7: ask_e8,
        8: bid_qty,
        9: ask_qty,
        10: total_vol,
        11: total_amount_e8,
        12: prev_close_e8,
        15: in_vol,
        16: out_vol,
    }
    for field_no in sorted(int_fields):
        body += _field_varint(field_no, int_fields[field_no])
    body += _field_varint(13, market)
    body += _field_varint(14, flags)
    for price_e8, volume in bids:
        body += _field_bytes(17, _level_msg(price_e8, volume))
    for price_e8, volume in asks:
        body += _field_bytes(18, _level_msg(price_e8, volume))
    return body


def make_frame(
    payload: bytes,
    *,
    kind: int = 6,
    flags: int = 1,
    seq: int,
    ts_exchange_ms: int,
    ts_recv_ms: int,
    symbol_id: int,
) -> bytes:
    prefix = FRAME_PREFIX.pack(
        0x514D5A4D,
        1,
        kind,
        flags,
        1,
        seq,
        ts_exchange_ms,
        ts_recv_ms,
        symbol_id,
        len(payload),
    )
    crc = client.crc32c(prefix + payload)
    return prefix + struct.pack(">I", crc) + payload


def quote_frame(
    seq: int,
    *,
    ts_exchange_ms: int,
    ts_recv_ms: int | None = None,
    symbol_id: int = 1,
    symbol: str = "SSE:560010",
    envelope_flags: int = 1,
    **payload_overrides,
) -> bytes:
    if ts_recv_ms is None:
        ts_recv_ms = ts_exchange_ms + 7
    payload = encode_quote_payload(symbol, **payload_overrides)
    return make_frame(
        payload,
        kind=6,
        flags=envelope_flags,
        seq=seq,
        ts_exchange_ms=ts_exchange_ms,
        ts_recv_ms=ts_recv_ms,
        symbol_id=symbol_id,
    )


def _symbols_sha() -> int:
    return int.from_bytes(hashlib.sha256(SYMBOLS_JSON).digest()[:8], "big")


def write_symbols(root: Path) -> None:
    (root / "trade-cn-symbols.json").write_bytes(SYMBOLS_JSON)


def _ring_bytes(
    frames: list[bytes],
    *,
    epoch: int,
    slot_count: int,
    slot_size: int,
    dropped: int = 0,
) -> bytes:
    data = bytearray(64 + slot_count * (16 + slot_size))
    SHM_HEADER.pack_into(
        data,
        0,
        b"QMSM",
        1,
        6,  # quote kind
        64,
        slot_count,
        slot_size,
        epoch,
        len(frames),
        dropped,
        _symbols_sha(),
        b"\x00" * 16,
    )
    for position, raw in enumerate(frames):
        if len(raw) > slot_size:
            raise AssertionError(f"frame {len(raw)}B exceeds slot_size {slot_size}")
        index = position % slot_count
        offset = 64 + index * (16 + slot_size)
        SLOT_HEADER.pack_into(data, offset, 2, len(raw), client.crc32c(raw))
        data[offset + 16 : offset + 16 + len(raw)] = raw
    return bytes(data)


def write_ring(
    root: Path,
    frames: list[bytes],
    *,
    epoch: int = 1,
    slot_count: int = 64,
    slot_size: int = 1024,
    dropped: int = 0,
) -> Path:
    """Create or rewrite (in place, same length) the quote SHM ring."""
    root.mkdir(parents=True, exist_ok=True)
    write_symbols(root)
    data = _ring_bytes(
        frames,
        epoch=epoch,
        slot_count=slot_count,
        slot_size=slot_size,
        dropped=dropped,
    )
    path = root / "trade-cn-quote.shm"
    if path.exists():
        # Rewrite in place so a recorder holding an mmap still observes it.
        if path.stat().st_size != len(data):
            path.write_bytes(data)
        else:
            with open(path, "r+b") as handle:
                handle.write(data)
                handle.flush()
                os.fsync(handle.fileno())
    else:
        path.write_bytes(data)
    return path


def write_config(path: Path, cfg: dict, mtime: float | None = None) -> None:
    write_config_text(path, json.dumps(cfg, indent=1), mtime=mtime)


def write_config_text(path: Path, text: str, mtime: float | None = None) -> None:
    # Atomic replace so a polling recorder never reads a half-written file.
    tmp_path = path.with_suffix(path.suffix + ".tmp")
    tmp_path.write_text(text, encoding="utf-8")
    if mtime is not None:
        os.utime(tmp_path, (mtime, mtime))
    os.replace(tmp_path, path)


def run_recorder(
    config: Path,
    *args: str,
    timeout: float = 30.0,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), "--config", str(config), *args],
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def sql_str(value: Path) -> str:
    return str(value).replace("'", "''")


def read_parquet(path: Path) -> tuple[list[str], list[dict]]:
    import duckdb

    con = duckdb.connect()
    try:
        cur = con.execute(f"SELECT * FROM read_parquet('{sql_str(path)}')")
        columns = [desc[0] for desc in cur.description]
        rows = [dict(zip(columns, row)) for row in cur.fetchall()]
        return columns, rows
    finally:
        con.close()


def parquet_compressions(path: Path) -> set[str]:
    import duckdb

    con = duckdb.connect()
    try:
        cur = con.execute(
            f"SELECT DISTINCT compression FROM parquet_metadata('{sql_str(path)}')"
        )
        return {str(row[0]).upper() for row in cur.fetchall()}
    finally:
        con.close()


def part_files(date_dir: Path) -> list[Path]:
    if not date_dir.is_dir():
        return []
    return sorted(p for p in date_dir.iterdir() if p.name.endswith(".parquet"))


def read_date_rows(date_dir: Path) -> list[dict]:
    rows: list[dict] = []
    for path in part_files(date_dir):
        _, file_rows = read_parquet(path)
        rows.extend(file_rows)
    return rows


def wait_until(predicate, timeout: float = 15.0, interval: float = 0.05) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            if predicate():
                return True
        except Exception:
            pass
        time.sleep(interval)
    return False


class RecorderTestCase(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="trade-cn-m7-py-")
        self.tmp = Path(self._tmp.name)
        self.shm_root = self.tmp / "shm"
        self.out_root = self.tmp / "book"
        self.config_path = self.tmp / "recorder.json"

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def default_config(self, **overrides) -> dict:
        cfg = {
            "shm_root": str(self.shm_root),
            "out_root": str(self.out_root),
            "flush_secs": 1,
            "retention_days": 30,
            "poll_ms": 50,
            "shard_rows": 20000,
            "max_part_rows": 20000,
        }
        cfg.update(overrides)
        return cfg

    def assert_ok(self, proc: subprocess.CompletedProcess[str]) -> None:
        self.assertEqual(
            proc.returncode,
            0,
            msg=(
                f"recorder exited {proc.returncode}\n"
                f"--- stdout ---\n{proc.stdout}\n--- stderr ---\n{proc.stderr}"
            ),
        )

    def date_dir(self, date: str, out_root: Path | None = None) -> Path:
        return (out_root or self.out_root) / date


class BasicRecordingTests(RecorderTestCase):
    def _record_one_vector_quote(self) -> tuple[Path, list[dict]]:
        ts_ex = sh_ts(2026, 12, 15, 10, 0, 0, 123)
        ts_recv = ts_ex + 333
        write_ring(
            self.shm_root,
            [
                quote_frame(
                    42,
                    ts_exchange_ms=ts_ex,
                    ts_recv_ms=ts_recv,
                    symbol_id=1,
                    symbol="SSE:560010",
                    last_e8=1234567890,
                    open_e8=1230000000,
                    high_e8=1240000000,
                    low_e8=1225000000,
                    bid_e8=1234500000,
                    ask_e8=1234600000,
                    bid_qty=1500,
                    ask_qty=1200,
                    total_vol=100000,
                    total_amount_e8=123400000000000,
                    prev_close_e8=1231000000,
                    market=3,
                    flags=1,
                    in_vol=40000,
                    out_vol=60000,
                )
            ],
        )
        write_config(self.config_path, self.default_config())
        proc = run_recorder(self.config_path, "--once")
        self.assert_ok(proc)
        rows = read_date_rows(self.date_dir(DAY1))
        return self.date_dir(DAY1), rows

    def test_quote_columns_fixedpoint_and_five_levels_parquet_roundtrip(self) -> None:
        date_dir, rows = self._record_one_vector_quote()
        parts = part_files(date_dir)
        self.assertEqual(len(parts), 1, msg=f"parts={parts}")
        part = parts[0]
        self.assertRegex(part.name, PART_RE)

        columns, file_rows = read_parquet(part)
        self.assertEqual(columns, EXPECTED_COLUMNS)
        self.assertEqual(len(file_rows), 1)
        row = file_rows[0]

        ts_ex = sh_ts(2026, 12, 15, 10, 0, 0, 123)
        expected = {
            "ts_exchange_ms": ts_ex,
            "ts_recv_ms": ts_ex + 333,
            "seq": 42,
            "symbol_id": 1,
            "symbol": "SSE:560010",
            "market": 3,
            "price_e8": 1234567890,
            "open_e8": 1230000000,
            "high_e8": 1240000000,
            "low_e8": 1225000000,
            "prev_close_e8": 1231000000,
            "total_vol": 100000,
            "total_amount_e8": 123400000000000,
            "in_vol": 40000,
            "out_vol": 60000,
            "bid_e8": 1234500000,
            "ask_e8": 1234600000,
            "bid_qty": 1500,
            "ask_qty": 1200,
            "bid1_price_e8": 1234500000,
            "bid1_vol": 300,
            "bid2_price_e8": 1234400000,
            "bid2_vol": 500,
            "bid3_price_e8": 1234300000,
            "bid3_vol": 200,
            "bid4_price_e8": 1234200000,
            "bid4_vol": 100,
            "bid5_price_e8": 1234100000,
            "bid5_vol": 400,
            "ask1_price_e8": 1234600000,
            "ask1_vol": 200,
            "ask2_price_e8": 1234700000,
            "ask2_vol": 300,
            "ask3_price_e8": 1234800000,
            "ask3_vol": 100,
            "ask4_price_e8": 1234900000,
            "ask4_vol": 500,
            "ask5_price_e8": 1235000000,
            "ask5_vol": 600,
            "flags": 1,
        }
        self.assertEqual(set(expected), set(EXPECTED_COLUMNS))
        for key, value in expected.items():
            with self.subTest(column=key):
                self.assertEqual(row[key], value)
                self.assertEqual(type(row[key]), type(value))

        # Fixed-point values are stored as integers (not float/Decimal).
        for key in EXPECTED_COLUMNS:
            if key == "symbol":
                continue
            with self.subTest(int_column=key):
                self.assertIsInstance(row[key], int)

        # zstd-compressed Parquet.
        self.assertEqual(parquet_compressions(part), {"ZSTD"})

        # in_vol + out_vol == total_vol is carried through unchanged.
        self.assertEqual(row["in_vol"] + row["out_vol"], row["total_vol"])

    def test_fallback_symbol_id_zero_recorded_by_payload_symbol(self) -> None:
        ts = sh_ts(2026, 12, 15, 10, 5, 0, 1)
        write_ring(
            self.shm_root,
            [
                quote_frame(
                    1,
                    ts_exchange_ms=ts,
                    symbol_id=0,
                    symbol="SZSE:000001",
                    last_e8=1110000000,
                    market=4,
                ),
                quote_frame(
                    2,
                    ts_exchange_ms=ts + 1000,
                    symbol_id=0,
                    symbol="SSE:560010",
                    last_e8=2220000000,
                    market=3,
                ),
                quote_frame(
                    3,
                    ts_exchange_ms=ts + 2000,
                    symbol_id=1,
                    symbol="SSE:560010",
                    last_e8=3330000000,
                    market=3,
                ),
            ],
        )
        write_config(self.config_path, self.default_config())
        proc = run_recorder(self.config_path, "--once")
        self.assert_ok(proc)

        rows = read_date_rows(self.date_dir(DAY1))
        self.assertEqual(len(rows), 3, msg=f"rows={rows}")
        by_seq = {row["seq"]: row for row in rows}
        self.assertEqual(by_seq[1]["symbol_id"], 0)
        self.assertEqual(by_seq[1]["symbol"], "SZSE:000001")
        self.assertEqual(by_seq[1]["market"], 4)
        self.assertEqual(by_seq[1]["price_e8"], 1110000000)
        self.assertEqual(by_seq[2]["symbol_id"], 0)
        self.assertEqual(by_seq[2]["symbol"], "SSE:560010")
        self.assertEqual(by_seq[2]["price_e8"], 2220000000)
        self.assertEqual(by_seq[3]["symbol_id"], 1)
        self.assertEqual(by_seq[3]["symbol"], "SSE:560010")
        self.assertEqual(by_seq[3]["price_e8"], 3330000000)

        # Fallback stream keys are keyed by canonical topic, so seq 2 and 3
        # (same symbol, different symbol_id streams) both survive.
        self.assertEqual({row["symbol"] for row in rows}, {"SZSE:000001", "SSE:560010"})

    def test_missing_book_levels_are_nulls(self) -> None:
        ts = sh_ts(2026, 12, 15, 10, 6, 0, 0)
        write_ring(
            self.shm_root,
            [
                quote_frame(
                    10,
                    ts_exchange_ms=ts,
                    symbol_id=2,
                    symbol="SZSE:000001",
                    market=4,
                    bids=[(1110000000, 100), (1109900000, 200), (1109800000, 300)],
                    asks=[(1110100000, 400), (1110200000, 500)],
                    bid_e8=1110000000,
                    ask_e8=1110100000,
                    bid_qty=100,
                    ask_qty=400,
                )
            ],
        )
        write_config(self.config_path, self.default_config())
        proc = run_recorder(self.config_path, "--once")
        self.assert_ok(proc)

        rows = read_date_rows(self.date_dir(DAY1))
        self.assertEqual(len(rows), 1)
        row = rows[0]
        self.assertEqual(row["bid1_price_e8"], 1110000000)
        self.assertEqual(row["bid1_vol"], 100)
        self.assertEqual(row["bid3_price_e8"], 1109800000)
        self.assertEqual(row["bid3_vol"], 300)
        for level in (4, 5):
            self.assertIsNone(row[f"bid{level}_price_e8"])
            self.assertIsNone(row[f"bid{level}_vol"])
            self.assertIsNone(row[f"ask{level}_price_e8"])
            self.assertIsNone(row[f"ask{level}_vol"])
        self.assertEqual(row["ask2_price_e8"], 1110200000)
        self.assertEqual(row["ask2_vol"], 500)
        self.assertIsNone(row["ask3_price_e8"])
        self.assertIsNone(row["ask3_vol"])

    def test_shm_files_are_opened_read_only(self) -> None:
        ts = sh_ts(2026, 12, 15, 10, 7, 0, 0)
        ring_path = write_ring(
            self.shm_root, [quote_frame(1, ts_exchange_ms=ts, symbol_id=1)]
        )
        symbols_path = self.shm_root / "trade-cn-symbols.json"
        before_ring = ring_path.read_bytes()
        before_symbols = symbols_path.read_bytes()
        ring_stat = ring_path.stat()
        symbols_stat = symbols_path.stat()

        write_config(self.config_path, self.default_config())
        self.assert_ok(run_recorder(self.config_path, "--once"))
        self.assert_ok(run_recorder(self.config_path, "--once", "--prune"))

        self.assertEqual(ring_path.read_bytes(), before_ring)
        self.assertEqual(symbols_path.read_bytes(), before_symbols)
        self.assertEqual(ring_path.stat().st_mtime_ns, ring_stat.st_mtime_ns)
        self.assertEqual(symbols_path.stat().st_mtime_ns, symbols_stat.st_mtime_ns)

    def test_minimal_config_uses_defaults(self) -> None:
        ts = sh_ts(2026, 12, 15, 10, 8, 0, 0)
        write_ring(self.shm_root, [quote_frame(1, ts_exchange_ms=ts, symbol_id=1)])
        write_config(
            self.config_path,
            {"shm_root": str(self.shm_root), "out_root": str(self.out_root)},
        )
        proc = run_recorder(self.config_path, "--once")
        self.assert_ok(proc)
        rows = read_date_rows(self.date_dir(DAY1))
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["seq"], 1)


class ManifestAndSuccessTests(RecorderTestCase):
    def test_manifest_matches_parquet_bytes_and_rows(self) -> None:
        ts = sh_ts(2026, 12, 15, 10, 10, 0, 0)
        frames = [
            quote_frame(
                1,
                ts_exchange_ms=ts,
                ts_recv_ms=ts + 5,
                symbol_id=1,
                symbol="SSE:560010",
            ),
            quote_frame(
                2,
                ts_exchange_ms=ts + 1000,
                ts_recv_ms=ts + 1010,
                symbol_id=2,
                symbol="SZSE:000001",
                market=4,
            ),
        ]
        write_ring(self.shm_root, frames)
        write_config(self.config_path, self.default_config())
        self.assert_ok(run_recorder(self.config_path, "--once"))

        date_dir = self.date_dir(DAY1)
        manifest_path = date_dir / "manifest.json"
        self.assertTrue(manifest_path.is_file(), msg=f"dir={list(date_dir.iterdir())}")
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))

        self.assertEqual(manifest["schema_version"], 1)
        self.assertEqual(manifest["dataset"], "cn/book_quote_5l")
        self.assertEqual(manifest["date"], DAY1)
        self.assertEqual(manifest["total_rows"], 2)
        self.assertEqual(manifest["min_ts_exchange_ms"], ts)
        self.assertEqual(manifest["max_ts_exchange_ms"], ts + 1000)
        self.assertEqual(manifest["min_ts_recv_ms"], ts + 5)
        self.assertEqual(manifest["max_ts_recv_ms"], ts + 1010)
        self.assertEqual(set(manifest["symbols"]), {"SSE:560010", "SZSE:000001"})
        self.assertTrue(manifest["created_at"])
        self.assertTrue(manifest["tool"])
        self.assertTrue(manifest["version"])

        files = manifest["files"]
        self.assertIsInstance(files, list)
        self.assertEqual(len(files), len(part_files(date_dir)))
        total_rows = 0
        all_rows: list[dict] = []
        for entry in files:
            part = date_dir / entry["name"]
            self.assertTrue(part.is_file(), msg=f"missing {part}")
            data = part.read_bytes()
            self.assertEqual(entry["sha256"], hashlib.sha256(data).hexdigest())
            _, rows = read_parquet(part)
            self.assertEqual(entry["rows"], len(rows))
            self.assertEqual(entry["min_ts"], min(r["ts_exchange_ms"] for r in rows))
            self.assertEqual(entry["max_ts"], max(r["ts_exchange_ms"] for r in rows))
            total_rows += entry["rows"]
            all_rows.extend(rows)
        self.assertEqual(total_rows, manifest["total_rows"])
        self.assertEqual(sorted(r["seq"] for r in all_rows), [1, 2])

        # _SUCCESS is not written until an explicit finalize / date switch.
        self.assertFalse((date_dir / "_SUCCESS").exists())
        self.assertTrue((date_dir / "_cursor.json").is_file())
        cursor = json.loads((date_dir / "_cursor.json").read_text(encoding="utf-8"))
        self.assertIsInstance(cursor, dict)


class CursorLifecycleTests(RecorderTestCase):
    def _write_frames(self, seqs: list[int], *, ts_base: int, epoch: int = 1) -> None:
        frames = [
            quote_frame(seq, ts_exchange_ms=ts_base + seq * 1000, symbol_id=1)
            for seq in seqs
        ]
        write_ring(self.shm_root, frames, epoch=epoch)

    def test_restart_cursor_resumes_and_dedups(self) -> None:
        ts = sh_ts(2026, 12, 15, 10, 20, 0, 0)
        self._write_frames([1, 2], ts_base=ts)
        write_config(self.config_path, self.default_config())
        self.assert_ok(run_recorder(self.config_path, "--once"))
        self.assertEqual(
            sorted(r["seq"] for r in read_date_rows(self.date_dir(DAY1))), [1, 2]
        )

        # Same ring, restart: no duplicate rows.
        self.assert_ok(run_recorder(self.config_path, "--once"))
        rows = read_date_rows(self.date_dir(DAY1))
        self.assertEqual(sorted(r["seq"] for r in rows), [1, 2])
        self.assertEqual(len(rows), 2)

        # New frames appended in the same epoch: only the new ones are written.
        self._write_frames([1, 2, 3, 4], ts_base=ts)
        self.assert_ok(run_recorder(self.config_path, "--once"))
        rows = read_date_rows(self.date_dir(DAY1))
        self.assertEqual(sorted(r["seq"] for r in rows), [1, 2, 3, 4])
        self.assertEqual(len(rows), 4)

    def test_duplicate_frame_in_ring_is_deduplicated(self) -> None:
        ts = sh_ts(2026, 12, 15, 10, 21, 0, 0)
        frames = [
            quote_frame(1, ts_exchange_ms=ts),
            quote_frame(2, ts_exchange_ms=ts + 1000),
            quote_frame(2, ts_exchange_ms=ts + 1000),
        ]
        write_ring(self.shm_root, frames)
        write_config(self.config_path, self.default_config())
        self.assert_ok(run_recorder(self.config_path, "--once"))
        rows = read_date_rows(self.date_dir(DAY1))
        self.assertEqual(sorted(r["seq"] for r in rows), [1, 2])
        self.assertEqual(len(rows), 2)

    def test_cursor_loss_rebuilds_from_existing_parts_without_duplicates(self) -> None:
        ts = sh_ts(2026, 12, 15, 10, 22, 0, 0)
        self._write_frames([1, 2], ts_base=ts)
        write_config(self.config_path, self.default_config())
        self.assert_ok(run_recorder(self.config_path, "--once"))
        date_dir = self.date_dir(DAY1)
        cursor_path = date_dir / "_cursor.json"
        self.assertTrue(cursor_path.is_file())
        cursor_path.unlink()

        # Cursor lost, ring unchanged -> still no duplicates.
        self.assert_ok(run_recorder(self.config_path, "--once"))
        rows = read_date_rows(date_dir)
        self.assertEqual(sorted(r["seq"] for r in rows), [1, 2])
        self.assertEqual(len(rows), 2)

        # Cursor lost and one new frame present -> only seq 3 is appended.
        self._write_frames([1, 2, 3], ts_base=ts)
        cursor_path.unlink()
        self.assert_ok(run_recorder(self.config_path, "--once"))
        rows = read_date_rows(date_dir)
        self.assertEqual(sorted(r["seq"] for r in rows), [1, 2, 3])
        self.assertEqual(len(rows), 3)

    def test_epoch_change_resyncs_stream(self) -> None:
        ts = sh_ts(2026, 12, 15, 10, 23, 0, 0)
        self._write_frames([1, 2], ts_base=ts, epoch=1)
        write_config(self.config_path, self.default_config())
        self.assert_ok(run_recorder(self.config_path, "--once"))
        date_dir = self.date_dir(DAY1)
        self.assertEqual(
            sorted(r["seq"] for r in read_date_rows(date_dir)), [1, 2]
        )

        # Writer restarted: epoch 2 restarts seq from 1.
        ts2 = sh_ts(2026, 12, 15, 10, 24, 0, 0)
        self._write_frames([1, 2], ts_base=ts2, epoch=2)
        self.assert_ok(run_recorder(self.config_path, "--once"))
        rows = read_date_rows(date_dir)
        self.assertEqual(len(rows), 4)
        self.assertEqual(sorted(r["seq"] for r in rows), [1, 1, 2, 2])
        new_rows = [r for r in rows if r["ts_exchange_ms"] >= ts2]
        self.assertEqual(len(new_rows), 2)
        self.assertEqual(sorted(r["seq"] for r in new_rows), [1, 2])


class DateBoundaryAndFinalizeTests(RecorderTestCase):
    def test_date_switch_finalizes_previous_day_in_east8(self) -> None:
        day1_ts = sh_ts(2026, 12, 15, 23, 59, 50, 0)
        day2_ts = sh_ts(2026, 12, 16, 0, 0, 10, 0)
        # 2026-12-15T15:59:59Z == 2026-12-15 23:59:59 +08
        # 2026-12-15T16:00:10Z == 2026-12-16 00:00:10 +08
        write_ring(
            self.shm_root,
            [
                quote_frame(1, ts_exchange_ms=day1_ts, symbol_id=1),
                quote_frame(2, ts_exchange_ms=day1_ts + 1000, symbol_id=1),
                quote_frame(3, ts_exchange_ms=day2_ts, symbol_id=1),
                quote_frame(4, ts_exchange_ms=day2_ts + 1000, symbol_id=1),
            ],
        )
        write_config(self.config_path, self.default_config())
        self.assert_ok(run_recorder(self.config_path, "--once"))

        dir1 = self.date_dir(DAY1)
        dir2 = self.date_dir(DAY2)
        self.assertTrue(dir1.is_dir(), msg=f"out_root={list(self.out_root.iterdir())}")
        self.assertTrue(dir2.is_dir())

        rows1 = read_date_rows(dir1)
        rows2 = read_date_rows(dir2)
        self.assertEqual(sorted(r["seq"] for r in rows1), [1, 2])
        self.assertEqual(sorted(r["seq"] for r in rows2), [3, 4])

        manifest1 = json.loads((dir1 / "manifest.json").read_text(encoding="utf-8"))
        manifest2 = json.loads((dir2 / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest1["date"], DAY1)
        self.assertEqual(manifest2["date"], DAY2)
        self.assertEqual(manifest1["total_rows"], 2)
        self.assertEqual(manifest2["total_rows"], 2)

        # Previous day finalized on date switch; current day not yet.
        success1 = dir1 / "_SUCCESS"
        self.assertTrue(success1.is_file(), msg=f"dir1={list(dir1.iterdir())}")
        self.assertFalse((dir2 / "_SUCCESS").exists())

        payload = json.loads(success1.read_text(encoding="utf-8"))
        manifest_bytes = (dir1 / "manifest.json").read_bytes()
        self.assertEqual(payload["date"], DAY1)
        self.assertEqual(
            payload["manifest_sha256"], hashlib.sha256(manifest_bytes).hexdigest()
        )
        self.assertEqual(payload["total_rows"], manifest1["total_rows"])
        self.assertGreaterEqual(
            success1.stat().st_mtime_ns,
            (dir1 / "manifest.json").stat().st_mtime_ns,
        )

    def test_date_falls_back_to_ts_recv_when_exchange_ts_zero(self) -> None:
        recv_ts = sh_ts(2026, 12, 16, 9, 30, 0, 0)
        write_ring(
            self.shm_root,
            [
                quote_frame(
                    1,
                    ts_exchange_ms=0,
                    ts_recv_ms=recv_ts,
                    symbol_id=1,
                )
            ],
        )
        write_config(self.config_path, self.default_config())
        self.assert_ok(run_recorder(self.config_path, "--once"))
        self.assertTrue(self.date_dir(DAY2).is_dir())
        self.assertFalse(self.date_dir(DAY1).exists())
        rows = read_date_rows(self.date_dir(DAY2))
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["ts_recv_ms"], recv_ts)

    def test_finalize_date_is_idempotent(self) -> None:
        ts = sh_ts(2026, 12, 15, 14, 0, 0, 0)
        write_ring(
            self.shm_root,
            [
                quote_frame(1, ts_exchange_ms=ts, symbol_id=1),
                quote_frame(2, ts_exchange_ms=ts + 1000, symbol_id=1),
            ],
        )
        write_config(self.config_path, self.default_config())
        self.assert_ok(run_recorder(self.config_path, "--once"))

        date_dir = self.date_dir(DAY1)
        self.assertFalse((date_dir / "_SUCCESS").exists())
        parts_before = sorted(p.name for p in part_files(date_dir))

        self.assert_ok(run_recorder(self.config_path, "--finalize-date", DAY1))
        success_path = date_dir / "_SUCCESS"
        self.assertTrue(success_path.is_file())

        manifest_bytes = (date_dir / "manifest.json").read_bytes()
        manifest = json.loads(manifest_bytes.decode("utf-8"))
        payload = json.loads(success_path.read_text(encoding="utf-8"))
        self.assertEqual(payload["date"], DAY1)
        self.assertEqual(
            payload["manifest_sha256"], hashlib.sha256(manifest_bytes).hexdigest()
        )
        self.assertEqual(payload["total_rows"], 2)
        self.assertEqual(manifest["total_rows"], 2)
        self.assertGreaterEqual(
            success_path.stat().st_mtime_ns,
            (date_dir / "manifest.json").stat().st_mtime_ns,
        )

        # Second finalize is a successful no-op with a consistent _SUCCESS.
        self.assert_ok(run_recorder(self.config_path, "--finalize-date", DAY1))
        manifest_bytes_2 = (date_dir / "manifest.json").read_bytes()
        payload_2 = json.loads(success_path.read_text(encoding="utf-8"))
        self.assertEqual(
            payload_2["manifest_sha256"],
            hashlib.sha256(manifest_bytes_2).hexdigest(),
        )
        self.assertEqual(payload_2["total_rows"], 2)
        self.assertEqual(sorted(p.name for p in part_files(date_dir)), parts_before)
        self.assertEqual(len(read_date_rows(date_dir)), 2)


class PruneTests(RecorderTestCase):
    def test_prune_only_removes_expired_dates_with_success(self) -> None:
        today = datetime.now(SH_TZ).date()
        old_with_success = today - timedelta(days=40)
        old_without_success = today - timedelta(days=41)
        recent_with_success = today - timedelta(days=10)
        recent_without_success = today - timedelta(days=5)

        def make_day(day, with_success: bool) -> Path:
            date_dir = self.out_root / day.isoformat()
            date_dir.mkdir(parents=True, exist_ok=True)
            (date_dir / "part-1-1.parquet").write_bytes(b"stub")
            (date_dir / "manifest.json").write_text("{}", encoding="utf-8")
            if with_success:
                (date_dir / "_SUCCESS").write_text("{}", encoding="utf-8")
            return date_dir

        expired = make_day(old_with_success, True)
        expired_no_success = make_day(old_without_success, False)
        recent = make_day(recent_with_success, True)
        recent_no_success = make_day(recent_without_success, False)
        not_a_date = self.out_root / "not-a-date"
        not_a_date.mkdir(parents=True)
        (not_a_date / "_SUCCESS").write_text("{}", encoding="utf-8")

        write_config(self.config_path, self.default_config(retention_days=30))
        proc = run_recorder(self.config_path, "--prune")
        self.assert_ok(proc)

        self.assertFalse(expired.exists(), msg="expired finalized date must be pruned")
        self.assertTrue(
            expired_no_success.exists(),
            msg="expired date without _SUCCESS must be kept (fail-closed)",
        )
        self.assertTrue(recent.exists())
        self.assertTrue(recent_no_success.exists())
        self.assertTrue(not_a_date.exists())


class ConfigHotReloadTests(RecorderTestCase):
    def test_invalid_config_keeps_old_values_and_valid_update_applies(self) -> None:
        date = DAY1
        ts = sh_ts(2026, 12, 15, 11, 0, 0, 0)
        out_a = self.tmp / "book_a"
        out_b = self.tmp / "book_b"
        write_ring(self.shm_root, [quote_frame(1, ts_exchange_ms=ts, symbol_id=1)])

        clock = time.time()
        clock += 2
        write_config(
            self.config_path,
            self.default_config(out_root=str(out_a), flush_secs=1, poll_ms=50),
            mtime=clock,
        )

        log_path = self.tmp / "recorder.log"
        log_handle = open(log_path, "w", encoding="utf-8")
        proc = subprocess.Popen(
            [sys.executable, str(SCRIPT), "--config", str(self.config_path)],
            stdout=log_handle,
            stderr=subprocess.STDOUT,
            text=True,
        )
        try:
            dir_a = out_a / date
            self.assertTrue(
                wait_until(lambda: len(read_date_rows(dir_a)) == 1, timeout=15.0),
                msg=f"initial flush missing; log={log_path.read_text()!r}",
            )

            # Invalid JSON on disk: keep using old config (out_a) and warn.
            clock += 2
            write_config_text(
                self.config_path, "{ this is not valid json", mtime=clock
            )
            write_ring(
                self.shm_root,
                [
                    quote_frame(1, ts_exchange_ms=ts, symbol_id=1),
                    quote_frame(2, ts_exchange_ms=ts + 1000, symbol_id=1),
                ],
            )
            self.assertTrue(
                wait_until(lambda: len(read_date_rows(dir_a)) == 2, timeout=15.0),
                msg=f"old config not retained on invalid reload; log={log_path.read_text()!r}",
            )
            self.assertIsNone(proc.poll(), msg="recorder exited on invalid config")

            # Valid update switching out_root to out_b.
            clock += 2
            write_config(
                self.config_path,
                self.default_config(
                    out_root=str(out_b), flush_secs=1, poll_ms=50
                ),
                mtime=clock,
            )
            write_ring(
                self.shm_root,
                [
                    quote_frame(1, ts_exchange_ms=ts, symbol_id=1),
                    quote_frame(2, ts_exchange_ms=ts + 1000, symbol_id=1),
                    quote_frame(3, ts_exchange_ms=ts + 2000, symbol_id=1),
                ],
            )
            dir_b = out_b / date
            self.assertTrue(
                wait_until(lambda: len(read_date_rows(dir_b)) >= 1, timeout=15.0),
                msg=(
                    "valid config update was not applied to out_root; "
                    f"log={log_path.read_text()!r}"
                ),
            )
            rows_b = read_date_rows(dir_b)
            self.assertIn(3, [row["seq"] for row in rows_b])
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
            log_handle.close()

        log = log_path.read_text(encoding="utf-8")
        lowered = log.lower()
        self.assertIn("config", lowered, msg=f"missing config warning; log={log!r}")
        self.assertTrue(
            "warn" in lowered or "invalid" in lowered or "非法" in log,
            msg=f"missing warning text for invalid config; log={log!r}",
        )


class OfflineIsolationTests(unittest.TestCase):
    def test_recorder_has_no_network_or_pg_imports(self) -> None:
        self.assertTrue(SCRIPT.is_file(), msg=f"missing {SCRIPT}")
        source = SCRIPT.read_text(encoding="utf-8")
        forbidden = [
            r"\bimport\s+socket\b",
            r"\bfrom\s+socket\b",
            r"\bimport\s+psycopg2?\b",
            r"\bfrom\s+psycopg2?\b",
            r"\bimport\s+sqlalchemy\b",
            r"\bimport\s+requests\b",
            r"\bimport\s+urllib\b",
            r"\bfrom\s+urllib\b",
            r"\bimport\s+http\.client\b",
            r"\bimport\s+zmq\b",
        ]
        for pattern in forbidden:
            with self.subTest(pattern=pattern):
                self.assertIsNone(
                    re.search(pattern, source),
                    msg=f"recorder source must stay offline: matched {pattern}",
                )


if __name__ == "__main__":
    unittest.main()
