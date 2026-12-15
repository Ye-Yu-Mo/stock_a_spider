#!/usr/bin/env python3
"""M5 red tests — stdlib Python SHM client (`python/trade_cn_shm.py`).

Run from the repository root:
    python3 -m unittest discover -s tests/python -p 'test_*.py' -v
"""

from __future__ import annotations

import json
import select
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "python"))

import trade_cn_shm as client  # noqa: E402

SCRIPT = REPO_ROOT / "python" / "trade_cn_shm.py"
VECTORS = json.loads((REPO_ROOT / "tests" / "fixtures" / "trade_cn_vectors.json").read_text())

SHM_HEADER = struct.Struct(">4sBBHIIQQQQ16s")
SLOT_HEADER = struct.Struct(">QII")
FRAME_HEADER = struct.Struct(">IBBBHQqqHII")
KIND_IDS = {"quote": 6, "tick": 7, "bar": 8}
KIND_NAMES = {6: "quote", 7: "tick", 8: "bar"}


def fixture_bytes(name: str) -> bytes:
    return bytes.fromhex(VECTORS["frame"][name]["frame_hex"])


def fixture_payload(name: str) -> bytes:
    return bytes.fromhex(VECTORS["frame"][name]["payload_hex"])


def reheader(
    raw: bytes,
    *,
    seq: int | None = None,
    symbol_id: int | None = None,
    kind: int | None = None,
    flags: int | None = None,
) -> bytes:
    """Rewrite envelope fields of an existing frame and recompute CRC32C."""
    (
        magic,
        version,
        old_kind,
        old_flags,
        schema,
        old_seq,
        ts_ex,
        ts_recv,
        old_symbol_id,
        payload_len,
        _crc,
    ) = FRAME_HEADER.unpack_from(raw, 0)
    payload = raw[43:]
    assert len(payload) == payload_len
    prefix = struct.pack(
        ">IBBBHQqqHI",
        magic,
        version,
        old_kind if kind is None else kind,
        old_flags if flags is None else flags,
        schema,
        old_seq if seq is None else seq,
        ts_ex,
        ts_recv,
        old_symbol_id if symbol_id is None else symbol_id,
        payload_len,
    )
    crc = client.crc32c(prefix + payload)
    return prefix + struct.pack(">I", crc) + payload


def replace_payload_symbol(raw: bytes, old: str, new: str) -> bytes:
    assert len(old) == len(new)
    old_b, new_b = old.encode(), new.encode()
    assert raw.count(old_b) == 1
    replaced = raw.replace(old_b, new_b)
    prefix = replaced[:39]
    payload = replaced[43:]
    crc = client.crc32c(prefix + payload)
    return prefix + struct.pack(">I", crc) + payload


def make_raw_frame(
    kind: int,
    flags: int,
    seq: int,
    ts_exchange_ms: int,
    ts_recv_ms: int,
    symbol_id: int,
    payload: bytes,
) -> bytes:
    prefix = struct.pack(
        ">IBBBHQqqHI",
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


def make_ring(
    root: Path,
    kind_name: str,
    frames: list[bytes],
    *,
    epoch: int = 1,
    slot_count: int = 8,
    slot_size: int = 512,
    dropped: int = 0,
    symbols_sha: int = 0,
) -> Path:
    kind_id = KIND_IDS[kind_name]
    data = bytearray(64 + slot_count * (16 + slot_size))
    SHM_HEADER.pack_into(
        data,
        0,
        b"QMSM",
        1,
        kind_id,
        64,
        slot_count,
        slot_size,
        epoch,
        len(frames),
        dropped,
        symbols_sha,
        b"\x00" * 16,
    )
    for position, raw in enumerate(frames):
        assert len(raw) <= slot_size
        index = position % slot_count
        offset = 64 + index * (16 + slot_size)
        data[offset : offset + 16 + slot_size] = b"\x00" * (16 + slot_size)
        SLOT_HEADER.pack_into(data, offset, 2, len(raw), client.crc32c(raw))
        data[offset + 16 : offset + 16 + len(raw)] = raw
    path = root / f"trade-cn-{kind_name}.shm"
    path.write_bytes(bytes(data))
    return path


def run_cli(*args: str, timeout: float = 15.0) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        capture_output=True,
        text=True,
        timeout=timeout,
    )


class TempDirTestCase(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="trade-cn-m5-py-")
        self.root = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()


