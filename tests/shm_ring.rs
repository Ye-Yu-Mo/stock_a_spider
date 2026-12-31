//! M5 red tests — local SHM ring v1 + symbol table.
//!
//! Byte layout mirrors `quant-core/docs/market-shm.md` §1–§3 confirmed
//! 2026-12-15: 64-byte big-endian header, slots of `16 + slot_size` bytes,
//! seqlock/len/crc32c/frame, CRC32C covering only `frame[0..len]`, reserved
//! 16 bytes zero. Also covers `trade-cn-symbols.json` v1 and fallback
//! `symbol_id = 0` stream bucketing.

use std::fs;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use prost::Message as _;
use stock_a_spider::frame::{self, Frame, FrameHeader, Kind, Quote, StreamKey, stream_key};
use stock_a_spider::shm::{self, Header, ReadOutcome, ShmError, ShmReader, ShmWriter, WriteStatus};
use stock_a_spider::symbol_table::{SymbolRegistry, SymbolTable};

fn fixture() -> serde_json::Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/trade_cn_vectors.json"
    );
    let text = fs::read_to_string(path).expect("fixture exists");
    serde_json::from_str(&text).expect("fixture is valid JSON")
}

fn hex_decode(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
        .collect()
}

fn fixture_frame(name: &str) -> Vec<u8> {
    let vectors = fixture();
    hex_decode(vectors["frame"][name]["frame_hex"].as_str().unwrap())
}

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("trade-cn-m5-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn simple_quote_frame(symbol_id: u16, seq: u64, symbol: &str, price_e8: i64) -> Vec<u8> {
    let quote = Quote {
        symbol: symbol.to_string(),
        last_e8: price_e8,
        open_e8: price_e8,
        high_e8: price_e8,
        low_e8: price_e8,
        bid_e8: price_e8 - 1,
        ask_e8: price_e8 + 1,
        bid_qty: 100,
        ask_qty: 100,
        total_vol: 1000,
        total_amount_e8: price_e8 * 10,
        prev_close_e8: price_e8 - 2,
        market: 3,
        flags: 0,
        in_vol: 400,
        out_vol: 600,
        bids: Vec::new(),
        asks: Vec::new(),
    };
    let payload = quote.encode_to_vec();
    let header = FrameHeader::new(
        Kind::Quote,
        frame::flags::SNAPSHOT,
        seq,
        1_765_800_000_000 + seq as i64,
        1_765_800_000_050 + seq as i64,
        symbol_id,
        payload.len() as u32,
    );
    Frame::new(header, payload).unwrap().encode().unwrap()
}

fn slot_offset(index: u32, slot_size: u32) -> u64 {
    shm::HEADER_LEN as u64 + u64::from(index) * (shm::SLOT_HEADER_LEN as u64 + u64::from(slot_size))
}

/// Raw 16-byte slot header (seqlock u64 + len u32 + crc32c u32) from disk.
fn slot_header_bytes(path: &Path, index: u32, slot_size: u32) -> [u8; 16] {
    let raw = fs::read(path).unwrap();
    let offset = slot_offset(index, slot_size) as usize;
    raw[offset..offset + 16].try_into().unwrap()
}

#[test]
fn layout_constants_and_header_vector_match_market_shm_v1() {
    let vectors = fixture();
    let shm_vec = &vectors["shm"];

    assert_eq!(shm::MAGIC, 0x514D_534D);
    assert_eq!(shm::VERSION, 1);
    assert_eq!(shm::HEADER_LEN, 64);
    assert_eq!(shm::SLOT_HEADER_LEN, 16);
    assert_eq!(shm::DEFAULT_SLOT_COUNT, 4096);
    assert_eq!(shm::DEFAULT_SLOT_SIZE, 2048);
    assert_eq!(shm::MIN_SLOT_SIZE, 64);
    assert_eq!(shm::SYMBOLS_FILE, "trade-cn-symbols.json");
    assert_eq!(shm::file_name(Kind::Quote), "trade-cn-quote.shm");
    assert_eq!(shm::file_name(Kind::Tick), "trade-cn-tick.shm");
    assert_eq!(shm::file_name(Kind::Bar), "trade-cn-bar.shm");

    let symbols_sha = vectors["symbols"]["sha256_prefix_be"].as_u64().unwrap();
    let mut header = Header::new(Kind::Quote, 8, 512, 3).unwrap();
    header.write_count = 17;
    header.dropped = 2;
    header.symbols_sha = symbols_sha;
    let bytes = header.encode();
    assert_eq!(bytes.len(), 64);
    assert_eq!(
        bytes.as_slice(),
        hex_decode(shm_vec["header"]["header_hex"].as_str().unwrap()).as_slice(),
        "64B header must match frozen vector byte-for-byte"
    );
    assert!(
        bytes[48..64].iter().all(|byte| *byte == 0),
        "reserved 16B must be zero"
    );
    assert_eq!(Header::decode(&bytes).unwrap(), header);

    assert_eq!(
        shm_vec["header"]["symbols_sha"].as_u64().unwrap(),
        symbols_sha
    );
}

