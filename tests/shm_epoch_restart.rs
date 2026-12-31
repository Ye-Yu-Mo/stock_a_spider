//! M16 red tests — SHM writer epoch restart / hot-toggle clears the ring (P0 #1).
//!
//! Non-PG minimal reproduction of audit item 309 P0 #1:
//! `Publisher` restart (same root second `Publisher::new`) and hot toggling
//! `shm.enabled` (`set_enabled(false)` → `set_enabled(true)`) both go through
//! `ShmWriter::create` on matching geometry. The new epoch must own a cleared
//! ring: `write_count = 0`, `dropped = 0`, slot headers zeroed, `symbols_sha`
//! preserved; new-epoch `seq` restarts at 1 per stream. Old-epoch frames must
//! never be visible to any reader, and old readers must get
//! `ShmError::Stale { opened, current }` on every data read.
//!
//! Contract: `TODO-M16.md` §0 (1–5), `docs/a-online-client.md` §1.3/§3.4.

#![allow(clippy::field_reassign_with_default)]

use std::fs;
use std::path::{Path, PathBuf};

use market_protocol::v1::{Kline, Market, Period, Quote, Symbol, Tick};
use prost::Message as _;
use stock_a_spider::config::{Config, SymbolConfig};
use stock_a_spider::frame::{self, Kind, StreamKey};
use stock_a_spider::publisher::{PublishResult, Publisher};
use stock_a_spider::shm::{ReadOutcome, ShmError, ShmReader};
use stock_a_spider::symbol::symbol;
use stock_a_spider::symbol_table::{SymbolTable, sha256_prefix_be};

/// 2026-08-28 09:30:00 +08:00（分钟对齐）。
const T0: i64 = 1_787_880_600_000;
/// 下一分钟同一时刻（新 epoch 的新时间戳）。
const T1: i64 = T0 + 60_000;

const KINDS: [Kind; 3] = [Kind::Quote, Kind::Tick, Kind::Bar];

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
            std::env::temp_dir().join(format!("trade-cn-m16-{tag}-{}-{nanos}", std::process::id()));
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

fn config_for(root: &Path) -> Config {
    let mut config = Config::default();
    config.watchlist = vec![SymbolConfig {
        market: "A".into(),
        code: "560010".into(),
    }];
    config.periods = vec!["1m".into()];
    config.shm.enabled = true;
    config.shm.root = root.to_path_buf();
    config.shm.slot_count = 16;
    config.shm.slot_size = 2048;
    config
}

fn input_quote(ts: i64, price: f64) -> Quote {
    Quote {
        ts: Some(ts),
        price: Some(price),
        open: Some(price),
        high: Some(price),
        low: Some(price),
        pre_close: Some(price),
        volume: Some(1_000.0),
        amount: Some(price * 1_000.0),
        in_vol: Some(400.0),
        out_vol: Some(600.0),
    }
}

fn input_tick(ts: i64, price: f64, serial: i64) -> Tick {
    Tick {
        ts: Some(ts),
        price: Some(price),
        volume: Some(100.0),
        buy_price: None,
        sell_price: None,
        inout_flag: None,
        serial: Some(serial),
    }
}

fn input_kline(bar_start: i64, price: f64) -> Kline {
    Kline {
        ts: Some(bar_start),
        period: Some(Period::M1 as i32),
        open: Some(price),
        high: Some(price),
        low: Some(price),
        close: Some(price),
        volume: Some(100.0),
        amount: Some(price * 100.0),
        turnover: None,
        pre_close: None,
    }
}