class CrcAndDecodeTests(TempDirTestCase):
    def test_crc32c_standard_vector(self) -> None:
        self.assertEqual(client.crc32c(b"123456789"), 0xE3069283)
        self.assertEqual(client.crc32c(b""), 0)
        expected = int(VECTORS["crc32c_check"]["crc32c"], 16)
        self.assertEqual(client.crc32c(b"123456789"), expected)

        raw = fixture_bytes("quote")
        stored_crc = FRAME_HEADER.unpack_from(raw, 0)[10]
        self.assertEqual(stored_crc, client.crc32c(raw[:39] + raw[43:]))

        # Slot CRC covers frame[0..len] only (never the len field).
        slot = bytes.fromhex(VECTORS["shm"]["slot0"]["slot_hex"])
        slot_len, slot_crc = struct.unpack_from(">II", slot, 8)
        self.assertEqual(slot_len, len(raw))
        self.assertEqual(slot_crc, client.crc32c(raw[:slot_len]))

    def test_decode_frame_matches_frozen_vectors(self) -> None:
        for name in ("quote", "tick", "bar", "fallback_quote"):
            with self.subTest(vector=name):
                vector = VECTORS["frame"][name]
                raw = fixture_bytes(name)
                decoded = client.decode_frame(raw)
                fields = FRAME_HEADER.unpack_from(raw, 0)
                self.assertEqual(
                    decoded["header"],
                    {
                        "magic": 0x514D5A4D,
                        "version": 1,
                        "kind": KIND_NAMES[vector["kind"]],
                        "kind_id": vector["kind"],
                        "flags": vector["flags"],
                        "schema_version": 1,
                        "seq": vector["seq"],
                        "ts_exchange_ms": vector["ts_exchange_ms"],
                        "ts_recv_ms": vector["ts_recv_ms"],
                        "symbol_id": vector["symbol_id"],
                        "payload_len": len(fixture_payload(name)),
                        "crc32c": fields[10],
                    },
                )
                self.assertEqual(decoded["payload"], vector["decoded"])
                self.assertEqual(decoded["len"], len(raw))

        # Levels decode as a list of {price_e8, volume} dicts.
        quote = client.decode_frame(fixture_bytes("quote"))
        self.assertEqual(len(quote["payload"]["bids"]), 5)
        self.assertEqual(quote["payload"]["bids"][0], {"price_e8": 1_234_500_000, "volume": 300})
        self.assertEqual(quote["payload"]["asks"][4], {"price_e8": 1_235_000_000, "volume": 600})
        # Default-valued fields (side=0, trades=0, missing sparse fields) are explicit zeros.
        tick = client.decode_frame(fixture_bytes("tick"))
        self.assertEqual(tick["payload"]["side"], 0)
        bar = client.decode_frame(fixture_bytes("bar"))
        self.assertIs(bar["payload"]["finalized"], True)
        self.assertEqual(bar["payload"]["trades"], 0)
        fallback = client.decode_frame(fixture_bytes("fallback_quote"))
        self.assertEqual(fallback["payload"]["open_e8"], 0)
        self.assertEqual(fallback["payload"]["bids"], [])

    def test_decode_frame_rejects_bad_envelopes(self) -> None:
        raw = bytearray(fixture_bytes("quote"))

        cases = []
        mutated = bytearray(raw)
        mutated[0] ^= 0xFF
        cases.append(("bad magic", mutated))
        mutated = bytearray(raw)
        mutated[4] = 2
        cases.append(("unsupported frame version", mutated))
        mutated = bytearray(raw)
        mutated[5] = 5
        cases.append(("unknown frame kind", mutated))
        mutated = bytearray(raw)
        mutated[7:9] = (2).to_bytes(2, "big")
        cases.append(("unsupported schema version", mutated))
        mutated = bytearray(raw)
        mutated[35:39] = (len(raw) - 43 + 1).to_bytes(4, "big")
        cases.append(("payload_len", mutated))
        mutated = bytearray(raw)
        mutated[43] ^= 0x01
        cases.append(("crc mismatch", mutated))
        cases.append(("frame too short", bytearray(raw[:42])))

        for needle, data in cases:
            with self.subTest(needle=needle):
                with self.assertRaises(client.ShmError) as raised:
                    client.decode_frame(bytes(data))
                self.assertIn(needle, str(raised.exception).lower())

        malformed = make_raw_frame(6, 0, 1, 100, 200, 1, b"\x0a\xff")
        with self.assertRaises(client.ShmError) as raised:
            client.decode_frame(malformed)
        self.assertIn("protobuf", str(raised.exception).lower())