#[test]
fn writer_header_and_slot_bytes_match_layout_and_vector() {
    let root = TempRoot::new("layout");
    let nested = root.path().join("nested").join("shm");
    let vectors = fixture();
    let symbols_sha = vectors["symbols"]["sha256_prefix_be"].as_u64().unwrap();
    let frame_bytes = fixture_frame("quote");

    let mut writer = ShmWriter::create(&nested, Kind::Quote, 8, 512).unwrap();
    writer.set_symbols_sha(symbols_sha).unwrap();
    assert_eq!(writer.epoch(), 1);
    let status = writer.write_frame(&frame_bytes).unwrap();
    assert_eq!(status, WriteStatus::Written { write_count: 1 });
    assert_eq!(writer.write_count(), 1);
    assert_eq!(writer.dropped(), 0);
    writer.sync().unwrap();

    let path = nested.join("trade-cn-quote.shm");
    assert_eq!(writer.path(), path.as_path());
    let raw = fs::read(&path).unwrap();
    assert_eq!(raw.len() as u64, 64 + 8 * (16 + 512));

    // Directory created 0700, file 0600.
    assert_eq!(
        fs::metadata(&nested).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // Header offsets (big endian).
    assert_eq!(&raw[0..4], b"QMSM");
    assert_eq!(raw[4], 1);
    assert_eq!(raw[5], 6);
    assert_eq!(u16::from_be_bytes(raw[6..8].try_into().unwrap()), 64);
    assert_eq!(u32::from_be_bytes(raw[8..12].try_into().unwrap()), 8);
    assert_eq!(u32::from_be_bytes(raw[12..16].try_into().unwrap()), 512);
    assert_eq!(u64::from_be_bytes(raw[16..24].try_into().unwrap()), 1);
    assert_eq!(u64::from_be_bytes(raw[24..32].try_into().unwrap()), 1);
    assert_eq!(u64::from_be_bytes(raw[32..40].try_into().unwrap()), 0);
    assert_eq!(
        u64::from_be_bytes(raw[40..48].try_into().unwrap()),
        symbols_sha
    );
    assert!(raw[48..64].iter().all(|byte| *byte == 0));

    // Slot 0: seqlock=2, len, crc32c(frame only), frame padded with zeros.
    let offset = slot_offset(0, 512) as usize;
    assert_eq!(offset, 64);
    let slot = &raw[offset..offset + 16 + 512];
    assert_eq!(u64::from_be_bytes(slot[0..8].try_into().unwrap()), 2);
    assert_eq!(
        u32::from_be_bytes(slot[8..12].try_into().unwrap()) as usize,
        frame_bytes.len()
    );
    assert_eq!(
        u32::from_be_bytes(slot[12..16].try_into().unwrap()),
        frame::crc32c(&frame_bytes)
    );
    assert_eq!(&slot[16..16 + frame_bytes.len()], frame_bytes.as_slice());
    assert!(
        slot[16 + frame_bytes.len()..].iter().all(|byte| *byte == 0),
        "unused slot payload bytes must be zero"
    );
    assert!(raw[offset + 16 + 512..].iter().all(|byte| *byte == 0));

    // Fixture slot vector (seqlock=2, frame bytes, zero padding).
    let slot_vec = &vectors["shm"]["slot0"];
    assert_eq!(
        slot_vec["len"].as_u64().unwrap() as usize,
        frame_bytes.len()
    );
    assert_eq!(
        slot_vec["crc32c"].as_u64().unwrap() as u32,
        frame::crc32c(&frame_bytes)
    );
    assert_eq!(
        slot_vec["slot_hex"].as_str().unwrap(),
        hex_encode(slot),
        "slot bytes must match frozen fixture vector"
    );
    assert_eq!(slot_vec["seqlock"].as_u64().unwrap(), 2);

    // Second write targets slot 1 and bumps write_count.
    let frame_two = simple_quote_frame(1, 2, "SSE:560010", 1_200_000_000);
    assert_eq!(
        writer.write_frame(&frame_two).unwrap(),
        WriteStatus::Written { write_count: 2 }
    );
    writer.sync().unwrap();
    let raw = fs::read(&path).unwrap();
    let offset_one = slot_offset(1, 512) as usize;
    assert_eq!(
        u64::from_be_bytes(raw[offset_one..offset_one + 8].try_into().unwrap()),
        2
    );
    assert_eq!(
        u64::from_be_bytes(raw[24..32].try_into().unwrap()),
        2,
        "header write_count updated"
    );
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[test]
fn writer_reader_roundtrip_latest_and_retained_frames() {
    let root = TempRoot::new("roundtrip");
    let quote_one = fixture_frame("quote");
    let quote_two = simple_quote_frame(2, 1, "SZSE:000001", 1_111_000_000);
    let quote_three = simple_quote_frame(1, 43, "SSE:560010", 1_240_000_000);

    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 8, 512).unwrap();
    writer.write_frame(&quote_one).unwrap();
    writer.write_frame(&quote_two).unwrap();
    writer.write_frame(&quote_three).unwrap();
    writer.sync().unwrap();
    drop(writer);

    let reader = ShmReader::open(root.path(), Kind::Quote).unwrap();
    assert_eq!(reader.kind(), Kind::Quote);
    let header = reader.header().unwrap();
    assert_eq!(header.kind, Kind::Quote);
    assert_eq!(header.epoch, 1);
    assert_eq!(header.write_count, 3);
    assert_eq!(header.slot_count, 8);
    assert_eq!(header.slot_size, 512);
    assert_eq!(reader.epoch().unwrap(), 1);
    assert_eq!(reader.write_count().unwrap(), 3);
    assert_eq!(reader.dropped().unwrap(), 0);

    let latest_one = reader.latest(1).unwrap().unwrap();
    assert_eq!(latest_one.header.seq, 43);
    assert_eq!(latest_one.header.symbol_id, 1);
    let decoded = Quote::decode(latest_one.payload.as_slice()).unwrap();
    assert_eq!(decoded.last_e8, 1_240_000_000);
    assert_eq!(latest_one.encode().unwrap(), quote_three);

    let latest_two = reader.latest(2).unwrap().unwrap();
    assert_eq!(latest_two.header.seq, 1);
    assert_eq!(latest_two.encode().unwrap(), quote_two);
    assert_eq!(
        Quote::decode(latest_two.payload.as_slice()).unwrap().symbol,
        "SZSE:000001"
    );

    assert!(reader.latest(99).unwrap().is_none());

    let retained = reader.retained_frames().unwrap();
    assert_eq!(
        retained
            .iter()
            .map(|frame| frame.header.seq)
            .collect::<Vec<_>>(),
        vec![42, 1, 43]
    );
    assert_eq!(retained[0].encode().unwrap(), quote_one);

    // Kind files are independent: tick reader doesn't see quote.
    assert!(ShmReader::open(root.path(), Kind::Tick).is_err());
}

#[test]
fn ring_wrap_reports_overwritten_without_zero_fill() {
    let root = TempRoot::new("wrap");
    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 4, 512).unwrap();
    let frames: Vec<Vec<u8>> = (1..=6)
        .map(|seq| simple_quote_frame(1, seq, "SSE:560010", 1_000_000_000 + seq as i64))
        .collect();
    for bytes in &frames {
        writer.write_frame(bytes).unwrap();
    }
    writer.sync().unwrap();
    drop(writer);

    let reader = ShmReader::open(root.path(), Kind::Quote).unwrap();
    let retained = reader.retained_frames().unwrap();
    assert_eq!(
        retained
            .iter()
            .map(|frame| frame.header.seq)
            .collect::<Vec<_>>(),
        vec![3, 4, 5, 6],
        "only the last slot_count frames survive"
    );

    match reader.read_since(0, StreamKey::SymbolId(1)).unwrap() {
        ReadOutcome::Overwritten { lost, frames: kept } => {
            assert_eq!(
                lost,
                vec![frame::Gap { from: 1, to: 2 }],
                "overwritten prefix is a gap, never zero-filled"
            );
            assert_eq!(
                kept.iter()
                    .map(|frame| frame.header.seq)
                    .collect::<Vec<_>>(),
                vec![3, 4, 5, 6]
            );
            for frame in &kept {
                let seq = frame.header.seq as usize;
                assert_eq!(frame.encode().unwrap(), frames[seq - 1]);
                assert!(!frame.payload.iter().all(|byte| *byte == 0));
            }
        }
        other => panic!("expected Overwritten, got {other:?}"),
    }

    match reader.read_since(1, StreamKey::SymbolId(1)).unwrap() {
        ReadOutcome::Overwritten { lost, frames: kept } => {
            assert_eq!(lost, vec![frame::Gap { from: 2, to: 2 }]);
            assert_eq!(kept.len(), 4);
        }
        other => panic!("expected Overwritten at boundary, got {other:?}"),
    }

    match reader.read_since(2, StreamKey::SymbolId(1)).unwrap() {
        ReadOutcome::Frames(kept) => {
            assert_eq!(
                kept.iter()
                    .map(|frame| frame.header.seq)
                    .collect::<Vec<_>>(),
                vec![3, 4, 5, 6]
            );
        }
        other => panic!("expected Frames, got {other:?}"),
    }
    match reader.read_since(4, StreamKey::SymbolId(1)).unwrap() {
        ReadOutcome::Frames(kept) => {
            assert_eq!(
                kept.iter()
                    .map(|frame| frame.header.seq)
                    .collect::<Vec<_>>(),
                vec![5, 6]
            );
        }
        other => panic!("expected Frames, got {other:?}"),
    }
    assert_eq!(
        reader.read_since(6, StreamKey::SymbolId(1)).unwrap(),
        ReadOutcome::Empty
    );
    assert_eq!(reader.latest(1).unwrap().unwrap().header.seq, 6);
}

