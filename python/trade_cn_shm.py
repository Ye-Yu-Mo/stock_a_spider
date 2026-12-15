#!/usr/bin/env python3
"""A 股在线统一帧 / 本地 SHM ring v1 的纯 stdlib Python 客户端（M5）。

契约：`docs/a-online-frame-contract.md` 与 `quant-core/docs/market-shm.md` §1–§3。
仅依赖标准库（mmap/struct/json/hashlib/varint 手写 protobuf），不联网、只读打开
SHM 文件。供 console / factor_maker / factor-research 过渡消费。

用法：
    python3 python/trade_cn_shm.py --selftest <root>
    python3 python/trade_cn_shm.py --dump <root> <kind>
    python3 python/trade_cn_shm.py --tail <root> <kind>
"""

from __future__ import annotations

import hashlib
import json
import mmap
import os
import struct
import sys
import time

MAGIC = 0x514D5A4D
VERSION = 1
SCHEMA_VERSION = 1
HEADER_LEN = 43
MAX_PAYLOAD_LEN = 1 << 20

SHM_MAGIC = b"QMSM"
SHM_VERSION = 1
SHM_HEADER_LEN = 64
SLOT_HEADER_LEN = 16
MIN_SLOT_SIZE = 64
SYMBOLS_FILE = "trade-cn-symbols.json"

KIND_IDS = {"quote": 6, "tick": 7, "bar": 8}
KIND_NAMES = {6: "quote", 7: "tick", 8: "bar"}

SHM_HEADER_STRUCT = struct.Struct(">4sBBHIIQQQQ16s")
SLOT_HEADER_STRUCT = struct.Struct(">QII")
FRAME_HEADER_STRUCT = struct.Struct(">IBBBHQqqHII")


class ShmError(Exception):
    """SHM / 帧格式错误。"""


def _build_crc32c_table():
    table = []
    for index in range(256):
        crc = index
        for _ in range(8):
            if crc & 1:
                crc = (crc >> 1) ^ 0x82F63B78
            else:
                crc >>= 1
        table.append(crc)
    return table


_CRC32C_TABLE = _build_crc32c_table()


def crc32c(data):
    """CRC32C（Castagnoli），标准校验值 `crc32c(b"123456789") == 0xE3069283`。"""
    crc = 0xFFFFFFFF
    table = _CRC32C_TABLE
    for byte in data:
        crc = table[(crc ^ byte) & 0xFF] ^ (crc >> 8)
    return crc ^ 0xFFFFFFFF


# ---------------------------------------------------------------------------
# 最小 protobuf 解码（varint / length-delimited；只覆盖本契约字段）
# ---------------------------------------------------------------------------


def _read_varint(data, pos):
    result = 0
    shift = 0
    length = len(data)
    while True:
        if pos >= length:
            raise ShmError("protobuf truncated varint")
        byte = data[pos]
        pos += 1
        result |= (byte & 0x7F) << shift
        if byte < 0x80:
            return result, pos
        shift += 7
        if shift > 70:
            raise ShmError("protobuf varint too long")


def _parse_fields(data):
    fields = []
    pos = 0
    length = len(data)
    while pos < length:
        key, pos = _read_varint(data, pos)
        field_no = key >> 3
        wire = key & 7
        if field_no == 0:
            raise ShmError("protobuf invalid field number 0")
        if wire == 0:
            value, pos = _read_varint(data, pos)
        elif wire == 1:
            if pos + 8 > length:
                raise ShmError("protobuf truncated fixed64")
            value = data[pos : pos + 8]
            pos += 8
        elif wire == 2:
            size, pos = _read_varint(data, pos)
            if pos + size > length:
                raise ShmError("protobuf truncated length-delimited field")
            value = data[pos : pos + size]
            pos += size
        elif wire == 5:
            if pos + 4 > length:
                raise ShmError("protobuf truncated fixed32")
            value = data[pos : pos + 4]
            pos += 4
        else:
            raise ShmError(f"protobuf unsupported wire type {wire}")
        fields.append((field_no, wire, value))
    return fields


def _signed64(value):
    value &= (1 << 64) - 1
    if value >= 1 << 63:
        value -= 1 << 64
    return value