class ReaderTests(TempDirTestCase):
    def _mixed_ring(self) -> Path:
        quote_42 = fixture_bytes("quote")
        quote_43 = reheader(quote_42, seq=43)
        quote_44 = reheader(quote_42, seq=44)
        fallback_a = fixture_bytes("fallback_quote")  # seq=5, symbol SSE:510300, id=0
        fallback_b = replace_payload_symbol(fallback_a, "SSE:510300", "SSE:510301")
        fallback_a_6 = reheader(fallback_a, seq=6)
        return make_ring(
            self.root,
            "quote",
            [quote_42, fallback_a, quote_43, fallback_b, quote_44, fallback_a_6],
            epoch=3,
            slot_count=8,
            slot_size=512,
            dropped=2,
            symbols_sha=0x1122334455667788,
        )

    def test_header_latest_by_symbol_stream_keys_and_read_since(self) -> None:
        self._mixed_ring()
        with client.ShmReader(self.root, "quote") as reader:
            self.assertEqual(
                reader.header(),
                {
                    "kind": "quote",
                    "version": 1,
                    "epoch": 3,
                    "write_count": 6,
                    "dropped": 2,
                    "slot_count": 8,
                    "slot_size": 512,
                    "symbols_sha": 0x1122334455667788,
                },
            )
            self.assertEqual(reader.epoch, 3)
            self.assertEqual(reader.write_count, 6)

            latest = reader.latest(1)
            self.assertIsNotNone(latest)
            assert latest is not None
            self.assertEqual(latest["header"]["seq"], 44)
            self.assertEqual(latest["header"]["symbol_id"], 1)
            self.assertEqual(latest["payload"]["symbol"], "SSE:560010")
            self.assertEqual(latest["payload"]["last_e8"], 1_234_567_890)
            self.assertIsNone(reader.latest(999))

            fb_a = reader.latest_by_symbol("SSE:510300")
            self.assertIsNotNone(fb_a)
            assert fb_a is not None
            self.assertEqual(fb_a["header"]["symbol_id"], 0)
            self.assertEqual(fb_a["header"]["seq"], 6)
            self.assertEqual(fb_a["payload"]["symbol"], "SSE:510300")
            fb_b = reader.latest_by_symbol("SSE:510301")
            self.assertIsNotNone(fb_b)
            assert fb_b is not None
            self.assertEqual(fb_b["header"]["seq"], 5)
            self.assertEqual(fb_b["payload"]["symbol"], "SSE:510301")
            self.assertIsNone(reader.latest_by_symbol("SSE:999999"))

            retained = reader.retained_frames()
            self.assertEqual(
                [frame["header"]["seq"] for frame in retained], [42, 5, 43, 5, 44, 6]
            )
            self.assertEqual(
                [frame["header"]["symbol_id"] for frame in retained], [1, 0, 1, 0, 1, 0]
            )
            self.assertEqual(
                reader.stream_keys(),
                ["symbol_id:1", "topic:quote/SSE:510300", "topic:quote/SSE:510301"],
            )

            window = reader.read_since(42, 1)
            self.assertEqual(window["epoch"], 3)
            self.assertEqual(window["lost"], [])
            self.assertEqual([f["header"]["seq"] for f in window["frames"]], [43, 44])
            self.assertEqual(
                [f["header"]["seq"] for f in reader.iter_from(42, 1)["frames"]], [43, 44]
            )
            self.assertEqual(
                [f["header"]["seq"] for f in reader.read_since(44, 1)["frames"]], []
            )

            # Fallback streams are keyed by canonical symbol, never mixed at id=0.
            fb_window = reader.read_since(0, 0, symbol="SSE:510300")
            self.assertEqual(
                [f["header"]["seq"] for f in fb_window["frames"]], [5, 6]
            )
            self.assertEqual(fb_window["lost"], [])
            for frame in fb_window["frames"]:
                self.assertEqual(frame["header"]["symbol_id"], 0)
                self.assertEqual(frame["payload"]["symbol"], "SSE:510300")
            self.assertEqual(
                [f["header"]["seq"] for f in reader.read_since(5, 0, symbol="SSE:510300")["frames"]],
                [6],
            )
            self.assertEqual(
                [f["header"]["seq"] for f in reader.read_since(0, 0, symbol="SSE:510301")["frames"]],
                [5],
            )
            self.assertEqual(reader.read_since(0, 0, symbol="SSE:999999")["frames"], [])

            with self.assertRaises(ValueError):
                reader.read_since(0, 0)

    def test_overwritten_and_multiple_gaps_without_zero_fill(self) -> None:
        quote = fixture_bytes("quote")
        frames = [reheader(quote, seq=seq) for seq in range(1, 7)]
        make_ring(self.root, "quote", frames, slot_count=4, slot_size=512)

        with client.ShmReader(self.root, "quote") as reader:
            self.assertEqual(
                [f["header"]["seq"] for f in reader.retained_frames()], [3, 4, 5, 6]
            )
            result = reader.read_since(0, 1)
            self.assertEqual(result["epoch"], 1)
            self.assertEqual(result["lost"], [{"from": 1, "to": 2}])
            self.assertEqual([f["header"]["seq"] for f in result["frames"]], [3, 4, 5, 6])
            for frame in result["frames"]:
                self.assertEqual(frame, client.decode_frame(frames[frame["header"]["seq"] - 1]))

            boundary = reader.read_since(1, 1)
            self.assertEqual(boundary["lost"], [{"from": 2, "to": 2}])
            self.assertEqual([f["header"]["seq"] for f in boundary["frames"]], [3, 4, 5, 6])

            clean = reader.read_since(2, 1)
            self.assertEqual(clean["lost"], [])
            self.assertEqual([f["header"]["seq"] for f in clean["frames"]], [3, 4, 5, 6])

            tail = reader.read_since(4, 1)
            self.assertEqual(tail["lost"], [])
            self.assertEqual([f["header"]["seq"] for f in tail["frames"]], [5, 6])

            empty = reader.read_since(6, 1)
            self.assertEqual(empty["frames"], [])
            self.assertEqual(empty["lost"], [])

    def test_multiple_disjoint_gaps(self) -> None:
        quote = fixture_bytes("quote")
        frames = [reheader(quote, seq=seq) for seq in (1, 2, 5, 7)]
        make_ring(self.root, "quote", frames, slot_count=16, slot_size=512)
        with client.ShmReader(self.root, "quote") as reader:
            result = reader.read_since(0, 1)
            self.assertEqual(
                result["lost"],
                [{"from": 3, "to": 4}, {"from": 6, "to": 6}],
            )
            self.assertEqual([f["header"]["seq"] for f in result["frames"]], [1, 2, 5, 7])

            result = reader.read_since(2, 1)
            self.assertEqual(
                result["lost"],
                [{"from": 3, "to": 4}, {"from": 6, "to": 6}],
            )
            self.assertEqual([f["header"]["seq"] for f in result["frames"]], [5, 7])

    def test_reader_rejects_corruption(self) -> None:
        quote = fixture_bytes("quote")
        path = make_ring(self.root, "quote", [quote], slot_count=8, slot_size=512)

        # Bad slot CRC: patch stored crc in slot header.
        raw = bytearray(path.read_bytes())
        slot_offset = 64
        raw[slot_offset + 12 : slot_offset + 16] = struct.pack(">I", 0)
        path.write_bytes(bytes(raw))
        with self.assertRaises(client.ShmError) as raised:
            reader = client.ShmReader(self.root, "quote")
            try:
                reader.latest(1)
            finally:
                reader.close()
        self.assertIn("crc", str(raised.exception).lower())
        with self.assertRaises(client.ShmError):
            with client.ShmReader(self.root, "quote") as reader:
                reader.retained_frames()

        # Bad header magic / unsupported version.
        good = make_ring(self.root, "quote", [quote], slot_count=8, slot_size=512).read_bytes()
        bad_magic = bytearray(good)
        bad_magic[0] = 0
        path.write_bytes(bytes(bad_magic))
        with self.assertRaises(client.ShmError) as raised:
            client.ShmReader(self.root, "quote")
        self.assertIn("magic", str(raised.exception).lower())

        bad_version = bytearray(good)
        bad_version[4] = 2
        path.write_bytes(bytes(bad_version))
        with self.assertRaises(client.ShmError) as raised:
            client.ShmReader(self.root, "quote")
        self.assertIn("version", str(raised.exception).lower())

        # Truncated ring file.
        path.write_bytes(good[: 64 + 16])
        with self.assertRaises(client.ShmError):
            client.ShmReader(self.root, "quote")

        # Missing/wrong kind file.
        path.write_bytes(good)
        with self.assertRaises(client.ShmError):
            client.ShmReader(self.root, "tick")