#[test]
fn read_since_reports_multiple_gaps_and_keeps_streams_separate() {
    let root = TempRoot::new("gaps");
    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 16, 512).unwrap();
    for seq in [1u64, 2, 5, 7] {
        writer
            .write_frame(&simple_quote_frame(1, seq, "SSE:560010", 1_000_000_000))
            .unwrap();
    }
    // Same seq range on another symbol must not leak into symbol 1's stream.
    for seq in [1u64, 2, 3] {
        writer
            .write_frame(&simple_quote_frame(2, seq, "SZSE:000001", 2_000_000_000))
            .unwrap();
    }
    writer.sync().unwrap();
    drop(writer);

    let reader = ShmReader::open(root.path(), Kind::Quote).unwrap();
    match reader.read_since(0, StreamKey::SymbolId(1)).unwrap() {
        ReadOutcome::Overwritten { lost, frames } => {
            assert_eq!(
                lost,
                vec![frame::Gap { from: 3, to: 4 }, frame::Gap { from: 6, to: 6 }]
            );
            assert_eq!(
                frames
                    .iter()
                    .map(|frame| frame.header.seq)
                    .collect::<Vec<_>>(),
                vec![1, 2, 5, 7]
            );
        }
        other => panic!("expected Overwritten with gaps, got {other:?}"),
    }

    match reader.read_since(2, StreamKey::SymbolId(1)).unwrap() {
        ReadOutcome::Overwritten { lost, frames } => {
            assert_eq!(
                lost,
                vec![frame::Gap { from: 3, to: 4 }, frame::Gap { from: 6, to: 6 }]
            );
            assert_eq!(
                frames
                    .iter()
                    .map(|frame| frame.header.seq)
                    .collect::<Vec<_>>(),
                vec![5, 7]
            );
        }
        other => panic!("expected Overwritten, got {other:?}"),
    }

    match reader.read_since(0, StreamKey::SymbolId(2)).unwrap() {
        ReadOutcome::Frames(frames) => {
            assert_eq!(
                frames
                    .iter()
                    .map(|frame| frame.header.seq)
                    .collect::<Vec<_>>(),
                vec![1, 2, 3]
            );
        }
        other => panic!("expected clean Frames for symbol 2, got {other:?}"),
    }
}