/// Publish one quote/tick/bar frame on the same symbol/stream in the current epoch.
fn publish_cycle(
    publisher: &mut Publisher,
    sym: &Symbol,
    ts_recv_ms: i64,
    price: f64,
    serial: i64,
    bar_start_ms: i64,
) {
    let quote = publisher.publish_quote(sym, &input_quote(ts_recv_ms, price), None, ts_recv_ms);
    assert!(
        quote.written && !quote.error && !quote.fallback,
        "quote frame must be written: {quote:?}"
    );
    let tick = publisher.publish_tick(sym, &input_tick(ts_recv_ms, price, serial), ts_recv_ms);
    assert!(
        tick.written && !tick.error && !tick.fallback,
        "tick frame must be written: {tick:?}"
    );
    let bar = publisher.publish_bar(sym, &input_kline(bar_start_ms, price), false, ts_recv_ms);
    assert!(
        bar.written && !bar.error && !bar.fallback,
        "bar frame must be written: {bar:?}"
    );
}

fn open_epoch(
    root: &Path,
    kind: Kind,
    expected_epoch: u64,
    expected_write_count: u64,
) -> ShmReader {
    let reader = ShmReader::open(root, kind).expect("open shm reader");
    let header = reader.header().expect("read shm header");
    assert_eq!(header.epoch, expected_epoch, "{kind} epoch");
    assert_eq!(
        header.write_count, expected_write_count,
        "{kind} write_count"
    );
    reader
}

fn symbols_sha(root: &Path) -> (u64, Vec<u8>) {
    let bytes = fs::read(root.join("trade-cn-symbols.json")).expect("read symbols file");
    (sha256_prefix_be(&bytes), bytes)
}