class CliTests(TempDirTestCase):
    def _root_with_quote_ring(self) -> Path:
        quote = fixture_bytes("quote")
        fallback = fixture_bytes("fallback_quote")
        symbols_sha = int(VECTORS["symbols"]["sha256_prefix_be"])
        (self.root / "trade-cn-symbols.json").write_text(VECTORS["symbols"]["json"])
        make_ring(
            self.root,
            "quote",
            [quote, fallback],
            epoch=1,
            slot_count=16,
            slot_size=512,
            symbols_sha=symbols_sha,
        )
        return self.root

    def test_selftest_json_ok(self) -> None:
        root = self._root_with_quote_ring()
        result = run_cli("--selftest", str(root))
        self.assertEqual(result.returncode, 0, msg=result.stderr)
        report = json.loads(result.stdout)
        self.assertTrue(report["ok"])
        self.assertEqual(report["errors"], [])
        self.assertEqual(report["symbols"], {"1": "SSE:560010", "2": "SZSE:000001"})
        quote = report["kinds"]["quote"]
        self.assertEqual(quote["epoch"], 1)
        self.assertEqual(quote["write_count"], 2)
        self.assertEqual(quote["dropped"], 0)
        self.assertEqual(quote["slot_count"], 16)
        self.assertEqual(quote["slot_size"], 512)
        self.assertEqual(quote["valid_frames"], 2)
        self.assertEqual(
            quote["latest"]["symbol_id:1"],
            {
                "seq": 42,
                "len": len(fixture_bytes("quote")),
                "ts_exchange_ms": VECTORS["frame"]["quote"]["ts_exchange_ms"],
                "symbol": "SSE:560010",
            },
        )
        self.assertEqual(
            quote["latest"]["topic:quote/SSE:510300"],
            {
                "seq": 5,
                "len": len(fixture_bytes("fallback_quote")),
                "ts_exchange_ms": VECTORS["frame"]["fallback_quote"]["ts_exchange_ms"],
                "symbol": "SSE:510300",
            },
        )

    def test_dump_prints_decoded_frames(self) -> None:
        root = self._root_with_quote_ring()
        result = run_cli("--dump", str(root), "quote")
        self.assertEqual(result.returncode, 0, msg=result.stderr)
        dump = json.loads(result.stdout)
        self.assertEqual(dump["header"]["kind"], "quote")
        self.assertEqual(dump["header"]["epoch"], 1)
        self.assertEqual(dump["header"]["write_count"], 2)
        self.assertEqual(len(dump["frames"]), 2)
        first = dump["frames"][0]
        self.assertEqual(first["header"]["seq"], 42)
        self.assertEqual(first["payload"], VECTORS["frame"]["quote"]["decoded"])
        second = dump["frames"][1]
        self.assertEqual(second["header"]["symbol_id"], 0)
        self.assertEqual(second["payload"], VECTORS["frame"]["fallback_quote"]["decoded"])

    def test_tail_emits_json_lines_for_retained_frames(self) -> None:
        root = self._root_with_quote_ring()
        proc = subprocess.Popen(
            [sys.executable, str(SCRIPT), "--tail", str(root), "quote"],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            assert proc.stdout is not None
            ready, _, _ = select.select([proc.stdout], [], [], 5.0)
            self.assertTrue(ready, "tail did not emit a line in time")
            line = proc.stdout.readline()
            frame = json.loads(line)
            self.assertEqual(frame["header"]["kind"], "quote")
            self.assertEqual(frame["header"]["seq"], 42)
            self.assertEqual(frame["payload"]["symbol"], "SSE:560010")
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)

    def test_selftest_rejects_corrupt_crc_nonzero(self) -> None:
        root = self._root_with_quote_ring()
        path = root / "trade-cn-quote.shm"
        raw = bytearray(path.read_bytes())
        raw[64 + 16 + 43] ^= 0xFF
        path.write_bytes(bytes(raw))

        result = run_cli("--selftest", str(root))
        self.assertNotEqual(result.returncode, 0)
        report = json.loads(result.stdout)
        self.assertFalse(report["ok"])
        errors = report["errors"]
        self.assertTrue(
            any("crc" in str(error).lower() for error in errors), msg=str(errors)
        )

    def test_selftest_rejects_symbols_sha_mismatch(self) -> None:
        root = self._root_with_quote_ring()
        (root / "trade-cn-symbols.json").write_text(
            '{"version":1,"symbols":{"1":"SSE:560010"}}'
        )
        result = run_cli("--selftest", str(root))
        self.assertNotEqual(result.returncode, 0)
        report = json.loads(result.stdout)
        self.assertFalse(report["ok"])
        self.assertTrue(
            any("symbols_sha" in str(error) for error in report["errors"]),
            msg=str(report["errors"]),
        )


if __name__ == "__main__":
    unittest.main()