#[test]
fn fallback_symbol_id_zero_buckets_by_payload_symbol_and_topic_key() {
    let root = TempRoot::new("fallback");
    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 16, 512).unwrap();

    writer
        .write_frame(&simple_quote_frame(1, 1, "SSE:560010", 1_000_000_000))
        .unwrap();
    writer
        .write_frame(&simple_quote_frame(1, 2, "SSE:560010", 1_010_000_000))
        .unwrap();
    writer
        .write_frame(&simple_quote_frame(0, 1, "SSE:510300", 4_100_000_000))
        .unwrap();
    writer
        .write_frame(&simple_quote_frame(0, 1, "SSE:510301", 4_200_000_000))
        .unwrap();
    writer
        .write_frame(&simple_quote_frame(0, 2, "SSE:510300", 4_110_000_000))
        .unwrap();
    writer.sync().unwrap();
    drop(writer);

    let reader = ShmReader::open(root.path(), Kind::Quote).unwrap();

    let latest_fallback = reader.latest_by_symbol("SSE:510300").unwrap().unwrap();
    assert_eq!(latest_fallback.header.symbol_id, 0);
    assert_eq!(latest_fallback.header.seq, 2);
    assert_eq!(
        Quote::decode(latest_fallback.payload.as_slice())
            .unwrap()
            .last_e8,
        4_110_000_000
    );
    let latest_other = reader.latest_by_symbol("SSE:510301").unwrap().unwrap();
    assert_eq!(latest_other.header.seq, 1);
    assert_eq!(
        Quote::decode(latest_other.payload.as_slice())
            .unwrap()
            .symbol,
        "SSE:510301"
    );
    assert!(reader.latest_by_symbol("SSE:999999").unwrap().is_none());

    let key_a = stream_key(Kind::Quote, 0, "SSE:510300");
    let key_b = stream_key(Kind::Quote, 0, "SSE:510301");
    assert_eq!(key_a, StreamKey::Topic("quote/SSE:510300".to_string()));
    match reader.read_since(0, key_a.clone()).unwrap() {
        ReadOutcome::Frames(frames) => {
            assert_eq!(
                frames
                    .iter()
                    .map(|frame| frame.header.seq)
                    .collect::<Vec<_>>(),
                vec![1, 2],
                "fallback topic stream isolated from other id=0 symbols"
            );
            for frame in &frames {
                assert_eq!(frame.header.symbol_id, 0);
                assert_eq!(
                    Quote::decode(frame.payload.as_slice()).unwrap().symbol,
                    "SSE:510300"
                );
            }
        }
        other => panic!("expected Frames for fallback topic, got {other:?}"),
    }
    match reader.read_since(1, key_a).unwrap() {
        ReadOutcome::Frames(frames) => {
            assert_eq!(
                frames
                    .iter()
                    .map(|frame| frame.header.seq)
                    .collect::<Vec<_>>(),
                vec![2]
            );
        }
        other => panic!("expected Frames, got {other:?}"),
    }
    match reader.read_since(0, key_b).unwrap() {
        ReadOutcome::Frames(frames) => {
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].header.seq, 1);
        }
        other => panic!("expected Frames, got {other:?}"),
    }
    match reader.read_since(0, StreamKey::SymbolId(1)).unwrap() {
        ReadOutcome::Frames(frames) => {
            assert!(
                frames.iter().all(|frame| frame.header.symbol_id == 1),
                "interned stream must not mix fallback id=0 frames"
            );
            assert_eq!(frames.len(), 2);
        }
        other => panic!("expected Frames for interned id, got {other:?}"),
    }
}