def _require_wire(wire, expected, what):
    if wire != expected:
        raise ShmError(f"protobuf {what}: unexpected wire type {wire}")


def _decode_string(value, what):
    try:
        return value.decode("utf-8")
    except UnicodeDecodeError as error:
        raise ShmError(f"protobuf invalid utf-8 in {what}: {error}") from error


def _decode_level(data):
    level = {"price_e8": 0, "volume": 0}
    for field_no, wire, value in _parse_fields(data):
        if field_no == 1:
            _require_wire(wire, 0, "Level.price_e8")
            level["price_e8"] = _signed64(value)
        elif field_no == 2:
            _require_wire(wire, 0, "Level.volume")
            level["volume"] = _signed64(value)
    return level


_QUOTE_INT64 = {
    2: "last_e8",
    3: "open_e8",
    4: "high_e8",
    5: "low_e8",
    6: "bid_e8",
    7: "ask_e8",
    8: "bid_qty",
    9: "ask_qty",
    10: "total_vol",
    11: "total_amount_e8",
    12: "prev_close_e8",
    15: "in_vol",
    16: "out_vol",
}
_QUOTE_UINT32 = {13: "market", 14: "flags"}


def _decode_quote(payload):
    result = {
        "symbol": "",
        "last_e8": 0,
        "open_e8": 0,
        "high_e8": 0,
        "low_e8": 0,
        "bid_e8": 0,
        "ask_e8": 0,
        "bid_qty": 0,
        "ask_qty": 0,
        "total_vol": 0,
        "total_amount_e8": 0,
        "prev_close_e8": 0,
        "market": 0,
        "flags": 0,
        "in_vol": 0,
        "out_vol": 0,
        "bids": [],
        "asks": [],
    }
    for field_no, wire, value in _parse_fields(payload):
        if field_no == 1:
            _require_wire(wire, 2, "Quote.symbol")
            result["symbol"] = _decode_string(value, "Quote.symbol")
        elif field_no in _QUOTE_INT64:
            _require_wire(wire, 0, f"Quote.{_QUOTE_INT64[field_no]}")
            result[_QUOTE_INT64[field_no]] = _signed64(value)
        elif field_no in _QUOTE_UINT32:
            _require_wire(wire, 0, f"Quote.{_QUOTE_UINT32[field_no]}")
            result[_QUOTE_UINT32[field_no]] = value & 0xFFFFFFFF
        elif field_no == 17:
            _require_wire(wire, 2, "Quote.bids")
            result["bids"].append(_decode_level(value))
        elif field_no == 18:
            _require_wire(wire, 2, "Quote.asks")
            result["asks"].append(_decode_level(value))
    return result


def _decode_tick(payload):
    result = {
        "symbol": "",
        "price_e8": 0,
        "volume": 0,
        "side": 0,
        "trade_ts_ms": 0,
        "serial": 0,
    }
    for field_no, wire, value in _parse_fields(payload):
        if field_no == 1:
            _require_wire(wire, 2, "Tick.symbol")
            result["symbol"] = _decode_string(value, "Tick.symbol")
        elif field_no == 2:
            _require_wire(wire, 0, "Tick.price_e8")
            result["price_e8"] = _signed64(value)
        elif field_no == 3:
            _require_wire(wire, 0, "Tick.volume")
            result["volume"] = _signed64(value)
        elif field_no == 4:
            _require_wire(wire, 0, "Tick.side")
            result["side"] = value & 0xFFFFFFFF
        elif field_no == 5:
            _require_wire(wire, 0, "Tick.trade_ts_ms")
            result["trade_ts_ms"] = _signed64(value)
        elif field_no == 6:
            _require_wire(wire, 0, "Tick.serial")
            result["serial"] = _signed64(value)
    return result


