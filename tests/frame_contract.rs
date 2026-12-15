//! M5 red tests — A-share unified frame contract (`src/frame.rs`).
//!
//! These tests pin the wire contract in `docs/a-online-frame-contract.md`
//! (main + quant-core 2026-12-15): 43-byte big-endian envelope, CRC32C over
//! `header[0..39] + payload`, protobuf field numbers for Quote(6)/Tick(7)/
//! Bar(8), canonical symbols, fallback `symbol_id=0`, StreamKey and SeqTracker.

use std::collections::HashSet;

use prost::Message as _;
use stock_a_spider::frame::{
    self, Bar, Frame, FrameHeader, Kind, Level, Quote, SeqStep, SeqTracker, StreamKey, Tick,
    canonical_symbol, flags, parse_canonical_symbol, stream_key, validate_symbol_matches_topic,
};

fn fixture() -> serde_json::Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/trade_cn_vectors.json"
    );
    let text = std::fs::read_to_string(path).expect("fixture exists");
    serde_json::from_str(&text).expect("fixture is valid JSON")
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(text.len() % 2 == 0, "hex string has even length");
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
        .collect()
}

fn num(value: &serde_json::Value, field: &str) -> u64 {
    value[field]
        .as_u64()
        .unwrap_or_else(|| panic!("fixture field `{field}` is a non-negative integer"))
}

fn quote_from_fixture(value: &serde_json::Value) -> Quote {
    let levels = |field: &str| -> Vec<Level> {
        value[field]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| Level {
                price_e8: num(item, "price_e8") as i64,
                volume: num(item, "volume") as i64,
            })
            .collect()
    };
    Quote {
        symbol: value["symbol"].as_str().unwrap().to_string(),
        last_e8: num(value, "last_e8") as i64,
        open_e8: num(value, "open_e8") as i64,
        high_e8: num(value, "high_e8") as i64,
        low_e8: num(value, "low_e8") as i64,
        bid_e8: num(value, "bid_e8") as i64,
        ask_e8: num(value, "ask_e8") as i64,
        bid_qty: num(value, "bid_qty") as i64,
        ask_qty: num(value, "ask_qty") as i64,
        total_vol: num(value, "total_vol") as i64,
        total_amount_e8: num(value, "total_amount_e8") as i64,
        prev_close_e8: num(value, "prev_close_e8") as i64,
        market: num(value, "market") as u32,
        flags: num(value, "flags") as u32,
        in_vol: num(value, "in_vol") as i64,
        out_vol: num(value, "out_vol") as i64,
        bids: levels("bids"),
        asks: levels("asks"),
    }
}

fn tick_from_fixture(value: &serde_json::Value) -> Tick {
    Tick {
        symbol: value["symbol"].as_str().unwrap().to_string(),
        price_e8: num(value, "price_e8") as i64,
        volume: num(value, "volume") as i64,
        side: num(value, "side") as u32,
        trade_ts_ms: num(value, "trade_ts_ms") as i64,
        serial: num(value, "serial") as i64,
    }
}

fn bar_from_fixture(value: &serde_json::Value) -> Bar {
    Bar {
        symbol: value["symbol"].as_str().unwrap().to_string(),
        open_e8: num(value, "open_e8") as i64,
        high_e8: num(value, "high_e8") as i64,
        low_e8: num(value, "low_e8") as i64,
        close_e8: num(value, "close_e8") as i64,
        volume: num(value, "volume") as i64,
        total_amount_e8: num(value, "total_amount_e8") as i64,
        period: num(value, "period") as u32,
        bar_start_ms: num(value, "bar_start_ms") as i64,
        bar_close_ms: num(value, "bar_close_ms") as i64,
        finalized: value["finalized"].as_bool().unwrap(),
        prev_close_e8: num(value, "prev_close_e8") as i64,
        trades: num(value, "trades") as u32,
    }
}