#[test]
fn epoch_restart_resets_ring_and_marks_old_reader_stale() {
    let root = TempRoot::new("epoch");
    let frame_one = simple_quote_frame(1, 1, "SSE:560010", 1_000_000_000);
    let frame_two = simple_quote_frame(1, 2, "SSE:560010", 1_010_000_000);
    let frame_new = simple_quote_frame(1, 1, "SSE:560010", 1_020_000_000);
    let path = root.path().join("trade-cn-quote.shm");

    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 8, 512).unwrap();
    let symbols_sha = 0x1122_3344_5566_7788u64;
    writer.set_symbols_sha(symbols_sha).unwrap();
    writer.write_frame(&frame_one).unwrap();
    writer.write_frame(&frame_two).unwrap();
    assert_eq!(
        writer.write_frame(&vec![0u8; 600]).unwrap(),
        WriteStatus::Dropped {
            len: 600,
            slot_size: 512
        }
    );
    writer.sync().unwrap();
    assert_eq!(writer.epoch(), 1);
    assert_eq!(writer.write_count(), 2);
    assert_eq!(writer.dropped(), 1);
    let old_reader = ShmReader::open(root.path(), Kind::Quote).unwrap();
    assert_eq!(old_reader.epoch().unwrap(), 1);
    match old_reader.read_since(0, StreamKey::SymbolId(1)).unwrap() {
        ReadOutcome::Frames(frames) => assert_eq!(frames.len(), 2),
        other => panic!("expected 2 old epoch frames, got {other:?}"),
    }

    // Same geometry restart: epoch+1 owns a CLEARED ring (counters 0, every
    // slot header zeroed, symbols_sha preserved); old epoch frames vanish.
    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 8, 512).unwrap();
    assert_eq!(writer.epoch(), 2);
    assert_eq!(writer.write_count(), 0);
    assert_eq!(writer.dropped(), 0);
    let header = old_reader.header().unwrap();
    assert_eq!(header.epoch, 2);
    assert_eq!(header.write_count, 0);
    assert_eq!(header.dropped, 0);
    assert_eq!(
        header.symbols_sha, symbols_sha,
        "symbols_sha preserved across restart"
    );
    for index in 0..8 {
        assert_eq!(
            slot_header_bytes(&path, index, 512),
            [0u8; 16],
            "slot {index} header cleared on restart"
        );
    }
    let stale = old_reader.latest(1).unwrap_err();
    assert!(
        matches!(
            stale,
            ShmError::Stale {
                opened: 1,
                current: 2
            }
        ),
        "latest stale: got {stale:?}"
    );
    let stale = old_reader.latest_by_symbol("SSE:560010").unwrap_err();
    assert!(
        matches!(
            stale,
            ShmError::Stale {
                opened: 1,
                current: 2
            }
        ),
        "latest_by_symbol stale: got {stale:?}"
    );
    let stale = old_reader.retained_frames().unwrap_err();
    assert!(
        matches!(
            stale,
            ShmError::Stale {
                opened: 1,
                current: 2
            }
        ),
        "retained_frames stale: got {stale:?}"
    );
    let stale = old_reader
        .read_since(0, StreamKey::SymbolId(1))
        .unwrap_err();
    assert!(
        matches!(
            stale,
            ShmError::Stale {
                opened: 1,
                current: 2
            }
        ),
        "read_since(0) stale: got {stale:?}"
    );
    let stale = old_reader
        .read_since(1, StreamKey::SymbolId(1))
        .unwrap_err();
    assert!(
        matches!(
            stale,
            ShmError::Stale {
                opened: 1,
                current: 2
            }
        ),
        "read_since(1) stale: got {stale:?}"
    );

    let new_reader = ShmReader::open(root.path(), Kind::Quote).unwrap();
    assert_eq!(new_reader.epoch().unwrap(), 2);
    assert_eq!(new_reader.write_count().unwrap(), 0);
    assert!(new_reader.retained_frames().unwrap().is_empty());
    assert!(matches!(
        new_reader.read_since(0, StreamKey::SymbolId(1)).unwrap(),
        ReadOutcome::Empty
    ));
    assert!(new_reader.latest(1).unwrap().is_none());
    assert!(new_reader.latest_by_symbol("SSE:560010").unwrap().is_none());

    // New epoch writes start at slot 0 / seq 1; only the new frame is visible.
    assert_eq!(
        writer.write_frame(&frame_new).unwrap(),
        WriteStatus::Written { write_count: 1 }
    );
    writer.sync().unwrap();
    let header = new_reader.header().unwrap();
    assert_eq!(header.epoch, 2);
    assert_eq!(header.write_count, 1);
    assert_eq!(header.symbols_sha, symbols_sha);
    let retained = new_reader.retained_frames().unwrap();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].encode().unwrap(), frame_new);
    match new_reader.read_since(0, StreamKey::SymbolId(1)).unwrap() {
        ReadOutcome::Frames(frames) => {
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].header.seq, 1);
            assert_eq!(frames[0].encode().unwrap(), frame_new);
        }
        other => panic!("expected only new epoch frame, got {other:?}"),
    }
    assert_eq!(
        new_reader.latest(1).unwrap().unwrap().encode().unwrap(),
        frame_new
    );
    // Old-epoch cursor must not resurface old frames: seq<=cursor is skipped.
    assert!(matches!(
        new_reader.read_since(1, StreamKey::SymbolId(1)).unwrap(),
        ReadOutcome::Empty
    ));

    // Mismatched geometry rebuilds atomically; epoch still advances.
    let mut rebuilt = ShmWriter::create(root.path(), Kind::Quote, 4, 256).unwrap();
    assert_eq!(rebuilt.epoch(), 3);
    assert_eq!(rebuilt.write_count(), 0);
    assert_eq!(rebuilt.dropped(), 0);
    let stale = new_reader.latest(1).unwrap_err();
    assert!(
        matches!(
            stale,
            ShmError::Stale {
                opened: 2,
                current: 3
            }
        ),
        "old geometry reader becomes stale, got {stale:?}"
    );
    let fresh = ShmReader::open(root.path(), Kind::Quote).unwrap();
    let header = fresh.header().unwrap();
    assert_eq!(header.epoch, 3);
    assert_eq!(header.slot_count, 4);
    assert_eq!(header.slot_size, 256);
    assert!(fresh.retained_frames().unwrap().is_empty());
    assert_eq!(
        rebuilt.write_frame(&frame_new).unwrap(),
        WriteStatus::Written { write_count: 1 }
    );
}