def _decode_bar(payload):
    result = {
        "symbol": "",
        "open_e8": 0,
        "high_e8": 0,
        "low_e8": 0,
        "close_e8": 0,
        "volume": 0,
        "total_amount_e8": 0,
        "period": 0,
        "bar_start_ms": 0,
        "bar_close_ms": 0,
        "finalized": False,
        "prev_close_e8": 0,
        "trades": 0,
    }
    int64_fields = {
        2: "open_e8",
        3: "high_e8",
        4: "low_e8",
        5: "close_e8",
        6: "volume",
        7: "total_amount_e8",
        9: "bar_start_ms",
        10: "bar_close_ms",
        12: "prev_close_e8",
    }
    uint32_fields = {8: "period", 13: "trades"}
    for field_no, wire, value in _parse_fields(payload):
        if field_no == 1:
            _require_wire(wire, 2, "Bar.symbol")
            result["symbol"] = _decode_string(value, "Bar.symbol")
        elif field_no in int64_fields:
            _require_wire(wire, 0, f"Bar.{int64_fields[field_no]}")
            result[int64_fields[field_no]] = _signed64(value)
        elif field_no in uint32_fields:
            _require_wire(wire, 0, f"Bar.{uint32_fields[field_no]}")
            result[uint32_fields[field_no]] = value & 0xFFFFFFFF
        elif field_no == 11:
            _require_wire(wire, 0, "Bar.finalized")
            result["finalized"] = value != 0
    return result


def decode_frame(raw):
    """校验并解码一帧（43B 大端信封 + protobuf payload）。

    校验顺序：长度 → magic → version → kind → schema_version → payload_len →
    crc32c → protobuf。
    """
    if len(raw) < HEADER_LEN:
        raise ShmError(f"frame too short: {len(raw)} bytes < {HEADER_LEN}")
    (
        magic,
        version,
        kind_id,
        flags,
        schema_version,
        seq,
        ts_exchange_ms,
        ts_recv_ms,
        symbol_id,
        payload_len,
        stored_crc,
    ) = FRAME_HEADER_STRUCT.unpack_from(raw, 0)
    if magic != MAGIC:
        raise ShmError(f"bad magic: 0x{magic:08x} != 0x{MAGIC:08x}")
    if version != VERSION:
        raise ShmError(f"unsupported frame version {version}")
    if kind_id not in KIND_NAMES:
        raise ShmError(f"unknown frame kind {kind_id}")
    if schema_version != SCHEMA_VERSION:
        raise ShmError(f"unsupported schema version {schema_version}")
    payload = raw[HEADER_LEN:]
    actual_len = len(payload)
    if payload_len > MAX_PAYLOAD_LEN or payload_len != actual_len:
        raise ShmError(
            f"payload_len {payload_len} does not match {actual_len} received bytes "
            f"(max {MAX_PAYLOAD_LEN})"
        )
    actual_crc = crc32c(raw[:39] + payload)
    if actual_crc != stored_crc:
        raise ShmError(
            f"crc mismatch: stored 0x{stored_crc:08x}, computed 0x{actual_crc:08x}"
        )
    if kind_id == 6:
        decoded_payload = _decode_quote(payload)
    elif kind_id == 7:
        decoded_payload = _decode_tick(payload)
    else:
        decoded_payload = _decode_bar(payload)
    return {
        "len": len(raw),
        "header": {
            "magic": magic,
            "version": version,
            "kind": KIND_NAMES[kind_id],
            "kind_id": kind_id,
            "flags": flags,
            "schema_version": schema_version,
            "seq": seq,
            "ts_exchange_ms": ts_exchange_ms,
            "ts_recv_ms": ts_recv_ms,
            "symbol_id": symbol_id,
            "payload_len": payload_len,
            "crc32c": stored_crc,
        },
        "payload": decoded_payload,
    }


def _stream_key_of(frame):
    header = frame["header"]
    if header["symbol_id"] != 0:
        return f"symbol_id:{header['symbol_id']}"
    return f"topic:{header['kind']}/{frame['payload']['symbol']}"