fn header_from_fixture(value: &serde_json::Value) -> FrameHeader {
    FrameHeader::new(
        Kind::from_u8(num(value, "kind") as u8).unwrap(),
        num(value, "flags") as u8,
        num(value, "seq"),
        num(value, "ts_exchange_ms") as i64,
        num(value, "ts_recv_ms") as i64,
        num(value, "symbol_id") as u16,
        u32::try_from(hex_decode(value["payload_hex"].as_str().unwrap()).len()).unwrap(),
    )
}

/// Build raw bytes with a valid envelope + CRC for arbitrary payload bytes.
fn raw_frame(
    kind: u8,
    flags: u8,
    seq: u64,
    ts_exchange_ms: i64,
    ts_recv_ms: i64,
    symbol_id: u16,
    payload: &[u8],
) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(43 + payload.len());
    bytes.extend_from_slice(&frame::MAGIC.to_be_bytes());
    bytes.push(frame::VERSION);
    bytes.push(kind);
    bytes.push(flags);
    bytes.extend_from_slice(&frame::SCHEMA_VERSION.to_be_bytes());
    bytes.extend_from_slice(&seq.to_be_bytes());
    bytes.extend_from_slice(&ts_exchange_ms.to_be_bytes());
    bytes.extend_from_slice(&ts_recv_ms.to_be_bytes());
    bytes.extend_from_slice(&symbol_id.to_be_bytes());
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    let mut covered = bytes.clone();
    covered.extend_from_slice(payload);
    let crc = frame::crc32c(&covered);
    bytes.extend_from_slice(&crc.to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

#[test]
fn contract_constants_and_kind_mapping() {
    assert_eq!(frame::MAGIC, 0x514D_5A4D);
    assert_eq!(frame::VERSION, 1);
    assert_eq!(frame::SCHEMA_VERSION, 1);
    assert_eq!(frame::HEADER_LEN, 43);
    assert_eq!(frame::MAX_PAYLOAD_LEN, 1 << 20);
    assert_eq!(flags::SNAPSHOT, 1 << 0);
    assert_eq!(flags::LAST_IN_BATCH, 1 << 1);
    assert_eq!(flags::HAS_GAP_START, 1 << 2);

    assert_eq!(Kind::Quote.as_u8(), 6);
    assert_eq!(Kind::Tick.as_u8(), 7);
    assert_eq!(Kind::Bar.as_u8(), 8);
    assert_eq!(Kind::Quote.as_str(), "quote");
    assert_eq!(Kind::Tick.as_str(), "tick");
    assert_eq!(Kind::Bar.as_str(), "bar");
    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        assert_eq!(Kind::from_u8(kind.as_u8()), Some(kind));
    }
    for unknown in [0u8, 1, 5, 9, 255] {
        assert_eq!(Kind::from_u8(unknown), None);
    }

    // CRC32C Castagnoli standard check value.
    let check = fixture();
    assert_eq!(
        frame::crc32c(
            check["crc32c_check"]["input_ascii"]
                .as_str()
                .unwrap()
                .as_bytes()
        ),
        0xE306_9283
    );
}