#[test]
fn writer_clears_odd_seqlock_after_crash_restart() {
    let root = TempRoot::new("seqlock-fix");
    let frame_one = simple_quote_frame(1, 1, "SSE:560010", 1_000_000_000);
    let frame_new = simple_quote_frame(1, 1, "SSE:560010", 1_020_000_000);
    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 4, 512).unwrap();
    writer.write_frame(&frame_one).unwrap();
    writer.sync().unwrap();
    drop(writer);

    let path = root.path().join("trade-cn-quote.shm");
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.write_at(&1u64.to_be_bytes(), slot_offset(0, 512))
        .unwrap();
    drop(file);

    // Restart clears every slot header (including the torn odd seqlock):
    // crash leftovers are no longer observable by any reader.
    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 4, 512).unwrap();
    assert_eq!(writer.epoch(), 2);
    assert_eq!(writer.write_count(), 0);
    assert_eq!(writer.dropped(), 0);
    assert_eq!(
        slot_header_bytes(&path, 0, 512),
        [0u8; 16],
        "torn slot header zeroed on restart"
    );
    let reader = ShmReader::open(root.path(), Kind::Quote).unwrap();
    assert!(reader.retained_frames().unwrap().is_empty());
    assert!(reader.latest(1).unwrap().is_none());

    // Writes resume from slot 0 with a clean (even) seqlock.
    assert_eq!(
        writer.write_frame(&frame_new).unwrap(),
        WriteStatus::Written { write_count: 1 }
    );
    writer.sync().unwrap();
    let raw = fs::read(&path).unwrap();
    let seqlock = u64::from_be_bytes(
        raw[slot_offset(0, 512) as usize..slot_offset(0, 512) as usize + 8]
            .try_into()
            .unwrap(),
    );
    assert_eq!(seqlock % 2, 0, "seqlock is even after restart and write");
    let latest = reader.latest(1).unwrap().unwrap();
    assert_eq!(latest.header.seq, 1);
    assert_eq!(latest.encode().unwrap(), frame_new);
}

#[test]
fn oversized_frame_is_dropped_and_counted() {
    let root = TempRoot::new("dropped");
    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 4, 256).unwrap();
    let oversized = vec![0xABu8; 300];
    assert_eq!(
        writer.write_frame(&oversized).unwrap(),
        WriteStatus::Dropped {
            len: 300,
            slot_size: 256
        }
    );
    assert_eq!(writer.write_count(), 0);
    assert_eq!(writer.dropped(), 1);
    writer.sync().unwrap();
    let header =
        Header::decode(&fs::read(root.path().join("trade-cn-quote.shm")).unwrap()[..64]).unwrap();
    assert_eq!(header.write_count, 0);
    assert_eq!(header.dropped, 1);

    // Slot 0 remains untouched after the drop.
    let raw = fs::read(root.path().join("trade-cn-quote.shm")).unwrap();
    assert!(raw[64..].iter().all(|byte| *byte == 0));

    let valid = fixture_frame("quote");
    assert_eq!(
        writer.write_frame(&valid).unwrap(),
        WriteStatus::Written { write_count: 1 }
    );
    assert_eq!(writer.dropped(), 1);
    writer.sync().unwrap();
    let raw = fs::read(root.path().join("trade-cn-quote.shm")).unwrap();
    assert_eq!(u64::from_be_bytes(raw[24..32].try_into().unwrap()), 1);
    assert_eq!(u64::from_be_bytes(raw[32..40].try_into().unwrap()), 1);
    let reader = ShmReader::open(root.path(), Kind::Quote).unwrap();
    assert_eq!(reader.dropped().unwrap(), 1);
    assert_eq!(reader.write_count().unwrap(), 1);
    assert_eq!(reader.latest(1).unwrap().unwrap().encode().unwrap(), valid);
}

#[test]
fn reader_rejects_bad_crc_and_corrupt_headers() {
    let root = TempRoot::new("corrupt");
    let frame_bytes = fixture_frame("quote");
    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 8, 512).unwrap();
    writer.write_frame(&frame_bytes).unwrap();
    writer.sync().unwrap();
    drop(writer);
    let path = root.path().join("trade-cn-quote.shm");
    let original = fs::read(&path).unwrap();

    // Corrupt one payload byte (seqlock stays valid) → CRC mismatch.
    let mut bad_crc = original.clone();
    bad_crc[slot_offset(0, 512) as usize + 16 + 43] ^= 0x01;
    fs::write(&path, &bad_crc).unwrap();
    let reader = ShmReader::open(root.path(), Kind::Quote).unwrap();
    let err = reader.latest(1).unwrap_err();
    assert!(
        err.to_string().to_lowercase().contains("crc"),
        "bad crc error should name crc: {err}"
    );
    assert!(reader.retained_frames().is_err());
    assert!(reader.read_since(0, StreamKey::SymbolId(1)).is_err());

    // Header corruptions reject at open.
    #[allow(clippy::type_complexity)]
    let mutations: Vec<(&str, Box<dyn Fn(&mut Vec<u8>)>)> = vec![
        ("magic", Box::new(|raw| raw[3] ^= 0xFF)),
        ("version", Box::new(|raw| raw[4] = 2)),
        ("kind", Box::new(|raw| raw[5] = 9)),
        (
            "header_len",
            Box::new(|raw| raw[6..8].copy_from_slice(&63u16.to_be_bytes())),
        ),
        (
            "slot_count",
            Box::new(|raw| raw[8..12].copy_from_slice(&3u32.to_be_bytes())),
        ),
        (
            "slot_size",
            Box::new(|raw| raw[12..16].copy_from_slice(&32u32.to_be_bytes())),
        ),
    ];
    for (name, mutate) in mutations {
        let mut raw = original.clone();
        mutate(&mut raw);
        fs::write(&path, &raw).unwrap();
        assert!(
            ShmReader::open(root.path(), Kind::Quote).is_err(),
            "open must reject corrupt {name}"
        );
    }

    // Truncated ring file.
    fs::write(&path, &original[..original.len() - 10]).unwrap();
    assert!(ShmReader::open(root.path(), Kind::Quote).is_err());

    // Kind mismatch: quote bytes under the tick filename.
    fs::write(&path, &original).unwrap();
    fs::write(root.path().join("trade-cn-tick.shm"), &original).unwrap();
    assert!(ShmReader::open(root.path(), Kind::Tick).is_err());
}