class ShmReader:
    """只读 SHM ring reader（`mmap` 只读，不写文件、不联网）。"""

    def __init__(self, root, kind):
        self.root = os.fspath(root)
        if isinstance(kind, int):
            kind_name = KIND_NAMES.get(kind)
            if kind_name is None:
                raise ShmError(f"unknown kind {kind}")
        else:
            kind_name = str(kind)
            if kind_name not in KIND_IDS:
                raise ShmError(f"unknown kind {kind_name}")
        self.kind = kind_name
        self.kind_id = KIND_IDS[kind_name]
        self.path = os.path.join(self.root, f"trade-cn-{kind_name}.shm")
        self._file = None
        self._mm = None
        self._slot_count = 0
        self._slot_size = 0
        try:
            self._file = open(self.path, "rb")
            size = os.fstat(self._file.fileno()).st_size
            if size < SHM_HEADER_LEN:
                raise ShmError(f"shm file too short for header: {size} bytes")
            self._mm = mmap.mmap(self._file.fileno(), 0, access=mmap.ACCESS_READ)
            raw = self._mm[:SHM_HEADER_LEN]
            fields = self._validate_header(raw, size)
            self._slot_count = fields["slot_count"]
            self._slot_size = fields["slot_size"]
        except ShmError:
            self.close()
            raise
        except OSError as error:
            self.close()
            raise ShmError(f"failed to open shm {self.path}: {error}") from error
        except Exception:
            self.close()
            raise

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc, tb):
        self.close()
        return False

    def close(self):
        mm = self._mm
        self._mm = None
        if mm is not None:
            try:
                mm.close()
            except Exception:
                pass
        file_obj = self._file
        self._file = None
        if file_obj is not None:
            try:
                file_obj.close()
            except Exception:
                pass

    def _validate_header(self, raw, size):
        if len(raw) < SHM_HEADER_LEN:
            raise ShmError("shm header too short")
        (
            magic,
            version,
            kind_id,
            header_len,
            slot_count,
            slot_size,
            epoch,
            write_count,
            dropped,
            symbols_sha,
            reserved,
        ) = SHM_HEADER_STRUCT.unpack_from(raw, 0)
        if magic != SHM_MAGIC:
            raise ShmError(f"shm bad magic: {magic!r}")
        if version != SHM_VERSION:
            raise ShmError(f"shm unsupported version {version}")
        if kind_id != self.kind_id:
            raise ShmError(
                f"shm kind mismatch: file kind {kind_id} != requested {self.kind_id}"
            )
        if header_len != SHM_HEADER_LEN:
            raise ShmError(f"shm header_len {header_len} != {SHM_HEADER_LEN}")
        if slot_count == 0 or (slot_count & (slot_count - 1)) != 0:
            raise ShmError(f"shm slot_count {slot_count} is not a power of two")
        if slot_size < MIN_SLOT_SIZE:
            raise ShmError(f"shm slot_size {slot_size} below minimum {MIN_SLOT_SIZE}")
        expected = SHM_HEADER_LEN + slot_count * (SLOT_HEADER_LEN + slot_size)
        if size != expected:
            raise ShmError(f"shm file length {size} != expected {expected}")
        return {
            "magic": magic,
            "version": version,
            "kind_id": kind_id,
            "header_len": header_len,
            "slot_count": slot_count,
            "slot_size": slot_size,
            "epoch": epoch,
            "write_count": write_count,
            "dropped": dropped,
            "symbols_sha": symbols_sha,
        }

    def _unpack_header(self):
        if self._mm is None:
            raise ShmError("reader is closed")
        raw = self._mm[:SHM_HEADER_LEN]
        return self._validate_header(raw, len(self._mm))

    def header(self):
        fields = self._unpack_header()
        return {
            "kind": self.kind,
            "version": fields["version"],
            "epoch": fields["epoch"],
            "write_count": fields["write_count"],
            "dropped": fields["dropped"],
            "slot_count": fields["slot_count"],
            "slot_size": fields["slot_size"],
            "symbols_sha": fields["symbols_sha"],
        }

    @property
    def epoch(self):
        return self._unpack_header()["epoch"]

    @property
    def write_count(self):
        return self._unpack_header()["write_count"]

    @property
    def dropped(self):
        return self._unpack_header()["dropped"]

    def _slot_offset(self, index):
        return SHM_HEADER_LEN + index * (SLOT_HEADER_LEN + self._slot_size)

    def _read_slot(self, index):
        mm = self._mm
        if mm is None:
            raise ShmError("reader is closed")
        offset = self._slot_offset(index)
        seqlock = SLOT_HEADER_STRUCT.unpack_from(mm, offset)[0]
        if seqlock & 1:
            raise ShmError(f"slot {index} seqlock unstable at offset {offset}")
        length, stored_crc = SLOT_HEADER_STRUCT.unpack_from(mm, offset)[1:]
        if length == 0:
            seqlock_after = SLOT_HEADER_STRUCT.unpack_from(mm, offset)[0]
            if seqlock_after != seqlock:
                raise ShmError(f"slot {index} seqlock changed during read")
            return None
        if length > self._slot_size:
            raise ShmError(
                f"slot {index} len {length} exceeds slot_size {self._slot_size}"
            )
        start = offset + SLOT_HEADER_LEN
        raw = bytes(mm[start : start + length])
        seqlock_after = SLOT_HEADER_STRUCT.unpack_from(mm, offset)[0]
        if seqlock_after != seqlock:
            raise ShmError(f"slot {index} seqlock changed during read")
        actual_crc = crc32c(raw)
        if actual_crc != stored_crc:
            raise ShmError(
                f"slot {index} crc mismatch: stored 0x{stored_crc:08x}, "
                f"computed 0x{actual_crc:08x}"
            )
        frame = decode_frame(raw)
        if frame["header"]["kind_id"] != self.kind_id:
            raise ShmError(
                f"slot {index} frame kind {frame['header']['kind']} != ring kind {self.kind}"
            )
        return frame

    def retained_frames(self):
        fields = self._unpack_header()
        write_count = fields["write_count"]
        if write_count == 0:
            return []
        slot_count = fields["slot_count"]
        oldest = write_count - slot_count + 1 if write_count > slot_count else 1
        frames = []
        for position in range(oldest, write_count + 1):
            index = (position - 1) % slot_count
            frame = self._read_slot(index)
            if frame is not None:
                frames.append(frame)
        return frames

    def latest(self, symbol_id):
        for frame in reversed(self.retained_frames()):
            if frame["header"]["symbol_id"] == symbol_id:
                return frame
        return None

    def latest_by_symbol(self, canonical):
        for frame in reversed(self.retained_frames()):
            if frame["payload"].get("symbol") == canonical:
                return frame
        return None

    def stream_keys(self):
        keys = []
        seen = set()
        for frame in self.retained_frames():
            key = _stream_key_of(frame)
            if key not in seen:
                seen.add(key)
                keys.append(key)
        return keys

    def read_since(self, seq, symbol_id, symbol=None):
        """返回 `seq` 之后的帧。

        `symbol_id != 0` 按键控；`symbol_id == 0`（fallback）必须提供
        `symbol=canonical` 按 payload symbol 分桶。`lost` 列出缺口（不补 0）。
        """
        if symbol_id == 0 and symbol is None:
            raise ValueError("symbol is required when symbol_id == 0")
        fields = self._unpack_header()
        write_count = fields["write_count"]
        slot_count = fields["slot_count"]
        wrapped = write_count > slot_count
        frames = []
        lost = []
        expected = seq + 1
        for frame in self.retained_frames():
            header = frame["header"]
            if symbol_id != 0:
                if header["symbol_id"] != symbol_id:
                    continue
            else:
                if header["symbol_id"] != 0 or frame["payload"].get("symbol") != symbol:
                    continue
            got = header["seq"]
            if got <= seq or got < expected:
                continue
            if got > expected:
                if not (seq == 0 and not wrapped and not frames):
                    lost.append({"from": expected, "to": got - 1})
            expected = got + 1
            frames.append(frame)
        return {"epoch": fields["epoch"], "lost": lost, "frames": frames}

    def iter_from(self, seq, symbol_id, symbol=None):
        return self.read_since(seq, symbol_id, symbol=symbol)


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def _load_symbols(root):
    path = os.path.join(root, SYMBOLS_FILE)
    try:
        with open(path, "rb") as file_obj:
            raw = file_obj.read()
    except FileNotFoundError:
        return None, {}
    except OSError as error:
        raise ShmError(f"failed to read symbols file: {error}") from error
    try:
        parsed = json.loads(raw.decode("utf-8"))
        if not isinstance(parsed, dict) or parsed.get("version") != 1:
            raise ValueError("unsupported symbols version")
        symbols = parsed.get("symbols")
        if not isinstance(symbols, dict):
            raise ValueError("symbols field missing or not an object")
        return raw, symbols
    except Exception as error:
        raise ShmError(f"invalid symbols file: {error}") from error