/// Start epoch 1 with one frame per kind, then verify a same-root restart
/// gives epoch 2 a cleared ring and only new-epoch frames are readable.
#[test]
fn restart_same_root_starts_new_epoch_and_isolates_new_frames() {
    let root = TempRoot::new("restart");
    let config = config_for(root.path());
    let sym = symbol(Market::A, "560010");

    let mut publisher1 = Publisher::new(&config).expect("publisher 1");
    publish_cycle(&mut publisher1, &sym, T0, 3.208, 1, T0);

    let (sha_before, symbols_before) = symbols_sha(root.path());
    let old_readers: Vec<(Kind, ShmReader)> = KINDS
        .into_iter()
        .map(|kind| {
            let reader = open_epoch(root.path(), kind, 1, 1);
            assert_eq!(reader.dropped().expect("dropped"), 0, "{kind} dropped");
            assert_eq!(
                reader.symbols_sha().expect("symbols_sha"),
                sha_before,
                "{kind} symbols_sha"
            );
            // Old epoch reader establishes its cursor at seq=1.
            match reader
                .read_since(0, StreamKey::SymbolId(1))
                .expect("old read_since(0)")
            {
                ReadOutcome::Frames(frames) => {
                    assert_eq!(frames.len(), 1, "{kind}: one old epoch frame");
                    assert_eq!(frames[0].header.seq, 1, "{kind}: old epoch seq=1");
                    assert_eq!(frames[0].header.ts_recv_ms, T0, "{kind}: old epoch ts_recv");
                }
                other => panic!("{kind}: expected old epoch Frames, got {other:?}"),
            }
            (kind, reader)
        })
        .collect();
    drop(publisher1);

    // Same-root process restart: Publisher::new → ShmWriter::create reuse branch.
    let mut publisher2 = Publisher::new(&config).expect("publisher 2");

    for (kind, old_reader) in &old_readers {
        let fresh = ShmReader::open(root.path(), *kind).expect("fresh reader after restart");
        let header = fresh.header().expect("header after restart");
        assert_eq!(header.epoch, 2, "{kind} epoch after restart");
        assert_eq!(
            header.write_count, 0,
            "{kind} write_count resets on restart"
        );
        assert_eq!(header.dropped, 0, "{kind} dropped resets on restart");
        assert_eq!(
            header.symbols_sha, sha_before,
            "{kind} symbols_sha preserved"
        );
        assert!(
            fresh.retained_frames().expect("retained").is_empty(),
            "{kind} old epoch frames must be cleared"
        );
        assert!(
            matches!(
                fresh
                    .read_since(0, StreamKey::SymbolId(1))
                    .expect("fresh read_since(0)"),
                ReadOutcome::Empty
            ),
            "{kind}: cleared ring has no frames"
        );
        assert!(fresh.latest(1).expect("latest").is_none(), "{kind} latest");
        assert!(
            fresh
                .latest_by_symbol("SSE:560010")
                .expect("latest_by_symbol")
                .is_none(),
            "{kind} latest_by_symbol"
        );

        // Every data read on the old reader is Stale{1,2}, never silent/empty/old.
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
            "{kind} read_since(1) stale: {stale:?}"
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
            "{kind} read_since(0) stale: {stale:?}"
        );
        let stale = old_reader.latest(1).unwrap_err();
        assert!(
            matches!(
                stale,
                ShmError::Stale {
                    opened: 1,
                    current: 2
                }
            ),
            "{kind} latest stale: {stale:?}"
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
            "{kind} latest_by_symbol stale: {stale:?}"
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
            "{kind} retained_frames stale: {stale:?}"
        );
    }

    // New epoch: one frame per kind, seq=1, new payload values and new ts.
    publish_cycle(&mut publisher2, &sym, T1, 3.21, 2, T1);

    for kind in KINDS {
        let reader = open_epoch(root.path(), kind, 2, 1);
        assert_eq!(reader.dropped().expect("dropped"), 0, "{kind} dropped");
        assert_eq!(
            reader.symbols_sha().expect("symbols_sha"),
            sha_before,
            "{kind} symbols_sha"
        );

        let frames = match reader
            .read_since(0, StreamKey::SymbolId(1))
            .expect("read_since(0)")
        {
            ReadOutcome::Frames(frames) => frames,
            other => panic!("{kind}: expected Frames without fake gap, got {other:?}"),
        };
        assert_eq!(frames.len(), 1, "{kind}: exactly one new-epoch frame");
        let frame = &frames[0];
        assert_eq!(frame.header.seq, 1, "{kind}: seq restarts at 1");
        assert_eq!(frame.header.symbol_id, 1, "{kind}: symbol_id stable");
        assert_eq!(frame.header.ts_recv_ms, T1, "{kind}: new ts_recv");
        match kind {
            Kind::Quote => {
                assert_eq!(frame.header.ts_exchange_ms, T1, "quote new ts_exchange");
                let quote = frame::Quote::decode(frame.payload.as_slice()).expect("quote payload");
                assert_eq!(quote.symbol, "SSE:560010");
                assert_eq!(quote.last_e8, 321_000_000, "quote new value");
            }
            Kind::Tick => {
                assert_eq!(frame.header.ts_exchange_ms, T1, "tick new ts_exchange");
                let tick = frame::Tick::decode(frame.payload.as_slice()).expect("tick payload");
                assert_eq!(tick.price_e8, 321_000_000, "tick new value");
                assert_eq!(tick.serial, 2, "tick new serial");
            }
            Kind::Bar => {
                assert_eq!(frame.header.ts_exchange_ms, T1, "bar new ts_exchange");
                let bar = frame::Bar::decode(frame.payload.as_slice()).expect("bar payload");
                assert_eq!(bar.close_e8, 321_000_000, "bar new value");
                assert_eq!(bar.bar_start_ms, T1);
            }
        }

        // retained_frames / latest* only see the new-epoch frame.
        let retained = reader.retained_frames().expect("retained");
        assert_eq!(retained.len(), 1, "{kind}: retained only new epoch");
        assert_eq!(retained[0].header.seq, 1);
        assert_eq!(retained[0].header.ts_recv_ms, T1);
        assert_ne!(retained[0].header.ts_recv_ms, T0);
        assert_eq!(retained[0].payload, frame.payload);

        let latest = reader.latest(1).expect("latest").expect("latest frame");
        assert_eq!(latest.header.seq, 1);
        assert_eq!(latest.header.ts_recv_ms, T1);
        let latest_symbol = reader
            .latest_by_symbol("SSE:560010")
            .expect("latest_by_symbol")
            .expect("latest by symbol");
        assert_eq!(latest_symbol.header.seq, 1);
        assert_eq!(latest_symbol.header.ts_recv_ms, T1);
    }

    // Caller contract (§3.4): reopen after Stale + reset cursor to 0 → full new window.
    for kind in KINDS {
        let reopened = ShmReader::open(root.path(), kind).expect("reopened reader");
        match reopened
            .read_since(0, StreamKey::SymbolId(1))
            .expect("reopen read_since(0)")
        {
            ReadOutcome::Frames(frames) => {
                assert_eq!(frames.len(), 1, "{kind}: reopened full new window");
                assert_eq!(frames[0].header.seq, 1);
                assert_eq!(frames[0].header.ts_recv_ms, T1);
            }
            other => panic!("{kind}: expected Frames after reopen, got {other:?}"),
        }
    }

    // Symbol table append-only / ids stable / symbols_sha write-back unchanged.
    let (sha_after, symbols_after) = symbols_sha(root.path());
    assert_eq!(
        sha_after, sha_before,
        "symbols_sha unchanged across restart"
    );
    assert_eq!(symbols_after, symbols_before, "symbols file unchanged");
    let table =
        SymbolTable::load(&root.path().join("trade-cn-symbols.json")).expect("symbol table");
    assert_eq!(table.id_of("SSE:560010"), Some(1), "symbol id stable");

    drop(publisher2);
}