#[test]
fn reader_never_sees_a_torn_frame_under_concurrent_writes() {
    const SEQUENCES: u64 = 64;
    const WRITES: u64 = 2_000;

    let root = TempRoot::new("seqlock-stress");
    let expected: Arc<Vec<Vec<u8>>> = Arc::new(
        (1..=SEQUENCES)
            .map(|seq| simple_quote_frame(1, seq, "SSE:560010", 1_000_000_000 + seq as i64))
            .collect(),
    );
    let done = Arc::new(AtomicBool::new(false));

    let writer_root = root.path().to_path_buf();
    let writer_done = Arc::clone(&done);
    let writer_expected = Arc::clone(&expected);
    let writer_thread = thread::spawn(move || {
        let mut writer = ShmWriter::create(&writer_root, Kind::Quote, 8, 256).unwrap();
        for turn in 0..WRITES {
            let seq = (turn % SEQUENCES) + 1;
            writer
                .write_frame(&writer_expected[seq as usize - 1])
                .unwrap();
            if turn % 8 == 0 {
                thread::sleep(Duration::from_micros(150));
            }
        }
        writer_done.store(true, Ordering::SeqCst);
        writer
    });

    let mut reader = None;
    for _ in 0..200 {
        if let Ok(opened) = ShmReader::open(root.path(), Kind::Quote) {
            reader = Some(opened);
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let reader = reader.expect("reader opened");

    let mut last_seq = 0u64;
    let mut observed = 0usize;
    let mut unstable = 0usize;
    while !done.load(Ordering::SeqCst) {
        let outcome = match reader.read_since(last_seq, StreamKey::SymbolId(1)) {
            Ok(outcome) => outcome,
            Err(ShmError::Unstable { .. }) => {
                unstable += 1;
                continue;
            }
            Err(error) => panic!("unexpected read error: {error}"),
        };
        let frames = match outcome {
            ReadOutcome::Empty => continue,
            ReadOutcome::Frames(frames) => frames,
            ReadOutcome::Overwritten { lost, frames } => {
                assert!(
                    lost.iter()
                        .all(|gap| gap.from <= gap.to && gap.from > last_seq)
                );
                frames
            }
        };
        for frame in frames {
            let seq = frame.header.seq;
            assert!((1..=SEQUENCES).contains(&seq), "unexpected seq {seq}");
            assert_eq!(
                frame.encode().unwrap(),
                expected[seq as usize - 1],
                "torn frame at seq {seq}"
            );
            last_seq = last_seq.max(seq);
            observed += 1;
        }
        match reader.latest(1) {
            Ok(Some(latest)) => {
                let seq = latest.header.seq;
                assert_eq!(latest.encode().unwrap(), expected[seq as usize - 1]);
                observed += 1;
            }
            Ok(None) => {}
            Err(ShmError::Unstable { .. }) => unstable += 1,
            Err(error) => panic!("unexpected latest error: {error}"),
        }
    }

    let writer = writer_thread.join().unwrap();
    assert_eq!(writer.write_count(), WRITES);
    assert!(observed > 0, "reader never observed a frame");
    eprintln!("seqlock stress: observed={observed} unstable={unstable} writes={WRITES}");
}

#[test]
fn symbol_table_json_v1_sha_and_atomic_save() {
    let vectors = fixture();
    let json = vectors["symbols"]["json"].as_str().unwrap();
    let expected_sha = vectors["symbols"]["sha256_prefix_be"].as_u64().unwrap();

    let table = SymbolTable::parse(json).unwrap();
    assert_eq!(
        table.to_json(),
        json,
        "to_json is deterministic and matches v1 format"
    );
    assert_eq!(SymbolTable::parse(&table.to_json()).unwrap(), table);
    assert_eq!(table.id_of("SSE:560010"), Some(1));
    assert_eq!(table.id_of("SZSE:000001"), Some(2));
    assert_eq!(table.id_of("SSE:510300"), None);
    assert_eq!(table.name_of(1), Some("SSE:560010"));
    assert_eq!(table.name_of(2), Some("SZSE:000001"));
    assert_eq!(table.name_of(0), None);
    assert_eq!(
        table.iter().collect::<Vec<_>>(),
        vec![(1u16, "SSE:560010"), (2u16, "SZSE:000001")]
    );
    assert_eq!(table.len(), 2);

    let from_pairs = SymbolTable::new(vec![
        (2u16, "SZSE:000001".to_string()),
        (1u16, "SSE:560010".to_string()),
    ])
    .unwrap();
    assert_eq!(from_pairs.to_json(), json, "ids serialise ascending");

    let root = TempRoot::new("symbols");
    let path = root.path().join("trade-cn-symbols.json");
    let sha = table.save_atomic(&path).unwrap();
    assert_eq!(sha, expected_sha, "sha256 first 8 bytes big-endian");
    assert_eq!(fs::read_to_string(&path).unwrap(), json);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let entries: Vec<_> = fs::read_dir(root.path()).unwrap().collect();
    assert_eq!(entries.len(), 1, "atomic save leaves no temp files");
    assert_eq!(SymbolTable::load(&path).unwrap(), table);
}

#[test]
fn symbol_table_rejects_invalid_tables() {
    assert!(SymbolTable::new(vec![(0u16, "SSE:560010".to_string())]).is_err());
    assert!(
        SymbolTable::new(vec![
            (1u16, "SSE:560010".to_string()),
            (1u16, "SZSE:000001".to_string())
        ])
        .is_err()
    );
    assert!(
        SymbolTable::new(vec![
            (1u16, "SSE:560010".to_string()),
            (2u16, "SSE:560010".to_string())
        ])
        .is_err()
    );
    assert!(SymbolTable::new(vec![(1u16, String::new())]).is_err());

    for bad in [
        "",
        "not json",
        "[]",
        "{\"symbols\":{\"1\":\"SSE:560010\"}}",
        "{\"version\":2,\"symbols\":{\"1\":\"SSE:560010\"}}",
        "{\"version\":1}",
        "{\"version\":1,\"symbols\":[]}",
        "{\"version\":1,\"symbols\":{\"abc\":\"SSE:560010\"}}",
        "{\"version\":1,\"symbols\":{\"0\":\"SSE:560010\"}}",
        "{\"version\":1,\"symbols\":{\"65536\":\"SSE:560010\"}}",
        "{\"version\":1,\"symbols\":{\"1\":1}}",
        "{\"version\":1,\"symbols\":{\"1\":\"\"}}",
    ] {
        assert!(SymbolTable::parse(bad).is_err(), "must reject `{bad}`");
    }

    let max = SymbolTable::parse("{\"version\":1,\"symbols\":{\"65535\":\"SSE:560010\"}}").unwrap();
    assert_eq!(max.name_of(65535), Some("SSE:560010"));
}

#[test]
fn symbol_table_fallback_append_only_and_no_id_reuse() {
    let table = SymbolTable::parse(
        "{\"version\":1,\"symbols\":{\"1\":\"SSE:560010\",\"2\":\"SZSE:000001\"}}",
    )
    .unwrap();
    assert_eq!(table.resolve_or_fallback("SSE:560010"), (1, false));
    assert_eq!(table.resolve_or_fallback("SZSE:000001"), (2, false));
    assert_eq!(table.resolve_or_fallback("SSE:510300"), (0, true));
    assert_eq!(
        table.len(),
        2,
        "fallback must not allocate or mutate the table"
    );
    assert_eq!(table.id_of("SSE:510300"), None);
    assert_eq!(table.name_of(0), None, "id 0 is never allocated");

    // Gaps in ids are not reused: next id is max(existing)+1.
    let mut sparse = SymbolTable::parse(
        "{\"version\":1,\"symbols\":{\"2\":\"SZSE:000001\",\"5\":\"SSE:560010\"}}",
    )
    .unwrap();
    assert_eq!(sparse.add("SSE:510300").unwrap(), 6);
    assert_eq!(sparse.id_of("SSE:510300"), Some(6));
    assert_eq!(sparse.id_of("SZSE:000001"), Some(2));
    assert_eq!(sparse.id_of("SSE:560010"), Some(5));
    assert_eq!(sparse.len(), 3);
    assert!(
        sparse.add("SSE:510300").is_err(),
        "add rejects duplicate names"
    );
    assert_eq!(sparse.len(), 3);
    assert_eq!(sparse.ensure("SSE:510300").unwrap(), 6);
    assert_eq!(sparse.ensure("SSE:510301").unwrap(), 7);
    assert_eq!(sparse.len(), 4);

    let mut full =
        SymbolTable::parse("{\"version\":1,\"symbols\":{\"65535\":\"SSE:560010\"}}").unwrap();
    assert!(full.add("SZSE:000001").is_err(), "u16 overflow rejected");
    assert!(full.ensure("SZSE:000001").is_err(), "u16 overflow rejected");
    assert_eq!(full.len(), 1);
}

#[test]
fn symbol_registry_merges_watchlist_with_existing_ids() {
    let existing = SymbolTable::parse(
        "{\"version\":1,\"symbols\":{\"2\":\"SZSE:000001\",\"5\":\"SSE:560010\"}}",
    )
    .unwrap();
    let mut registry = SymbolRegistry::new(existing);
    let watchlist = vec![
        "SSE:560010".to_string(),
        "SZSE:000001".to_string(),
        "SSE:510300".to_string(),
    ];
    assert!(registry.merge_watchlist(&watchlist).unwrap());
    let table = registry.table();
    assert_eq!(table.id_of("SZSE:000001"), Some(2), "existing id preserved");
    assert_eq!(table.id_of("SSE:560010"), Some(5), "existing id preserved");
    assert_eq!(
        table.id_of("SSE:510300"),
        Some(6),
        "new code appended max+1"
    );
    assert_eq!(table.len(), 3);

    // Second merge is idempotent.
    assert!(!registry.merge_watchlist(&watchlist).unwrap());
    assert_eq!(registry.table().len(), 3);
    assert_eq!(registry.resolve_or_fallback("SSE:510300"), (6, false));
    assert_eq!(registry.resolve_or_fallback("SSE:510301"), (0, true));

    let table = registry.into_table();
    assert_eq!(table.id_of("SSE:510300"), Some(6));
}