def _sha256_prefix_be(raw):
    digest = hashlib.sha256(raw).digest()
    return int.from_bytes(digest[:8], "big")


def run_selftest(root):
    errors = []
    symbols = {}
    symbols_raw = None
    try:
        symbols_raw, symbols = _load_symbols(root)
    except ShmError as error:
        errors.append(str(error))
    expected_symbols_sha = (
        _sha256_prefix_be(symbols_raw) if symbols_raw is not None else None
    )
    kinds_report = {}
    for kind in ("quote", "tick", "bar"):
        path = os.path.join(root, f"trade-cn-{kind}.shm")
        if not os.path.exists(path):
            continue
        try:
            with ShmReader(root, kind) as reader:
                fields = reader._unpack_header()
                if (
                    expected_symbols_sha is not None
                    and fields["symbols_sha"] != expected_symbols_sha
                ):
                    errors.append(
                        f"{kind}: symbols_sha mismatch: header=0x{fields['symbols_sha']:016x} "
                        f"file=0x{expected_symbols_sha:016x}"
                    )
                frames = reader.retained_frames()
                latest = {}
                for frame in reversed(frames):
                    key = _stream_key_of(frame)
                    if key in latest:
                        continue
                    latest[key] = {
                        "seq": frame["header"]["seq"],
                        "len": frame["len"],
                        "ts_exchange_ms": frame["header"]["ts_exchange_ms"],
                        "symbol": frame["payload"].get("symbol"),
                    }
                kinds_report[kind] = {
                    "epoch": fields["epoch"],
                    "write_count": fields["write_count"],
                    "dropped": fields["dropped"],
                    "slot_count": fields["slot_count"],
                    "slot_size": fields["slot_size"],
                    "valid_frames": len(frames),
                    "latest": latest,
                }
        except (ShmError, OSError) as error:
            errors.append(f"{kind}: {error}")
    return {
        "ok": len(errors) == 0,
        "errors": errors,
        "symbols": symbols,
        "kinds": kinds_report,
    }