#[test]
fn quote_tick_bar_match_frozen_vectors_and_roundtrip() {
    let vectors = fixture();
    let frame_vectors = &vectors["frame"];

    let quote_value = &frame_vectors["quote"]["decoded"];
    let quote = quote_from_fixture(quote_value);
    let quote_payload = hex_decode(frame_vectors["quote"]["payload_hex"].as_str().unwrap());
    assert_eq!(
        quote.encode_to_vec(),
        quote_payload,
        "Quote field tags/order/default-omission must match frozen vector"
    );
    let quote_frame = Frame::new(
        header_from_fixture(&frame_vectors["quote"]),
        quote_payload.clone(),
    )
    .unwrap();
    let quote_bytes = hex_decode(frame_vectors["quote"]["frame_hex"].as_str().unwrap());
    assert_eq!(quote_frame.encode().unwrap(), quote_bytes);
    assert_eq!(
        quote_frame.encode().unwrap(),
        quote_bytes,
        "encoding is deterministic"
    );

    let decoded = Frame::decode(&quote_bytes).unwrap();
    assert_eq!(decoded.header, quote_frame.header);
    assert_eq!(decoded.payload, quote_payload);
    assert_eq!(Quote::decode(decoded.payload.as_slice()).unwrap(), quote);
    assert_eq!(quote.bids.len(), 5);
    assert_eq!(quote.asks.len(), 5);
    // Contract fixture: in_vol + out_vol == total_vol.
    assert_eq!(quote.in_vol + quote.out_vol, quote.total_vol);

    let tick_value = &frame_vectors["tick"]["decoded"];
    let tick = tick_from_fixture(tick_value);
    let tick_payload = hex_decode(frame_vectors["tick"]["payload_hex"].as_str().unwrap());
    assert_eq!(tick.encode_to_vec(), tick_payload);
    let tick_frame = Frame::new(
        header_from_fixture(&frame_vectors["tick"]),
        tick_payload.clone(),
    )
    .unwrap();
    let tick_bytes = hex_decode(frame_vectors["tick"]["frame_hex"].as_str().unwrap());
    assert_eq!(tick_frame.encode().unwrap(), tick_bytes);
    let decoded = Frame::decode(&tick_bytes).unwrap();
    assert_eq!(decoded.header, tick_frame.header);
    assert_eq!(Tick::decode(decoded.payload.as_slice()).unwrap(), tick);

    let bar_value = &frame_vectors["bar"]["decoded"];
    let bar = bar_from_fixture(bar_value);
    let bar_payload = hex_decode(frame_vectors["bar"]["payload_hex"].as_str().unwrap());
    assert_eq!(bar.encode_to_vec(), bar_payload);
    let bar_frame = Frame::new(
        header_from_fixture(&frame_vectors["bar"]),
        bar_payload.clone(),
    )
    .unwrap();
    let bar_bytes = hex_decode(frame_vectors["bar"]["frame_hex"].as_str().unwrap());
    assert_eq!(bar_frame.encode().unwrap(), bar_bytes);
    let decoded = Frame::decode(&bar_bytes).unwrap();
    assert_eq!(decoded.header, bar_frame.header);
    assert_eq!(Bar::decode(decoded.payload.as_slice()).unwrap(), bar);
    assert!(bar.finalized);

    // Fallback quote (symbol_id = 0) with sparse/default fields omitted.
    let fallback_value = &frame_vectors["fallback_quote"]["decoded"];
    let fallback = quote_from_fixture(fallback_value);
    let fallback_payload = hex_decode(
        frame_vectors["fallback_quote"]["payload_hex"]
            .as_str()
            .unwrap(),
    );
    assert_eq!(fallback.encode_to_vec(), fallback_payload);
    let fallback_frame = Frame::new(
        header_from_fixture(&frame_vectors["fallback_quote"]),
        fallback_payload.clone(),
    )
    .unwrap();
    let fallback_bytes = hex_decode(
        frame_vectors["fallback_quote"]["frame_hex"]
            .as_str()
            .unwrap(),
    );
    assert_eq!(fallback_frame.encode().unwrap(), fallback_bytes);
    assert_eq!(fallback_frame.header.symbol_id, 0);
    assert_eq!(fallback.symbol, "SSE:510300");
    assert!(fallback.bids.is_empty());
    assert_eq!(fallback.open_e8, 0);
    let decoded = Frame::decode(&fallback_bytes).unwrap();
    assert_eq!(Quote::decode(decoded.payload.as_slice()).unwrap(), fallback);
}