/// Hot toggling `shm.enabled` off → on follows `ShmWriter::create` and opens a
/// new cleared epoch; publishes while disabled stay skipped (existing rollback).
#[test]
fn hot_toggle_shm_enabled_opens_new_epoch_and_clears_old_frames() {
    let root = TempRoot::new("hot-toggle");
    let config = config_for(root.path());
    let sym = symbol(Market::A, "560010");

    let mut publisher = Publisher::new(&config).expect("publisher");
    publish_cycle(&mut publisher, &sym, T0, 3.208, 1, T0);
    let (sha_before, _) = symbols_sha(root.path());

    let old_readers: Vec<(Kind, ShmReader)> = KINDS
        .into_iter()
        .map(|kind| {
            let reader = open_epoch(root.path(), kind, 1, 1);
            match reader
                .read_since(0, StreamKey::SymbolId(1))
                .expect("old read_since(0)")
            {
                ReadOutcome::Frames(frames) => {
                    assert_eq!(frames.len(), 1);
                    assert_eq!(frames[0].header.ts_recv_ms, T0);
                }
                other => panic!("{kind}: expected old epoch Frames, got {other:?}"),
            }
            (kind, reader)
        })
        .collect();

    // Hot toggle off: publishes are skipped; ring stays untouched at epoch 1.
    publisher.set_enabled(false).expect("disable shm");
    let skipped_quote =
        publisher.publish_quote(&sym, &input_quote(T0 + 1_000, 3.209), None, T0 + 1_000);
    assert_eq!(
        skipped_quote,
        PublishResult::default(),
        "disabled quote publish skipped"
    );
    let skipped_tick = publisher.publish_tick(&sym, &input_tick(T0 + 1_000, 3.209, 9), T0 + 1_000);
    assert_eq!(
        skipped_tick,
        PublishResult::default(),
        "disabled tick publish skipped"
    );
    let skipped_bar = publisher.publish_bar(&sym, &input_kline(T0, 3.209), false, T0 + 1_000);
    assert_eq!(
        skipped_bar,
        PublishResult::default(),
        "disabled bar publish skipped"
    );

    for (kind, old_reader) in &old_readers {
        let header = old_reader.header().expect("header while disabled");
        assert_eq!(header.epoch, 1, "{kind}: disabled leaves epoch untouched");
        assert_eq!(
            header.write_count, 1,
            "{kind}: disabled leaves write_count untouched"
        );
        assert_eq!(
            old_reader.epoch().expect("epoch while disabled"),
            1,
            "{kind}: reader must not be stale while disabled"
        );
        match old_reader
            .read_since(1, StreamKey::SymbolId(1))
            .expect("read while disabled")
        {
            ReadOutcome::Empty => {}
            other => panic!("{kind}: disabled publisher must not write frames, got {other:?}"),
        }
    }

    // Hot toggle on: reuse geometry → epoch 2, counters 0, slot headers zeroed.
    publisher.set_enabled(true).expect("re-enable shm");
    for (kind, old_reader) in &old_readers {
        let fresh = ShmReader::open(root.path(), *kind).expect("fresh reader after re-enable");
        let header = fresh.header().expect("header after re-enable");
        assert_eq!(header.epoch, 2, "{kind}: hot re-enable opens epoch 2");
        assert_eq!(
            header.write_count, 0,
            "{kind}: hot re-enable clears write_count"
        );
        assert_eq!(header.dropped, 0, "{kind}: hot re-enable clears dropped");
        assert_eq!(
            header.symbols_sha, sha_before,
            "{kind}: symbols_sha preserved"
        );
        assert!(
            fresh.retained_frames().expect("retained").is_empty(),
            "{kind}: hot re-enable clears old epoch frames"
        );
        assert!(
            matches!(
                fresh
                    .read_since(0, StreamKey::SymbolId(1))
                    .expect("read_since(0) after re-enable"),
                ReadOutcome::Empty
            ),
            "{kind}: cleared ring has no frames"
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
            "{kind} read_since(1) stale: {stale:?}"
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
            "{kind} retained_frames stale: {stale:?}"
        );
    }

    // Publish one frame per kind in epoch 2 with new values/ts.
    publish_cycle(&mut publisher, &sym, T1, 3.21, 2, T1);

    for kind in KINDS {
        let reader = open_epoch(root.path(), kind, 2, 1);
        assert_eq!(reader.dropped().expect("dropped"), 0, "{kind} dropped");
        let frames = match reader
            .read_since(0, StreamKey::SymbolId(1))
            .expect("read_since(0) after hot toggle")
        {
            ReadOutcome::Frames(frames) => frames,
            other => panic!("{kind}: expected Frames after hot toggle, got {other:?}"),
        };
        assert_eq!(frames.len(), 1, "{kind}: only new epoch frame");
        assert_eq!(frames[0].header.seq, 1, "{kind}: seq restarts at 1");
        assert_eq!(frames[0].header.ts_recv_ms, T1, "{kind}: new ts_recv");
        assert_ne!(frames[0].header.ts_recv_ms, T0);
        match kind {
            Kind::Quote => {
                assert_eq!(frames[0].header.ts_exchange_ms, T1);
                let quote = frame::Quote::decode(frames[0].payload.as_slice()).expect("quote");
                assert_eq!(quote.last_e8, 321_000_000);
            }
            Kind::Tick => {
                assert_eq!(frames[0].header.ts_exchange_ms, T1);
                let tick = frame::Tick::decode(frames[0].payload.as_slice()).expect("tick");
                assert_eq!(tick.price_e8, 321_000_000);
            }
            Kind::Bar => {
                assert_eq!(frames[0].header.ts_exchange_ms, T1);
                let bar = frame::Bar::decode(frames[0].payload.as_slice()).expect("bar");
                assert_eq!(bar.close_e8, 321_000_000);
                assert_eq!(bar.bar_start_ms, T1);
            }
        }
        let retained = reader.retained_frames().expect("retained");
        assert_eq!(retained.len(), 1, "{kind}: retained only new epoch frame");
        assert_eq!(retained[0].header.ts_recv_ms, T1);
        assert_eq!(retained[0].payload, frames[0].payload);
    }

    let table =
        SymbolTable::load(&root.path().join("trade-cn-symbols.json")).expect("symbol table");
    assert_eq!(table.id_of("SSE:560010"), Some(1), "symbol id stable");
}