def _cmd_dump(root, kind):
    with ShmReader(root, kind) as reader:
        return {"header": reader.header(), "frames": reader.retained_frames()}


def _cmd_tail(root, kind):
    with ShmReader(root, kind) as reader:
        for frame in reader.retained_frames():
            print(json.dumps(frame, separators=(",", ":")), flush=True)
        last_write_count = reader.write_count
        while True:
            time.sleep(0.1)
            try:
                current = reader.write_count
            except (ShmError, OSError):
                continue
            if current <= last_write_count:
                continue
            slot_count = reader._slot_count
            for position in range(last_write_count + 1, current + 1):
                index = (position - 1) % slot_count
                try:
                    frame = reader._read_slot(index)
                except (ShmError, OSError):
                    continue
                if frame is not None:
                    print(json.dumps(frame, separators=(",", ":")), flush=True)
            last_write_count = current


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    usage = (
        "usage: trade_cn_shm.py --selftest <root> | --dump <root> <kind> | "
        "--tail <root> <kind>"
    )
    if not argv:
        print(usage, file=sys.stderr)
        return 2
    mode = argv[0]
    if mode == "--selftest":
        if len(argv) != 2:
            print(usage, file=sys.stderr)
            return 2
        report = run_selftest(argv[1])
        print(json.dumps(report, separators=(",", ":")), flush=True)
        return 0 if report["ok"] else 1
    if mode == "--dump":
        if len(argv) != 3:
            print(usage, file=sys.stderr)
            return 2
        try:
            output = _cmd_dump(argv[1], argv[2])
        except (ShmError, OSError) as error:
            print(f"error: {error}", file=sys.stderr)
            return 1
        print(json.dumps(output, separators=(",", ":")), flush=True)
        return 0
    if mode == "--tail":
        if len(argv) != 3:
            print(usage, file=sys.stderr)
            return 2
        try:
            _cmd_tail(argv[1], argv[2])
        except (ShmError, OSError) as error:
            print(f"error: {error}", file=sys.stderr)
            return 1
        except KeyboardInterrupt:
            return 0
        return 0
    print(usage, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