#[test]
fn header_field_offsets_are_big_endian_per_contract() {
    let vectors = fixture();
    let bytes = hex_decode(vectors["frame"]["quote"]["frame_hex"].as_str().unwrap());
    let vector = &vectors["frame"]["quote"];

    assert_eq!(&bytes[0..4], &0x514D_5A4Du32.to_be_bytes());
    assert_eq!(bytes[4], 1);
    assert_eq!(bytes[5], 6);
    assert_eq!(bytes[6], 1, "envelope flags");
    assert_eq!(u16::from_be_bytes(bytes[7..9].try_into().unwrap()), 1);
    assert_eq!(
        u64::from_be_bytes(bytes[9..17].try_into().unwrap()),
        num(vector, "seq")
    );
    assert_eq!(
        i64::from_be_bytes(bytes[17..25].try_into().unwrap()),
        num(vector, "ts_exchange_ms") as i64
    );
    assert_eq!(
        i64::from_be_bytes(bytes[25..33].try_into().unwrap()),
        num(vector, "ts_recv_ms") as i64
    );
    assert_eq!(
        u16::from_be_bytes(bytes[33..35].try_into().unwrap()),
        num(vector, "symbol_id") as u16
    );
    let payload = hex_decode(vector["payload_hex"].as_str().unwrap());
    assert_eq!(
        u32::from_be_bytes(bytes[35..39].try_into().unwrap()),
        payload.len() as u32
    );
    assert_eq!(&bytes[43..], payload.as_slice());
    let stored_crc = u32::from_be_bytes(bytes[39..43].try_into().unwrap());
    let mut covered = Vec::new();
    covered.extend_from_slice(&bytes[0..39]);
    covered.extend_from_slice(&payload);
    assert_eq!(stored_crc, frame::crc32c(&covered));

    // Flags helpers on envelope header.
    let snapshot = FrameHeader::new(Kind::Quote, flags::SNAPSHOT, 1, 1, 2, 1, 0);
    assert!(snapshot.is_snapshot());
    let plain = FrameHeader::new(Kind::Quote, 0, 1, 1, 2, 1, 0);
    assert!(!plain.is_snapshot());
}

#[test]
fn decode_rejects_bad_envelopes_in_contract_order() {
    let vectors = fixture();
    let good = hex_decode(vectors["frame"]["quote"]["frame_hex"].as_str().unwrap());

    // Too short to hold a header.
    let short = &good[..42];
    let err = Frame::decode(short).unwrap_err();
    assert_eq!(err.code(), "bad_len");
    assert_eq!(err.offset(), 42);

    // magic → version → kind → schema_version → payload_len → crc32c → protobuf
    let mut bad_magic = good.clone();
    bad_magic[0] ^= 0xFF;
    bad_magic[4] = 99; // also wrong version: magic must win
    let err = Frame::decode(&bad_magic).unwrap_err();
    assert_eq!(err.code(), "bad_magic");
    assert_eq!(err.offset(), 0);

    let mut bad_version = good.clone();
    bad_version[4] = 2;
    let err = Frame::decode(&bad_version).unwrap_err();
    assert_eq!(err.code(), "bad_version");
    assert_eq!(err.offset(), 4);

    let mut bad_kind = good.clone();
    bad_kind[5] = 5;
    let err = Frame::decode(&bad_kind).unwrap_err();
    assert_eq!(err.code(), "bad_kind");
    assert_eq!(err.offset(), 5);

    let mut bad_schema = good.clone();
    bad_schema[7..9].copy_from_slice(&2u16.to_be_bytes());
    let err = Frame::decode(&bad_schema).unwrap_err();
    assert_eq!(err.code(), "bad_schema");
    assert_eq!(err.offset(), 7);

    // Declared payload_len larger than max and also crc-invalid: bad_len wins.
    let mut bad_len = good.clone();
    bad_len[35..39].copy_from_slice(&(frame::MAX_PAYLOAD_LEN + 1).to_be_bytes());
    bad_len[39] ^= 0xFF;
    let err = Frame::decode(&bad_len).unwrap_err();
    assert_eq!(err.code(), "bad_len");
    assert_eq!(err.offset(), 35);

    // Declared payload_len disagrees with bytes actually received.
    let mut short_payload = good.clone();
    short_payload.pop();
    let err = Frame::decode(&short_payload).unwrap_err();
    assert_eq!(err.code(), "bad_len");
    assert_eq!(err.offset(), 35);

    // CRC mismatch beats payload decoding.
    let mut bad_crc = good.clone();
    bad_crc[43] ^= 0x01;
    let err = Frame::decode(&bad_crc).unwrap_err();
    assert_eq!(err.code(), "bad_crc");
    assert_eq!(err.offset(), 39);

    // Envelope + CRC valid, but protobuf payload is malformed.
    let malformed_payload = [0x0Au8, 0xFF];
    let raw = raw_frame(6, 0, 1, 100, 200, 1, &malformed_payload);
    let err = Frame::decode(&raw).unwrap_err();
    assert_eq!(err.code(), "bad_payload");
    assert_eq!(err.offset(), 43);

    // Unknown kind is rejected even if the payload would not parse.
    let raw = raw_frame(9, 0, 1, 100, 200, 1, &malformed_payload);
    let err = Frame::decode(&raw).unwrap_err();
    assert_eq!(err.code(), "bad_kind");
}