/// A new-epoch reader still passing an old-epoch cursor (>0) violates the
/// caller contract: it must never be served old-epoch frames; only new-epoch
/// frames with `seq > cursor` are returned (cursor is epoch-scoped).
#[test]
fn new_reader_with_old_epoch_cursor_never_sees_old_frames() {
    let root = TempRoot::new("stale-cursor");
    let config = config_for(root.path());
    let sym = symbol(Market::A, "560010");

    let mut publisher1 = Publisher::new(&config).expect("publisher 1");
    for (ts, price) in [(T0, 3.208), (T0 + 1_000, 3.209)] {
        let result = publisher1.publish_quote(&sym, &input_quote(ts, price), None, ts);
        assert!(result.written, "epoch 1 quote written: {result:?}");
    }
    drop(publisher1);

    let mut publisher2 = Publisher::new(&config).expect("publisher 2");
    for (ts, price) in [(T1, 3.21), (T1 + 1_000, 3.211)] {
        let result = publisher2.publish_quote(&sym, &input_quote(ts, price), None, ts);
        assert!(result.written, "epoch 2 quote written: {result:?}");
    }

    let reader = open_epoch(root.path(), Kind::Quote, 2, 2);

    // cursor=0: full new-epoch window, both seq 1 and 2 from the new epoch.
    match reader
        .read_since(0, StreamKey::SymbolId(1))
        .expect("read_since(0)")
    {
        ReadOutcome::Frames(frames) => {
            assert_eq!(frames.len(), 2, "new epoch window has 2 frames");
            let seqs: Vec<u64> = frames.iter().map(|frame| frame.header.seq).collect();
            assert_eq!(seqs, vec![1, 2], "new epoch seqs");
            for (frame, expected_ts) in frames.iter().zip([T1, T1 + 1_000]) {
                assert_eq!(frame.header.ts_recv_ms, expected_ts);
                assert_ne!(frame.header.ts_recv_ms, T0);
                assert_ne!(frame.header.ts_recv_ms, T0 + 1_000);
            }
            let prices: Vec<i64> = frames
                .iter()
                .map(|frame| {
                    frame::Quote::decode(frame.payload.as_slice())
                        .expect("quote payload")
                        .last_e8
                })
                .collect();
            assert_eq!(prices, vec![321_000_000, 321_100_000], "new epoch payloads");
        }
        other => panic!("expected Frames for epoch 2, got {other:?}"),
    }

    // cursor=1 (old epoch cursor): skips new-epoch seq 1, returns new-epoch seq 2
    // only — never the old-epoch seq 2 frame.
    match reader
        .read_since(1, StreamKey::SymbolId(1))
        .expect("read_since(1)")
    {
        ReadOutcome::Frames(frames) => {
            assert_eq!(frames.len(), 1, "only new-epoch seq 2 survives cursor=1");
            assert_eq!(frames[0].header.seq, 2);
            assert_eq!(frames[0].header.ts_recv_ms, T1 + 1_000);
            let quote = frame::Quote::decode(frames[0].payload.as_slice()).expect("quote");
            assert_eq!(quote.last_e8, 321_100_000, "never the old epoch payload");
        }
        other => panic!("expected new-epoch seq 2 only, got {other:?}"),
    }

    // cursor=2 (old epoch's last seq): no new-epoch frame has seq > 2 → Empty.
    assert!(
        matches!(
            reader
                .read_since(2, StreamKey::SymbolId(1))
                .expect("read_since(2)"),
            ReadOutcome::Empty
        ),
        "cursor beyond new-epoch seq yields no old frames"
    );

    // retained_frames only carries the new epoch frames.
    let retained = reader.retained_frames().expect("retained");
    assert_eq!(retained.len(), 2, "retained has only new epoch frames");
    for frame in &retained {
        assert_eq!(
            frame.header.ts_recv_ms,
            T1 + (frame.header.seq as i64 - 1) * 1_000
        );
        assert_ne!(frame.header.ts_recv_ms, T0);
    }
}