#[test]
fn frame_new_rejects_inconsistent_header() {
    let header = FrameHeader::new(Kind::Quote, 0, 1, 100, 200, 1, 5);
    let err = Frame::new(header, vec![1, 2]).unwrap_err();
    assert_eq!(err.code(), "bad_len");
    assert_eq!(err.offset(), 35);

    let mut wrong_version = FrameHeader::new(Kind::Quote, 0, 1, 100, 200, 1, 2);
    wrong_version.version = 2;
    assert_eq!(
        Frame::new(wrong_version, vec![1, 2]).unwrap_err().code(),
        "bad_version"
    );

    let mut wrong_schema = FrameHeader::new(Kind::Quote, 0, 1, 100, 200, 1, 2);
    wrong_schema.schema_version = 2;
    assert_eq!(
        Frame::new(wrong_schema, vec![1, 2]).unwrap_err().code(),
        "bad_schema"
    );
}

#[test]
fn canonical_symbol_rules() {
    assert_eq!(canonical_symbol("560010").unwrap(), "SSE:560010");
    assert_eq!(canonical_symbol("688981").unwrap(), "SSE:688981");
    assert_eq!(canonical_symbol("510300").unwrap(), "SSE:510300");
    assert_eq!(canonical_symbol("000001").unwrap(), "SZSE:000001");
    assert_eq!(canonical_symbol("159915").unwrap(), "SZSE:159915");
    assert_eq!(canonical_symbol("300750").unwrap(), "SZSE:300750");
    assert_eq!(canonical_symbol("002594").unwrap(), "SZSE:002594");
    assert_eq!(canonical_symbol("200001").unwrap(), "SZSE:200001");

    for bad in [
        "", "56001", "5600100", "56001a", "430047", "900901", "ABC123",
    ] {
        let err = canonical_symbol(bad).unwrap_err();
        assert_eq!(err.code(), "bad_symbol", "code `{bad}` must be rejected");
    }

    let sse = parse_canonical_symbol("SSE:560010").unwrap();
    assert_eq!(sse.market, 3);
    assert_eq!(sse.code, "560010");
    let szse = parse_canonical_symbol("SZSE:000001").unwrap();
    assert_eq!(szse.market, 4);
    assert_eq!(szse.code, "000001");

    for bad in [
        "",
        "SSE:000001",
        "SZSE:560010",
        "BSE:430047",
        "SSE:56001",
        "SSE:5600100",
        "sse:560010",
        "SSE560010",
        "SSE:",
    ] {
        let err = parse_canonical_symbol(bad).unwrap_err();
        assert_eq!(err.code(), "bad_symbol", "symbol `{bad}` must be rejected");
    }
}

#[test]
fn symbol_topic_consistency_helper() {
    assert!(validate_symbol_matches_topic("SSE:560010", "quote/SSE:560010").is_ok());
    assert!(validate_symbol_matches_topic("SZSE:000001", "tick/SZSE:000001").is_ok());
    assert!(validate_symbol_matches_topic("SSE:560010", "bar/SSE:560010").is_ok());

    for (symbol, topic) in [
        ("SSE:560010", "quote/SZSE:000001"),
        ("SSE:560010", "quote/"),
        ("SSE:560010", "SSE:560010"),
        ("SSE:560010", "quote/SSE:560010/extra"),
        ("SSE:560010", "unknown/SSE:560010"),
        ("not-canonical", "quote/not-canonical"),
    ] {
        let err = validate_symbol_matches_topic(symbol, topic).unwrap_err();
        assert_eq!(
            err.code(),
            "bad_symbol",
            "`{symbol}` vs `{topic}` must be rejected"
        );
    }
}

#[test]
fn stream_key_and_seq_tracker() {
    assert_eq!(
        stream_key(Kind::Quote, 1, "SSE:560010"),
        StreamKey::SymbolId(1)
    );
    assert_eq!(
        stream_key(Kind::Quote, 0, "SSE:510300"),
        StreamKey::Topic("quote/SSE:510300".to_string())
    );
    assert_eq!(
        stream_key(Kind::Tick, 0, "SZSE:000001"),
        StreamKey::Topic("tick/SZSE:000001".to_string())
    );
    assert_eq!(
        stream_key(Kind::Bar, 0, "SSE:560010"),
        StreamKey::Topic("bar/SSE:560010".to_string())
    );

    let mut keys = HashSet::new();
    keys.insert(stream_key(Kind::Quote, 1, "SSE:560010"));
    keys.insert(stream_key(Kind::Quote, 0, "SSE:510300"));
    keys.insert(stream_key(Kind::Quote, 0, "SSE:510301"));
    keys.insert(stream_key(Kind::Tick, 0, "SSE:510300"));
    assert_eq!(
        keys.len(),
        4,
        "fallback symbols and kinds are separate buckets"
    );
    assert_ne!(
        StreamKey::SymbolId(0),
        StreamKey::Topic("quote/SSE:510300".into())
    );

    let mut tracker = SeqTracker::new();
    assert_eq!(tracker.last(), None);
    assert_eq!(tracker.observe(1), SeqStep::First(1));
    assert_eq!(tracker.last(), Some(1));
    assert_eq!(tracker.observe(2), SeqStep::InOrder(2));
    assert_eq!(tracker.observe(2), SeqStep::Duplicate(2));
    assert_eq!(
        tracker.observe(1),
        SeqStep::Backwards {
            expected: 3,
            got: 1
        }
    );
    assert_eq!(tracker.observe(5), SeqStep::Gap { from: 3, to: 4 });
    assert_eq!(tracker.last(), Some(5));
    assert_eq!(tracker.observe(5), SeqStep::Duplicate(5));
    assert_eq!(tracker.observe(8), SeqStep::Gap { from: 6, to: 7 });
    assert_eq!(
        tracker.observe(7),
        SeqStep::Backwards {
            expected: 9,
            got: 7
        }
    );

    assert_eq!(tracker.gaps(), 2);
    assert_eq!(tracker.lost(), 4);
    assert_eq!(tracker.duplicates(), 2);
    assert_eq!(tracker.backwards(), 2);

    tracker.reset(10);
    assert_eq!(tracker.last(), Some(10));
    assert_eq!(tracker.observe(11), SeqStep::InOrder(11));
    assert_eq!(tracker.gaps(), 2, "reset does not fabricate a gap");
}
