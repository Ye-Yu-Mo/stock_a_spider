//! M6 SHM 发布集成测试（red）。
//!
//! 覆盖 TODO-M6 T2/T3/T4 验收：单 fetcher 每 cycle 先发统一帧到 tmp SHM 再写 PG；
//! Quote/Tick/Bar 字段/单位/5 档/serial/finalized/seq/fallback；stale/source 错误不发帧；
//! PG 失败不阻塞帧与下一 cycle；finalized=true 不重发；重启 seed/epoch；
//! `[shm] enabled=false` 回滚开关；超长帧 fail-open；legacy retention 默认停用。
//!
//! 接口约定（由 todo green 实现）：
//! - `stock_a_spider::publisher::Publisher::new(&Config) -> Result<Publisher, _>`
//! - `Pipeline::new(chain, db, config, publisher)`，`main` 负责构造 publisher；
//! - `CycleStats` 新增 `frames_quote/frames_tick/frames_bar/shm_errors/db_failed/fallback_symbols`；
//! - `Pipeline::run_retention(&self, now_ms) -> Result<Option<RetentionStats>, PipelineError>`；
//! - `run_cycle(now_ms)` 的帧 `ts_recv_ms == now_ms`；`finalize_day` 帧用当前时钟且先发帧再写 PG。

#![allow(clippy::field_reassign_with_default, clippy::single_match)]

use market_protocol::v1::{Kline, Level as ProtoLevel, Period, Quote, QuoteSnapshot, Symbol, Tick};
use prost::Message as _;
use sqlx::Row as _;
use std::future::Future;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use stock_a_spider::config::{Config, SymbolConfig};
use stock_a_spider::frame::{self, Frame, Kind, StreamKey};
use stock_a_spider::pipeline::{Pipeline, PipelineError};
use stock_a_spider::publisher::Publisher;
use stock_a_spider::shm::{ReadOutcome, ShmError, ShmReader};
use stock_a_spider::source::{FallbackChain, QuoteData, QuoteSource, SourceError};
use stock_a_spider::symbol::symbol;
use stock_a_spider::symbol_table::{SymbolTable, sha256_prefix_be};

mod support;
use support::TestDb;

/// 2026-08-28 09:30:00 +08:00（东八区，分钟/5 分钟对齐）。
const T0: i64 = 1_787_880_600_000;
/// 2026-08-28 00:00:00 +08:00。
const DAY_START: i64 = T0 - 34_200_000;
const MIN_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;

type QuoteDataSequence = Arc<Mutex<Vec<Result<Vec<QuoteData>, SourceError>>>>;

#[derive(Clone)]
struct SequenceSource {
    values: QuoteDataSequence,
}

impl QuoteSource for SequenceSource {
    fn name(&self) -> &'static str {
        "sequence"
    }

    fn fetch_quotes(
        &self,
        _symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn fetch_quote_data(
        &self,
        _symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<QuoteData>, SourceError>> + Send>> {
        let result = self.values.lock().expect("sequence lock").remove(0);
        Box::pin(async move { result })
    }
}

struct FailingSource;

impl QuoteSource for FailingSource {
    fn name(&self) -> &'static str {
        "failing"
    }

    fn fetch_quotes(
        &self,
        _symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
        Box::pin(async { Err(SourceError::Unavailable("source down".into())) })
    }
}

fn chain_for(values: Vec<Result<Vec<QuoteData>, SourceError>>) -> Arc<FallbackChain> {
    Arc::new(FallbackChain::new(vec![Box::new(SequenceSource {
        values: Arc::new(Mutex::new(values)),
    })]))
}

/// 腾讯真实 fixture 数值（tests/fixtures/tencent_560010.gbk 解析结果），锁定单位与 5 档。
fn fixture_quote_data(ts: i64) -> QuoteData {
    let book = |price: f64, volume: f64| ProtoLevel {
        price: Some(price),
        volume: Some(volume),
    };
    QuoteData {
        quote: Quote {
            ts: Some(ts),
            price: Some(3.208),
            open: Some(3.211),
            high: Some(3.245),
            low: Some(3.204),
            pre_close: Some(3.220),
            volume: Some(132_886_000.0),
            amount: Some(428_272_326.0),
            in_vol: Some(69_090_700.0),
            out_vol: Some(63_795_300.0),
        },
        snapshot: Some(QuoteSnapshot {
            ts: Some(ts),
            bids: vec![
                book(3.207, 35_500.0),
                book(3.206, 2_400.0),
                book(3.205, 62_300.0),
                book(3.204, 5_300.0),
                book(3.203, 63_200.0),
            ],
            asks: vec![
                book(3.208, 167_100.0),
                book(3.211, 21_000.0),
                book(3.212, 62_500.0),
                book(3.213, 98_300.0),
                book(3.214, 97_300.0),
            ],
        }),
    }
}

fn simple_quote_data(ts: i64, price: f64, volume: f64, amount: f64) -> QuoteData {
    QuoteData {
        quote: Quote {
            ts: Some(ts),
            price: Some(price),
            open: Some(price),
            high: Some(price),
            low: Some(price),
            pre_close: Some(price),
            volume: Some(volume),
            amount: Some(amount),
            in_vol: Some(0.0),
            out_vol: Some(0.0),
        },
        snapshot: None,
    }
}

fn fresh_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("spider_shm_m6_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn config_for(codes: &[&str], periods: &[&str], root: &Path) -> Config {
    let mut config = Config::default();
    config.watchlist = codes
        .iter()
        .map(|code| SymbolConfig {
            market: "A".into(),
            code: (*code).to_string(),
        })
        .collect();
    config.periods = periods.iter().map(|period| (*period).to_string()).collect();
    config.shm.root = root.to_path_buf();
    config.shm.slot_count = 16;
    config.shm.slot_size = 2048;
    config
}

fn decode_quote(frame: &Frame) -> frame::Quote {
    frame::Quote::decode(frame.payload.as_slice()).expect("decode quote payload")
}

fn decode_tick(frame: &Frame) -> frame::Tick {
    frame::Tick::decode(frame.payload.as_slice()).expect("decode tick payload")
}

fn decode_bar(frame: &Frame) -> frame::Bar {
    frame::Bar::decode(frame.payload.as_slice()).expect("decode bar payload")
}

fn write_count(root: &Path, kind: Kind) -> u64 {
    ShmReader::open(root, kind)
        .expect("open shm reader")
        .header()
        .expect("read shm header")
        .write_count
}

async fn cleanup(test_db: TestDb, root: PathBuf) {
    test_db.cleanup().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn publisher_startup_merges_existing_symbol_table_append_only() {
    let root = fresh_root("symbol_merge");
    std::fs::create_dir_all(&root).expect("create root");
    let symbols_path = root.join("trade-cn-symbols.json");
    std::fs::write(
        &symbols_path,
        r#"{"version":1,"symbols":{"7":"SSE:560010","9":"SZSE:000001"}}"#,
    )
    .expect("seed existing symbol table");
    let config = config_for(&["560010", "000001", "510300"], &["1m"], &root);

    let publisher = Publisher::new(&config).expect("build publisher");
    let table = SymbolTable::load(&symbols_path).expect("load merged symbol table");
    assert_eq!(
        table.id_of("SSE:560010"),
        Some(7),
        "existing id must be reused"
    );
    assert_eq!(
        table.id_of("SZSE:000001"),
        Some(9),
        "existing id must be reused"
    );
    assert_eq!(
        table.id_of("SSE:510300"),
        Some(10),
        "new symbol appends max+1"
    );
    assert_eq!(table.len(), 3);

    let bytes = std::fs::read(&symbols_path).expect("read symbol file");
    let sha = sha256_prefix_be(&bytes);
    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        let reader = ShmReader::open(&root, kind).expect("open ring");
        let header = reader.header().expect("header");
        assert_eq!(header.epoch, 1, "{kind} initial epoch");
        assert_eq!(header.symbols_sha, sha, "{kind} symbols_sha");
        assert_eq!(header.write_count, 0);
    }

    let root_mode = std::fs::metadata(&root)
        .expect("root metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(root_mode, 0o700);
    let symbols_mode = std::fs::metadata(&symbols_path)
        .expect("symbols metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(symbols_mode, 0o600, "symbols file must be private");

    let mut names: Vec<String> = std::fs::read_dir(&root)
        .expect("read root")
        .map(|entry| entry.expect("dir entry").file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "trade-cn-bar.shm",
            "trade-cn-quote.shm",
            "trade-cn-symbols.json",
            "trade-cn-tick.shm"
        ],
        "atomic symbol save must not leave temp files"
    );

    drop(publisher);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn publisher_startup_rejects_symbol_table_overflow() {
    let root = fresh_root("symbol_overflow");
    std::fs::create_dir_all(&root).expect("create root");
    std::fs::write(
        root.join("trade-cn-symbols.json"),
        r#"{"version":1,"symbols":{"65535":"SSE:510300"}}"#,
    )
    .expect("seed full symbol table");
    let config = config_for(&["560010"], &["1m"], &root);

    match Publisher::new(&config) {
        Ok(_) => panic!("symbol id u16 overflow must reject startup"),
        Err(_) => {}
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn cycle_publishes_quote_tick_bar_with_contract_fields_then_persists_pg() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("contract_fields");
    let config = config_for(&["560010"], &["1m"], &root);
    let chain = chain_for(vec![Ok(vec![fixture_quote_data(T0)])]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let stats = pipeline.run_cycle(T0).await.expect("cycle");
    assert_eq!(stats.stale, 0);
    assert_eq!(stats.quotes, 1);
    assert_eq!(stats.ticks, 1);
    assert_eq!(stats.frames_quote, 1);
    assert_eq!(stats.frames_tick, 1);
    assert_eq!(stats.frames_bar, 1);
    assert_eq!(stats.shm_errors, 0);
    assert_eq!(stats.db_failed, 0);
    assert_eq!(stats.fallback_symbols, 0);

    // 根目录 0700；符号表 append-only 写入 id=1；三个环 header 写入 symbols_sha。
    let root_mode = std::fs::metadata(&root)
        .expect("shm root exists")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(root_mode, 0o700);
    let symbols_path = root.join("trade-cn-symbols.json");
    let symbol_bytes = std::fs::read(&symbols_path).expect("symbol table written");
    let table = SymbolTable::load(&symbols_path).expect("load symbol table");
    assert_eq!(table.id_of("SSE:560010"), Some(1));
    let symbols_sha = sha256_prefix_be(&symbol_bytes);

    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        let reader = ShmReader::open(&root, kind).expect("open ring");
        let header = reader.header().expect("header");
        assert_eq!(header.kind, kind);
        assert_eq!(header.epoch, 1);
        assert_eq!(header.symbols_sha, symbols_sha);
        assert_eq!(header.write_count, 1);
    }

    // Quote 帧（kind=6）：字段/单位/5 档/market/flags/in+out==total。
    let quote_reader = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    let quote_frame = quote_reader
        .latest(1)
        .expect("latest quote")
        .expect("quote frame present");
    let header = quote_frame.header;
    assert_eq!(header.kind, Kind::Quote);
    assert_eq!(header.seq, 1);
    assert_eq!(header.ts_exchange_ms, T0);
    assert_eq!(header.ts_recv_ms, T0);
    assert_eq!(header.symbol_id, 1);
    assert_ne!(header.flags & frame::flags::SNAPSHOT, 0);
    let quote = decode_quote(&quote_frame);
    assert_eq!(quote.symbol, "SSE:560010");
    assert_eq!(quote.last_e8, 320_800_000);
    assert_eq!(quote.open_e8, 321_100_000);
    assert_eq!(quote.high_e8, 324_500_000);
    assert_eq!(quote.low_e8, 320_400_000);
    assert_eq!(quote.bid_e8, 320_700_000);
    assert_eq!(quote.ask_e8, 320_800_000);
    assert_eq!(quote.bid_qty, 35_500);
    assert_eq!(quote.ask_qty, 167_100);
    assert_eq!(quote.total_vol, 132_886_000);
    assert_eq!(quote.total_amount_e8, 42_827_232_600_000_000);
    assert_eq!(quote.prev_close_e8, 322_000_000);
    assert_eq!(quote.market, 3);
    assert_eq!(quote.flags, 0);
    assert_eq!(quote.in_vol, 69_090_700);
    assert_eq!(quote.out_vol, 63_795_300);
    assert_eq!(quote.in_vol + quote.out_vol, quote.total_vol);
    assert_eq!(quote.bids.len(), 5);
    assert_eq!(quote.asks.len(), 5);
    assert_eq!(
        quote.bids[0],
        frame::Level {
            price_e8: 320_700_000,
            volume: 35_500
        }
    );
    assert_eq!(
        quote.bids[4],
        frame::Level {
            price_e8: 320_300_000,
            volume: 63_200
        }
    );
    assert_eq!(
        quote.asks[0],
        frame::Level {
            price_e8: 320_800_000,
            volume: 167_100
        }
    );
    assert_eq!(
        quote.asks[4],
        frame::Level {
            price_e8: 321_400_000,
            volume: 97_300
        }
    );

    // Tick 帧（kind=7）：首样本增量 0、side=0、serial=1、trade_ts_ms=quote.ts。
    let tick_reader = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    let tick_frame = tick_reader
        .latest(1)
        .expect("latest tick")
        .expect("tick frame present");
    assert_eq!(tick_frame.header.kind, Kind::Tick);
    assert_eq!(tick_frame.header.seq, 1);
    assert_eq!(tick_frame.header.ts_exchange_ms, T0);
    assert_eq!(tick_frame.header.ts_recv_ms, T0);
    assert_eq!(tick_frame.header.symbol_id, 1);
    let tick = decode_tick(&tick_frame);
    assert_eq!(tick.symbol, "SSE:560010");
    assert_eq!(tick.price_e8, 320_800_000);
    assert_eq!(tick.volume, 0);
    assert_eq!(tick.side, 0);
    assert_eq!(tick.trade_ts_ms, T0);
    assert_eq!(tick.serial, 1);

    // Bar 帧（kind=8）：active 1m，finalized=false，period=1。
    let bar_reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let bar_frames = bar_reader.retained_frames().expect("bar frames");
    assert_eq!(bar_frames.len(), 1);
    let bar_frame = &bar_frames[0];
    assert_eq!(bar_frame.header.kind, Kind::Bar);
    assert_eq!(bar_frame.header.seq, 1);
    assert_eq!(bar_frame.header.ts_exchange_ms, T0);
    assert_eq!(bar_frame.header.ts_recv_ms, T0);
    assert_eq!(bar_frame.header.symbol_id, 1);
    let bar = decode_bar(bar_frame);
    assert_eq!(bar.symbol, "SSE:560010");
    assert_eq!(bar.open_e8, 320_800_000);
    assert_eq!(bar.high_e8, 320_800_000);
    assert_eq!(bar.low_e8, 320_800_000);
    assert_eq!(bar.close_e8, 320_800_000);
    assert_eq!(bar.volume, 0);
    assert_eq!(bar.total_amount_e8, 0);
    assert_eq!(bar.period, 1);
    assert_eq!(bar.bar_start_ms, T0);
    assert_eq!(bar.bar_close_ms, T0 + MIN_MS);
    assert!(!bar.finalized);
    assert_eq!(bar.prev_close_e8, 0);
    assert_eq!(bar.trades, 0);

    // PG 行与帧一致（ticks/quotes/klines）。
    let tick_row = sqlx::query(
        "SELECT serial, price, volume FROM ticks WHERE market = 'A' AND code = '560010'",
    )
    .fetch_one(db.pool())
    .await
    .expect("tick row");
    assert_eq!(tick_row.get::<i64, _>("serial"), 1);
    assert_eq!(tick_row.get::<f64, _>("price"), 3.208);
    assert_eq!(tick_row.get::<f64, _>("volume"), 0.0);

    let quote_row = sqlx::query(
        "SELECT ts, price, open, high, low, pre_close, volume, amount, in_vol, out_vol \
         FROM quotes WHERE market = 'A' AND code = '560010'",
    )
    .fetch_one(db.pool())
    .await
    .expect("quote row");
    assert_eq!(quote_row.get::<i64, _>("ts"), T0);
    assert_eq!(quote_row.get::<f64, _>("price"), 3.208);
    assert_eq!(quote_row.get::<f64, _>("open"), 3.211);
    assert_eq!(quote_row.get::<f64, _>("high"), 3.245);
    assert_eq!(quote_row.get::<f64, _>("low"), 3.204);
    assert_eq!(quote_row.get::<f64, _>("pre_close"), 3.220);
    assert_eq!(quote_row.get::<f64, _>("volume"), 132_886_000.0);
    assert_eq!(quote_row.get::<f64, _>("amount"), 428_272_326.0);
    assert_eq!(quote_row.get::<f64, _>("in_vol"), 69_090_700.0);
    assert_eq!(quote_row.get::<f64, _>("out_vol"), 63_795_300.0);

    let kline_row = sqlx::query(
        "SELECT ts, open, high, low, close, volume, amount FROM klines \
         WHERE market = 'A' AND code = '560010' AND period = '1m'",
    )
    .fetch_one(db.pool())
    .await
    .expect("kline row");
    assert_eq!(kline_row.get::<i64, _>("ts"), T0);
    assert_eq!(kline_row.get::<f64, _>("open"), 3.208);
    assert_eq!(kline_row.get::<f64, _>("close"), 3.208);
    assert_eq!(kline_row.get::<f64, _>("volume"), 0.0);
    assert_eq!(kline_row.get::<f64, _>("amount"), 0.0);

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn cycles_advance_seq_serial_volume_and_emit_finalized_bar_once() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("multi_cycle");
    let config = config_for(&["560010"], &["1m"], &root);
    let chain = chain_for(vec![
        Ok(vec![simple_quote_data(
            T0,
            3.208,
            132_886_000.0,
            428_272_326.0,
        )]),
        Ok(vec![simple_quote_data(
            T0 + 1_000,
            3.21,
            132_936_000.0,
            428_433_026.0,
        )]),
        Ok(vec![simple_quote_data(
            T0 + MIN_MS,
            3.22,
            133_000_000.0,
            428_640_000.0,
        )]),
        Ok(vec![simple_quote_data(
            T0 + MIN_MS + 1_000,
            3.23,
            133_010_000.0,
            428_730_000.0,
        )]),
    ]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let c1 = pipeline.run_cycle(T0).await.expect("cycle 1");
    assert_eq!(c1.frames_bar, 1);
    let c2 = pipeline.run_cycle(T0 + 1_000).await.expect("cycle 2");
    assert_eq!(c2.frames_quote, 1);
    assert_eq!(c2.frames_tick, 1);
    assert_eq!(c2.frames_bar, 1);
    let c3 = pipeline.run_cycle(T0 + MIN_MS).await.expect("cycle 3");
    // 09:30 finalized=true + 09:31 active finalized=false。
    assert_eq!(c3.frames_bar, 2);
    let c4 = pipeline
        .run_cycle(T0 + MIN_MS + 1_000)
        .await
        .expect("cycle 4");
    assert_eq!(c4.frames_quote, 1);
    assert_eq!(c4.frames_tick, 1);
    // 同一 09:31 bar 继续更新：只发 active 帧，不重发 09:30 finalized。
    assert_eq!(c4.frames_bar, 1);

    // Quote seq 1..4；Tick seq 1..4 + serial 1..4 + 增量；Bar seq 1..5。
    let quote_reader = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    let quotes = quote_reader.retained_frames().expect("quote frames");
    assert_eq!(
        quotes.iter().map(|f| f.header.seq).collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
    let latest_quote = quotes.last().expect("latest quote");
    assert_eq!(latest_quote.header.ts_exchange_ms, T0 + MIN_MS + 1_000);
    assert_eq!(latest_quote.header.ts_recv_ms, T0 + MIN_MS + 1_000);
    assert_eq!(decode_quote(latest_quote).last_e8, 323_000_000);

    let tick_reader = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    let ticks = tick_reader.retained_frames().expect("tick frames");
    assert_eq!(
        ticks.iter().map(|f| f.header.seq).collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
    let tick_payloads: Vec<frame::Tick> = ticks.iter().map(decode_tick).collect();
    assert_eq!(
        tick_payloads.iter().map(|t| t.serial).collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
    assert_eq!(
        tick_payloads.iter().map(|t| t.volume).collect::<Vec<_>>(),
        vec![0, 50_000, 64_000, 10_000]
    );
    assert_eq!(tick_payloads[1].price_e8, 321_000_000);
    assert_eq!(tick_payloads[1].trade_ts_ms, T0 + 1_000);
    assert_eq!(tick_payloads[2].trade_ts_ms, T0 + MIN_MS);
    assert_eq!(tick_payloads[3].price_e8, 323_000_000);
    assert_eq!(tick_payloads[3].trade_ts_ms, T0 + MIN_MS + 1_000);

    let bar_reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let bar_frames = bar_reader.retained_frames().expect("bar frames");
    assert_eq!(
        bar_frames.iter().map(|f| f.header.seq).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
    let bars: Vec<frame::Bar> = bar_frames.iter().map(decode_bar).collect();
    // seq1/2：09:30 进行中更新。
    assert!(!bars[0].finalized);
    assert_eq!(bars[0].bar_start_ms, T0);
    assert_eq!(bars[0].close_e8, 320_800_000);
    assert!(!bars[1].finalized);
    assert_eq!(bars[1].bar_start_ms, T0);
    assert_eq!(bars[1].high_e8, 321_000_000);
    assert_eq!(bars[1].close_e8, 321_000_000);
    assert_eq!(bars[1].volume, 50_000);
    assert_eq!(bars[1].total_amount_e8, 16_070_000_000_000);
    assert_eq!(bars[1].period, 1);
    assert_eq!(bars[1].bar_close_ms, T0 + MIN_MS);
    // seq3：09:30 finalized=true，只发一次；seq4/5：09:31 active 更新。
    assert!(bars[2].finalized);
    assert_eq!(bars[2].bar_start_ms, T0);
    assert_eq!(bars[2].bar_close_ms, T0 + MIN_MS);
    assert_eq!(bars[2].open_e8, 320_800_000);
    assert_eq!(bars[2].high_e8, 321_000_000);
    assert_eq!(bars[2].low_e8, 320_800_000);
    assert_eq!(bars[2].close_e8, 321_000_000);
    assert_eq!(bars[2].volume, 50_000);
    assert_eq!(bars[2].total_amount_e8, 16_070_000_000_000);
    assert_eq!(bar_frames[2].header.ts_exchange_ms, T0);
    assert_eq!(bar_frames[2].header.ts_recv_ms, T0 + MIN_MS);
    assert!(!bars[3].finalized);
    assert_eq!(bars[3].bar_start_ms, T0 + MIN_MS);
    assert_eq!(bars[3].bar_close_ms, T0 + 2 * MIN_MS);
    assert_eq!(bars[3].open_e8, 322_000_000);
    assert_eq!(bars[3].volume, 0);
    assert_eq!(bars[3].total_amount_e8, 0);
    assert!(!bars[4].finalized);
    assert_eq!(bars[4].bar_start_ms, T0 + MIN_MS);
    assert_eq!(bars[4].close_e8, 323_000_000);
    assert_eq!(bars[4].volume, 10_000);
    let finalized_bars: Vec<&frame::Bar> = bars.iter().filter(|bar| bar.finalized).collect();
    assert_eq!(
        finalized_bars.len(),
        1,
        "finalized=true bar must not be re-sent on later cycles"
    );
    assert_eq!(finalized_bars[0].bar_start_ms, T0);

    // read_since + SeqTracker 语义：从 0 开始无 gap 取回全部帧。
    for (kind, expected) in [
        (Kind::Quote, vec![1u64, 2, 3, 4]),
        (Kind::Tick, vec![1u64, 2, 3, 4]),
        (Kind::Bar, vec![1u64, 2, 3, 4, 5]),
    ] {
        let reader = ShmReader::open(&root, kind).expect("open ring");
        match reader
            .read_since(0, StreamKey::SymbolId(1))
            .expect("read_since")
        {
            ReadOutcome::Frames(frames) => {
                assert_eq!(
                    frames.iter().map(|f| f.header.seq).collect::<Vec<_>>(),
                    expected
                );
            }
            other => panic!("expected Frames for {kind}, got {other:?}"),
        }
    }

    // PG：ticks serial/volume 单调累计差分；klines 两个 bar（09:30 已收、09:31 进行中）。
    let tick_rows = sqlx::query(
        "SELECT serial, price, volume FROM ticks WHERE market = 'A' AND code = '560010' ORDER BY serial",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    let got: Vec<(i64, f64, f64)> = tick_rows
        .iter()
        .map(|row| (row.get("serial"), row.get("price"), row.get("volume")))
        .collect();
    assert_eq!(
        got,
        vec![
            (1, 3.208, 0.0),
            (2, 3.21, 50_000.0),
            (3, 3.22, 64_000.0),
            (4, 3.23, 10_000.0)
        ]
    );

    let kline_rows = sqlx::query(
        "SELECT ts, open, high, low, close, volume, amount FROM klines \
         WHERE market = 'A' AND code = '560010' AND period = '1m' ORDER BY ts",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(kline_rows.len(), 2);
    assert_eq!(kline_rows[0].get::<i64, _>("ts"), T0);
    assert_eq!(kline_rows[0].get::<f64, _>("close"), 3.21);
    assert_eq!(kline_rows[0].get::<f64, _>("volume"), 50_000.0);
    assert_eq!(kline_rows[1].get::<i64, _>("ts"), T0 + MIN_MS);
    assert_eq!(kline_rows[1].get::<f64, _>("close"), 3.23);
    assert_eq!(kline_rows[1].get::<f64, _>("volume"), 10_000.0);

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn multi_symbol_multi_period_markets_and_missing_book() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("multi_symbol_period");
    let config = config_for(&["560010", "000001"], &["1m", "5m", "1d"], &root);
    let chain = chain_for(vec![Ok(vec![
        simple_quote_data(T0, 3.208, 1_000.0, 3_208.0),
        simple_quote_data(T0, 10.5, 2_000.0, 21_000.0),
    ])]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let stats = pipeline.run_cycle(T0).await.expect("cycle");
    assert_eq!(stats.frames_quote, 2);
    assert_eq!(stats.frames_tick, 2);
    assert_eq!(stats.frames_bar, 6);

    let table = SymbolTable::load(&root.join("trade-cn-symbols.json")).expect("symbol table");
    assert_eq!(table.id_of("SSE:560010"), Some(1));
    assert_eq!(table.id_of("SZSE:000001"), Some(2));

    // Quote 帧：market 3=SSE / 4=SZSE；无盘口 → bid/ask=0 且 bids/asks 为空。
    let quote_reader = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    let quote_frames = quote_reader.retained_frames().expect("quote frames");
    assert_eq!(quote_frames.len(), 2);
    for frame_item in &quote_frames {
        let quote = decode_quote(frame_item);
        if quote.symbol == "SSE:560010" {
            assert_eq!(frame_item.header.symbol_id, 1);
            assert_eq!(quote.market, 3);
            assert_eq!(quote.last_e8, 320_800_000);
        } else {
            assert_eq!(quote.symbol, "SZSE:000001");
            assert_eq!(frame_item.header.symbol_id, 2);
            assert_eq!(quote.market, 4);
            assert_eq!(quote.last_e8, 1_050_000_000);
        }
        assert_eq!(frame_item.header.seq, 1);
        assert_eq!(quote.bid_e8, 0);
        assert_eq!(quote.ask_e8, 0);
        assert_eq!(quote.bid_qty, 0);
        assert_eq!(quote.ask_qty, 0);
        assert!(quote.bids.is_empty());
        assert!(quote.asks.is_empty());
        assert_eq!(quote.flags, 0);
    }

    // Tick 帧：每标的独立 seq 流从 1 起，symbol_id/symbol/price 正确，首样本增量 0。
    let tick_reader = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    let tick_frames = tick_reader.retained_frames().expect("tick frames");
    assert_eq!(tick_frames.len(), 2);
    for frame_item in &tick_frames {
        let tick = decode_tick(frame_item);
        assert_eq!(frame_item.header.kind, Kind::Tick);
        assert_eq!(frame_item.header.seq, 1);
        assert_eq!(frame_item.header.ts_exchange_ms, T0);
        assert_eq!(frame_item.header.ts_recv_ms, T0);
        assert_eq!(tick.side, 0);
        assert_eq!(tick.serial, 1);
        assert_eq!(tick.volume, 0);
        assert_eq!(tick.trade_ts_ms, T0);
        if tick.symbol == "SSE:560010" {
            assert_eq!(frame_item.header.symbol_id, 1);
            assert_eq!(tick.price_e8, 320_800_000);
        } else {
            assert_eq!(tick.symbol, "SZSE:000001");
            assert_eq!(frame_item.header.symbol_id, 2);
            assert_eq!(tick.price_e8, 1_050_000_000);
        }
    }

    // Bar 帧：period 映射 1/2/6；2 标的 × 3 周期 = 6 帧；每标的 bar 流 seq 1..3。
    let bar_reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    assert_eq!(bar_reader.header().expect("bar header").write_count, 6);
    let bar_frames = bar_reader.retained_frames().expect("bar frames");
    assert_eq!(bar_frames.len(), 6);
    for (symbol_name, expected_id, expected_price_e8) in [
        ("SSE:560010", 1u16, 320_800_000i64),
        ("SZSE:000001", 2u16, 1_050_000_000i64),
    ] {
        let mut seqs = Vec::new();
        let mut periods_seen = Vec::new();
        for frame_item in &bar_frames {
            let bar = decode_bar(frame_item);
            if bar.symbol != symbol_name {
                continue;
            }
            assert_eq!(frame_item.header.symbol_id, expected_id);
            assert_eq!(frame_item.header.ts_exchange_ms, bar.bar_start_ms);
            assert_eq!(frame_item.header.ts_recv_ms, T0);
            assert_eq!(bar.open_e8, expected_price_e8);
            assert_eq!(bar.high_e8, expected_price_e8);
            assert_eq!(bar.low_e8, expected_price_e8);
            assert_eq!(bar.close_e8, expected_price_e8);
            assert_eq!(bar.volume, 0);
            assert_eq!(bar.total_amount_e8, 0);
            assert!(!bar.finalized);
            assert_eq!(bar.prev_close_e8, 0);
            assert_eq!(bar.trades, 0);
            seqs.push(frame_item.header.seq);
            periods_seen.push(bar.period);
            match bar.period {
                1 => {
                    assert_eq!(bar.bar_start_ms, T0);
                    assert_eq!(bar.bar_close_ms, T0 + MIN_MS);
                }
                2 => {
                    assert_eq!(bar.bar_start_ms, T0);
                    assert_eq!(bar.bar_close_ms, T0 + 5 * MIN_MS);
                }
                6 => {
                    assert_eq!(bar.bar_start_ms, DAY_START);
                    assert_eq!(bar.bar_close_ms, DAY_START + DAY_MS);
                }
                other => panic!("unexpected period {other}"),
            }
        }
        seqs.sort_unstable();
        periods_seen.sort_unstable();
        assert_eq!(seqs, vec![1, 2, 3]);
        assert_eq!(periods_seen, vec![1, 2, 6]);
    }

    let kline_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kline_count, 6);

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn fallback_symbol_uses_symbol_id_zero_and_topic_stream_key() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("fallback");

    // Publisher 启动时只看到 560010；Pipeline 运行期 watchlist 多出 000001（模拟表尚未更新）。
    let publisher_config = config_for(&["560010"], &["1m"], &root);
    let pipeline_config = config_for(&["560010", "000001"], &["1m"], &root);
    let chain = chain_for(vec![Ok(vec![
        simple_quote_data(T0, 3.208, 1_000.0, 3_208.0),
        simple_quote_data(T0, 10.5, 2_000.0, 21_000.0),
    ])]);
    let publisher = Publisher::new(&publisher_config).expect("build publisher");
    let mut pipeline =
        Pipeline::new(chain, db.clone(), pipeline_config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let stats = pipeline.run_cycle(T0).await.expect("cycle");
    assert_eq!(stats.frames_quote, 2);
    assert_eq!(stats.frames_tick, 2);
    assert_eq!(stats.frames_bar, 2);
    assert!(
        stats.fallback_symbols >= 1,
        "expected fallback count, got {}",
        stats.fallback_symbols
    );
    assert_eq!(stats.shm_errors, 0);

    // fallback 不分配 0，也不在运行期改写符号表（重启启动时才 append）。
    let table = SymbolTable::load(&root.join("trade-cn-symbols.json")).expect("symbol table");
    assert_eq!(table.id_of("SSE:560010"), Some(1));
    assert_eq!(table.id_of("SZSE:000001"), None);

    // Quote：interned 帧 id=1；fallback 帧 id=0 + canonical payload，Topic 流从 1 起。
    let quote_reader = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    let interned = quote_reader
        .latest_by_symbol("SSE:560010")
        .expect("latest SSE")
        .expect("SSE quote frame");
    assert_eq!(interned.header.symbol_id, 1);
    assert_eq!(interned.header.seq, 1);
    let fallback = quote_reader
        .latest_by_symbol("SZSE:000001")
        .expect("latest SZSE")
        .expect("fallback quote frame");
    assert_eq!(fallback.header.symbol_id, 0);
    assert_eq!(fallback.header.seq, 1);
    let fallback_payload = decode_quote(&fallback);
    assert_eq!(fallback_payload.symbol, "SZSE:000001");
    assert_eq!(fallback_payload.market, 4);

    let topic = StreamKey::Topic("quote/SZSE:000001".into());
    match quote_reader.read_since(0, topic).expect("read_since topic") {
        ReadOutcome::Frames(frames) => {
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].header.symbol_id, 0);
            assert_eq!(frames[0].header.seq, 1);
        }
        other => panic!("expected fallback topic frames, got {other:?}"),
    }

    // Tick / Bar fallback 帧同样 symbol_id=0 且各自流 seq=1。
    let tick_reader = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    let tick_frame = tick_reader
        .latest_by_symbol("SZSE:000001")
        .expect("latest tick")
        .expect("fallback tick frame");
    assert_eq!(tick_frame.header.symbol_id, 0);
    assert_eq!(tick_frame.header.seq, 1);
    assert_eq!(decode_tick(&tick_frame).symbol, "SZSE:000001");

    let bar_reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let bar_frame = bar_reader
        .latest_by_symbol("SZSE:000001")
        .expect("latest bar")
        .expect("fallback bar frame");
    assert_eq!(bar_frame.header.symbol_id, 0);
    assert_eq!(bar_frame.header.seq, 1);
    assert_eq!(decode_bar(&bar_frame).symbol, "SZSE:000001");

    // PG 两标的都写入。
    let tick_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let kline_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((tick_count, kline_count), (2, 2));

    drop(pipeline);

    // 重启：新标的 append 到符号表（复用既有 id，新 id=max+1），三环 epoch+1 并更新 symbols_sha。
    let restart_config = config_for(&["560010", "000001"], &["1m"], &root);
    let restart_publisher = Publisher::new(&restart_config).expect("restart publisher");
    let symbols_path = root.join("trade-cn-symbols.json");
    let table = SymbolTable::load(&symbols_path).expect("reloaded symbol table");
    assert_eq!(table.id_of("SSE:560010"), Some(1));
    assert_eq!(table.id_of("SZSE:000001"), Some(2));
    let symbols_bytes = std::fs::read(&symbols_path).expect("read updated symbols");
    let symbols_sha = sha256_prefix_be(&symbols_bytes);
    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        let reader = ShmReader::open(&root, kind).expect("open ring after restart");
        let header = reader.header().expect("header after restart");
        assert_eq!(header.epoch, 2, "{kind} epoch after restart");
        assert_eq!(header.symbols_sha, symbols_sha, "{kind} symbols_sha");
    }

    drop(restart_publisher);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn stale_and_source_error_do_not_publish_frames() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("stale_source_error");

    // 1) source 错误：run_cycle 返回 Err，本轮无帧无 PG。
    let failing = Arc::new(FallbackChain::new(vec![Box::new(FailingSource)]));
    let config = config_for(&["560010"], &["1m"], &root);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(failing, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");
    let err = pipeline.run_cycle(T0).await.expect_err("source failure");
    assert!(matches!(err, PipelineError::Source(_)), "got {err:?}");
    assert_eq!(write_count(&root, Kind::Quote), 0);
    assert_eq!(write_count(&root, Kind::Tick), 0);
    assert_eq!(write_count(&root, Kind::Bar), 0);

    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes), (0, 0));
    drop(pipeline);
    let _ = std::fs::remove_dir_all(&root);

    // 2) stale quote（上一交易日）：整条跳过，无帧无 PG。
    let root = fresh_root("stale_only");
    let prev_ts = DAY_START - DAY_MS + 36_000_000;
    let chain = chain_for(vec![Ok(vec![simple_quote_data(
        prev_ts, 3.20, 999.0, 3_196.0,
    )])]);
    let config = config_for(&["560010"], &["1m"], &root);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");
    let stats = pipeline.run_cycle(T0).await.expect("stale cycle");
    assert_eq!(stats.stale, 1);
    assert_eq!(stats.quotes, 0);
    assert_eq!(stats.frames_quote, 0);
    assert_eq!(stats.frames_tick, 0);
    assert_eq!(stats.frames_bar, 0);
    assert_eq!(write_count(&root, Kind::Quote), 0);
    assert_eq!(write_count(&root, Kind::Tick), 0);
    assert_eq!(write_count(&root, Kind::Bar), 0);
    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes), (0, 0));

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn pg_failure_does_not_block_frames_or_next_cycle() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("pg_failure");
    let config = config_for(&["560010"], &["1m"], &root);
    let chain = chain_for(vec![
        Ok(vec![simple_quote_data(
            T0,
            3.208,
            132_886_000.0,
            428_272_326.0,
        )]),
        Ok(vec![simple_quote_data(
            T0 + 1_000,
            3.21,
            132_936_000.0,
            428_433_026.0,
        )]),
    ]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    sqlx::query("ALTER TABLE quotes ADD CONSTRAINT shm_test_pg_fail CHECK (price < 0)")
        .execute(db.pool())
        .await
        .expect("add failure constraint");

    let first = pipeline
        .run_cycle(T0)
        .await
        .expect("PG failure is fail-open");
    assert_eq!(first.db_failed, 1);
    assert_eq!(first.frames_quote, 1);
    assert_eq!(first.frames_tick, 1);
    assert_eq!(first.frames_bar, 1);
    assert_eq!(first.shm_errors, 0);

    // 帧已先写入 SHM。
    assert_eq!(write_count(&root, Kind::Quote), 1);
    assert_eq!(write_count(&root, Kind::Tick), 1);
    assert_eq!(write_count(&root, Kind::Bar), 1);
    let tick_reader = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    let first_tick = tick_reader
        .latest(1)
        .expect("latest tick")
        .expect("tick frame");
    let first_tick_payload = decode_tick(&first_tick);
    assert_eq!(first_tick.header.seq, 1);
    assert_eq!(first_tick_payload.serial, 1);
    assert_eq!(first_tick_payload.volume, 0);

    // PG 事务回滚：无行（不补造、无半写）。
    for table in ["ticks", "quotes", "klines"] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(count, 0, "{table} should be empty after failed transaction");
    }

    sqlx::query("ALTER TABLE quotes DROP CONSTRAINT shm_test_pg_fail")
        .execute(db.pool())
        .await
        .expect("remove failure constraint");

    let second = pipeline.run_cycle(T0 + 1_000).await.expect("next cycle");
    assert_eq!(second.db_failed, 0);
    assert_eq!(second.frames_quote, 1);
    assert_eq!(second.frames_tick, 1);
    assert_eq!(second.frames_bar, 1);

    // serial/volume 状态在帧发布后已前进：下一 cycle serial=2、增量=50_000，不回退不重复。
    let quote_reader = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    let quote_frames = quote_reader.retained_frames().expect("quote frames");
    assert_eq!(
        quote_frames
            .iter()
            .map(|f| f.header.seq)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    let tick_frames = tick_reader.retained_frames().expect("tick frames");
    assert_eq!(
        tick_frames.iter().map(|f| f.header.seq).collect::<Vec<_>>(),
        vec![1, 2]
    );
    let ticks: Vec<frame::Tick> = tick_frames.iter().map(decode_tick).collect();
    assert_eq!(ticks[1].serial, 2);
    assert_eq!(ticks[1].volume, 50_000);
    assert_eq!(ticks[1].price_e8, 321_000_000);

    let bar_reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let bar_frames = bar_reader.retained_frames().expect("bar frames");
    assert_eq!(
        bar_frames.iter().map(|f| f.header.seq).collect::<Vec<_>>(),
        vec![1, 2]
    );
    let bars: Vec<frame::Bar> = bar_frames.iter().map(decode_bar).collect();
    assert_eq!(bars[1].volume, 50_000);
    assert_eq!(bars[1].close_e8, 321_000_000);
    assert!(!bars[1].finalized);

    // 下一 cycle 正常写 PG：只写入本轮（serial=2），不补造失败轮缺少的 serial=1。
    let tick_serials: Vec<i64> = sqlx::query_scalar("SELECT serial FROM ticks ORDER BY serial")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(tick_serials, vec![2]);
    let quote_ts: i64 =
        sqlx::query_scalar("SELECT ts FROM quotes WHERE market = 'A' AND code = '560010'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(quote_ts, T0 + 1_000);
    let kline_volume: f64 = sqlx::query_scalar(
        "SELECT volume FROM klines WHERE market = 'A' AND code = '560010' AND period = '1m' AND ts = $1",
    )
    .bind(T0)
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(kline_volume, 50_000.0);

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn pg_failure_for_one_symbol_does_not_block_other_symbol_or_next_cycle() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("pg_failure_one_symbol");
    let config = config_for(&["560010", "000001"], &["1m"], &root);
    let chain = chain_for(vec![
        Ok(vec![
            simple_quote_data(T0, 3.208, 132_886_000.0, 428_272_326.0),
            simple_quote_data(T0, 10.5, 2_000.0, 21_000.0),
        ]),
        Ok(vec![
            simple_quote_data(T0 + 1_000, 3.21, 132_936_000.0, 428_433_026.0),
            simple_quote_data(T0 + 1_000, 10.6, 2_100.0, 22_260.0),
        ]),
    ]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    // 只让 SZSE:000001 的 quotes upsert 失败；SSE:560010 保持可写。
    sqlx::query(
        "ALTER TABLE quotes ADD CONSTRAINT shm_test_pg_fail_one \
         CHECK (code <> '000001' OR price < 0)",
    )
    .execute(db.pool())
    .await
    .expect("add per-symbol failure constraint");

    let first = pipeline
        .run_cycle(T0)
        .await
        .expect("one symbol PG failure must not fail the cycle");
    assert_eq!(first.frames_quote, 2);
    assert_eq!(first.frames_tick, 2);
    assert_eq!(first.frames_bar, 2);
    assert_eq!(first.db_failed, 1);
    assert_eq!(first.shm_errors, 0);

    // 两标的帧都已发布，不因另一标的 PG 失败而丢失。
    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        assert_eq!(write_count(&root, kind), 2, "{kind} frames published");
    }
    let quote_reader = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    let mut published_symbols: Vec<String> = quote_reader
        .retained_frames()
        .expect("quote frames")
        .iter()
        .map(|frame_item| decode_quote(frame_item).symbol)
        .collect();
    published_symbols.sort();
    assert_eq!(
        published_symbols,
        vec!["SSE:560010".to_string(), "SZSE:000001".to_string()]
    );

    // 同一 cycle 内其它标的正常落库；失败标的事务回滚无缺行/半写。
    let tick_codes: Vec<String> = sqlx::query_scalar("SELECT code FROM ticks ORDER BY code")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(tick_codes, vec!["560010"]);
    let quote_codes: Vec<String> = sqlx::query_scalar("SELECT code FROM quotes ORDER BY code")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(quote_codes, vec!["560010"]);
    let kline_codes: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT code FROM klines ORDER BY code")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(kline_codes, vec!["560010"]);

    sqlx::query("ALTER TABLE quotes DROP CONSTRAINT shm_test_pg_fail_one")
        .execute(db.pool())
        .await
        .expect("remove failure constraint");

    let second = pipeline.run_cycle(T0 + 1_000).await.expect("next cycle");
    assert_eq!(second.frames_quote, 2);
    assert_eq!(second.frames_tick, 2);
    assert_eq!(second.frames_bar, 2);
    assert_eq!(second.db_failed, 0);

    // 失败标的在帧发布后内存状态已前进：下一 cycle 流 seq/serial 连续，不回退不重复。
    let tick_reader = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    let tick_frames = tick_reader.retained_frames().expect("tick frames");
    assert_eq!(tick_frames.len(), 4);
    let sz_ticks: Vec<(u64, i64, i64)> = tick_frames
        .iter()
        .filter_map(|frame_item| {
            let tick = decode_tick(frame_item);
            (tick.symbol == "SZSE:000001").then_some((
                frame_item.header.seq,
                tick.serial,
                tick.volume,
            ))
        })
        .collect();
    assert_eq!(sz_ticks, vec![(1, 1, 0), (2, 2, 100)]);

    // 下一 cycle 正常写 PG：SSE:560010 两轮齐全；SZSE:000001 只写本轮（serial=2），不补造上一轮。
    let tick_rows = sqlx::query("SELECT code, serial FROM ticks ORDER BY code, serial")
        .fetch_all(db.pool())
        .await
        .unwrap();
    let got_ticks: Vec<(String, i64)> = tick_rows
        .iter()
        .map(|row| (row.get("code"), row.get("serial")))
        .collect();
    assert_eq!(
        got_ticks,
        vec![
            ("000001".to_string(), 2),
            ("560010".to_string(), 1),
            ("560010".to_string(), 2)
        ]
    );
    let quote_codes: Vec<String> = sqlx::query_scalar("SELECT code FROM quotes ORDER BY code")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(
        quote_codes,
        vec!["000001".to_string(), "560010".to_string()]
    );
    let sz_quote_ts: i64 =
        sqlx::query_scalar("SELECT ts FROM quotes WHERE market = 'A' AND code = '000001'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(sz_quote_ts, T0 + 1_000);
    let sz_kline = sqlx::query(
        "SELECT close, volume FROM klines \
         WHERE market = 'A' AND code = '000001' AND period = '1m' AND ts = $1",
    )
    .bind(T0)
    .fetch_one(db.pool())
    .await
    .expect("second-cycle active kline persisted");
    assert_eq!(sz_kline.get::<f64, _>("close"), 10.6);
    assert_eq!(sz_kline.get::<f64, _>("volume"), 100.0);

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn finalize_day_publishes_finalized_bar_only_once_on_pg_retry() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("finalize_retry");
    let config = config_for(&["560010"], &["1m"], &root);
    let chain = chain_for(vec![Ok(vec![simple_quote_data(
        T0,
        3.208,
        132_886_000.0,
        428_272_326.0,
    )])]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let cycle = pipeline.run_cycle(T0).await.expect("cycle");
    assert_eq!(cycle.frames_bar, 1);
    assert_eq!(write_count(&root, Kind::Bar), 1);

    // 清掉 cycle 1 落库的 active bar（volume=0），使失败注入约束可建立，
    // 且 finalize_day 失败后 klines 为空（其余断言语义不变）。
    sqlx::query("DELETE FROM klines")
        .execute(db.pool())
        .await
        .expect("clear active kline before failure injection");

    sqlx::query("ALTER TABLE klines ADD CONSTRAINT shm_test_finalize_fail CHECK (volume < 0)")
        .execute(db.pool())
        .await
        .expect("add finalize failure constraint");

    let before_finalize = chrono::Utc::now().timestamp_millis();
    let err = pipeline
        .finalize_day(DAY_START)
        .await
        .expect_err("PG failure");
    let after_finalize = chrono::Utc::now().timestamp_millis();
    assert!(matches!(err, PipelineError::Db(_)), "got {err:?}");

    // 帧先发：finalized=true 已发布一次（ts_recv 取当前时钟）；PG 未写入。
    assert_eq!(write_count(&root, Kind::Bar), 2);
    let bar_reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let frames_after_failure = bar_reader.retained_frames().expect("bar frames");
    assert_eq!(frames_after_failure.len(), 2);
    let finalized = decode_bar(&frames_after_failure[1]);
    assert!(finalized.finalized);
    assert_eq!(finalized.bar_start_ms, T0);
    assert_eq!(finalized.bar_close_ms, T0 + MIN_MS);
    assert_eq!(finalized.open_e8, 320_800_000);
    assert_eq!(finalized.high_e8, 320_800_000);
    assert_eq!(finalized.low_e8, 320_800_000);
    assert_eq!(finalized.close_e8, 320_800_000);
    assert_eq!(finalized.volume, 0);
    assert_eq!(finalized.total_amount_e8, 0);
    assert_eq!(finalized.period, 1);
    assert_eq!(frames_after_failure[1].header.seq, 2);
    assert_eq!(frames_after_failure[1].header.ts_exchange_ms, T0);
    assert!(
        frames_after_failure[1].header.ts_recv_ms >= before_finalize
            && frames_after_failure[1].header.ts_recv_ms <= after_finalize,
        "finalize_day ts_recv must be the current clock"
    );

    let kline_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kline_count, 0);

    sqlx::query("ALTER TABLE klines DROP CONSTRAINT shm_test_finalize_fail")
        .execute(db.pool())
        .await
        .expect("remove finalize failure constraint");

    // 重试只补 PG，不重发 finalized=true 帧。
    let retried = pipeline
        .finalize_day(DAY_START)
        .await
        .expect("retry finalize");
    assert_eq!(retried, 1);
    assert_eq!(write_count(&root, Kind::Bar), 2);
    let frames_after_retry = bar_reader.retained_frames().expect("bar frames");
    assert_eq!(frames_after_retry.len(), 2);

    let kline_row = sqlx::query(
        "SELECT close, volume FROM klines \
         WHERE market = 'A' AND code = '560010' AND period = '1m' AND ts = $1",
    )
    .bind(T0)
    .fetch_one(db.pool())
    .await
    .expect("finalized kline persisted");
    assert_eq!(kline_row.get::<f64, _>("close"), 3.208);
    assert_eq!(kline_row.get::<f64, _>("volume"), 0.0);

    // 已 finalize 后再次调用不产生任何帧/新收口。
    let again = pipeline
        .finalize_day(DAY_START)
        .await
        .expect("second retry");
    assert_eq!(again, 0);
    assert_eq!(write_count(&root, Kind::Bar), 2);

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn restart_increments_epoch_resets_seq_and_resumes_serial_from_pg() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("restart_epoch");
    let config = config_for(&["560010"], &["1m"], &root);

    let chain1 = chain_for(vec![Ok(vec![simple_quote_data(
        T0,
        3.208,
        132_886_000.0,
        428_272_326.0,
    )])]);
    let publisher1 = Publisher::new(&config).expect("build publisher 1");
    let mut pipeline1 =
        Pipeline::new(chain1, db.clone(), config.clone(), publisher1).expect("pipeline 1");
    pipeline1.seed_at(T0).await.expect("seed pipeline 1");
    pipeline1.run_cycle(T0).await.expect("cycle 1");

    let symbols_before = std::fs::read(root.join("trade-cn-symbols.json")).expect("symbols file");
    let sha_before = sha256_prefix_be(&symbols_before);

    drop(pipeline1);

    let old_reader = ShmReader::open(&root, Kind::Quote).expect("old reader");
    let old_header = old_reader.header().expect("old header");
    assert_eq!(old_header.epoch, 1);
    assert_eq!(old_header.write_count, 1);
    assert_eq!(old_header.symbols_sha, sha_before);

    // 重启：同 root 上再次构造 Publisher → 每个 ring epoch+1（=2）且清环。
    let chain2 = chain_for(vec![Ok(vec![simple_quote_data(
        T0 + 1_000,
        3.21,
        132_936_000.0,
        428_433_026.0,
    )])]);
    let publisher2 = Publisher::new(&config).expect("build publisher 2");
    match old_reader.retained_frames() {
        Err(ShmError::Stale { opened, current }) => {
            assert_eq!((opened, current), (1, 2));
        }
        other => panic!("expected Stale after restart, got {other:?}"),
    }
    match old_reader.read_since(1, StreamKey::SymbolId(1)) {
        Err(ShmError::Stale { opened, current }) => {
            assert_eq!((opened, current), (1, 2));
        }
        other => panic!("expected Stale on old cursor after restart, got {other:?}"),
    }
    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        let reader = ShmReader::open(&root, kind).expect("open reset ring after restart");
        let header = reader.header().expect("reset header after restart");
        assert_eq!(header.epoch, 2, "{kind} epoch right after restart");
        assert_eq!(header.write_count, 0, "{kind} write_count reset on restart");
        assert_eq!(header.dropped, 0, "{kind} dropped reset on restart");
        assert_eq!(
            header.symbols_sha, sha_before,
            "{kind} symbols_sha preserved"
        );
        assert!(
            reader.retained_frames().expect("retained").is_empty(),
            "{kind} retained cleared on restart"
        );
        assert!(
            matches!(
                reader
                    .read_since(0, StreamKey::SymbolId(1))
                    .expect("read_since(0) before cycle 2"),
                ReadOutcome::Empty
            ),
            "{kind}: cleared ring has no frames before cycle 2"
        );
    }
    let mut pipeline2 =
        Pipeline::new(chain2, db.clone(), config.clone(), publisher2).expect("pipeline 2");
    pipeline2
        .seed_at(T0 + 1_000)
        .await
        .expect("seed pipeline 2");

    let stats = pipeline2.run_cycle(T0 + 1_000).await.expect("cycle 2");
    assert_eq!(stats.frames_quote, 1);
    assert_eq!(stats.frames_tick, 1);
    assert_eq!(stats.frames_bar, 1);
    assert_eq!(stats.db_failed, 0);

    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        let reader = ShmReader::open(&root, kind).expect("open ring");
        let header = reader.header().expect("header");
        assert_eq!(header.epoch, 2, "{kind} epoch");
        assert_eq!(header.symbols_sha, sha_before, "{kind} symbols_sha");
        // M16 契约：几何匹配复用环文件时 epoch+1 且清环；write_count 只计新 epoch。
        assert_eq!(
            header.write_count, 1,
            "{kind} write_count counts the new epoch only"
        );
        assert_eq!(header.dropped, 0, "{kind} dropped");

        let frames = match reader
            .read_since(0, StreamKey::SymbolId(1))
            .expect("read_since(0)")
        {
            ReadOutcome::Frames(frames) => frames,
            other => panic!("{kind}: expected Frames for the new epoch, got {other:?}"),
        };
        assert_eq!(frames.len(), 1, "{kind}: exactly one new-epoch frame");
        assert_eq!(frames[0].header.seq, 1, "{kind}: seq restarts at 1");
        assert_eq!(frames[0].header.symbol_id, 1, "{kind}: symbol_id stable");
        assert_eq!(
            frames[0].header.ts_recv_ms,
            T0 + 1_000,
            "{kind}: new ts_recv"
        );
        match kind {
            Kind::Quote => {
                assert_eq!(frames[0].header.ts_exchange_ms, T0 + 1_000);
                assert_eq!(decode_quote(&frames[0]).last_e8, 321_000_000);
            }
            Kind::Tick => {
                assert_eq!(frames[0].header.ts_exchange_ms, T0 + 1_000);
                let tick = decode_tick(&frames[0]);
                assert_eq!(tick.price_e8, 321_000_000);
                assert_eq!(tick.serial, 2, "serial resumes from PG max(serial)=1");
            }
            Kind::Bar => {
                assert_eq!(
                    frames[0].header.ts_exchange_ms, T0,
                    "bar ts_exchange is the bar start"
                );
                let bar = decode_bar(&frames[0]);
                assert_eq!(bar.close_e8, 321_000_000);
                assert_eq!(bar.bar_start_ms, T0);
                assert!(!bar.finalized);
            }
        }

        let retained = reader.retained_frames().expect("retained");
        assert_eq!(
            retained.len(),
            1,
            "{kind}: retained window holds only the new-epoch frame"
        );
        assert_eq!(retained[0].header.seq, 1);
        assert_eq!(retained[0].header.ts_recv_ms, T0 + 1_000);
        assert_eq!(retained[0].payload, frames[0].payload);
    }

    // 新 epoch 内 seq 从 1 重新开始；payload serial 从 PG max(serial)=1 续接为 2。
    let quote_reader = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    let latest_quote = quote_reader
        .latest_by_symbol("SSE:560010")
        .expect("latest quote")
        .expect("quote frame");
    assert_eq!(latest_quote.header.seq, 1);
    assert_eq!(latest_quote.header.ts_exchange_ms, T0 + 1_000);
    assert_eq!(latest_quote.header.ts_recv_ms, T0 + 1_000);
    assert_eq!(latest_quote.header.symbol_id, 1);
    assert_eq!(decode_quote(&latest_quote).last_e8, 321_000_000);

    let tick_reader = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    let latest_tick = tick_reader
        .latest_by_symbol("SSE:560010")
        .expect("latest tick")
        .expect("tick frame");
    assert_eq!(latest_tick.header.seq, 1);
    assert_eq!(latest_tick.header.symbol_id, 1);
    let tick = decode_tick(&latest_tick);
    assert_eq!(tick.serial, 2, "tick serial resumes from PG max(serial)");
    assert_eq!(
        tick.volume, 50_000,
        "volume baseline restored from PG latest quote"
    );
    assert_eq!(tick.price_e8, 321_000_000);
    assert_eq!(tick.trade_ts_ms, T0 + 1_000);

    let bar_reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let latest_bar = bar_reader
        .latest_by_symbol("SSE:560010")
        .expect("latest bar")
        .expect("bar frame");
    assert_eq!(latest_bar.header.seq, 1);
    let bar = decode_bar(&latest_bar);
    assert_eq!(bar.bar_start_ms, T0);
    assert_eq!(bar.close_e8, 321_000_000);
    assert!(!bar.finalized);

    // 符号表 id 保持不变（追加式重启）。
    let table = SymbolTable::load(&root.join("trade-cn-symbols.json")).expect("symbol table");
    assert_eq!(table.id_of("SSE:560010"), Some(1));

    let tick_serials: Vec<i64> = sqlx::query_scalar("SELECT serial FROM ticks ORDER BY serial")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(tick_serials, vec![1, 2]);

    drop(pipeline2);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn shm_disabled_rollback_switch_skips_publish_but_keeps_pg() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("disabled");
    let mut config = config_for(&["560010"], &["1m"], &root);
    config.shm.enabled = false;
    let chain = chain_for(vec![
        Ok(vec![simple_quote_data(
            T0,
            3.208,
            132_886_000.0,
            428_272_326.0,
        )]),
        Ok(vec![simple_quote_data(
            T0 + 1_000,
            3.21,
            132_936_000.0,
            428_433_026.0,
        )]),
        Ok(vec![simple_quote_data(
            T0 + 2_000,
            3.212,
            132_986_000.0,
            428_600_000.0,
        )]),
        Ok(vec![simple_quote_data(
            T0 + 3_000,
            3.214,
            133_036_000.0,
            428_760_000.0,
        )]),
    ]);
    let publisher = Publisher::new(&config).expect("build disabled publisher");
    let mut pipeline =
        Pipeline::new(chain, db.clone(), config.clone(), publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let stats = pipeline.run_cycle(T0).await.expect("cycle");
    assert_eq!(stats.frames_quote, 0);
    assert_eq!(stats.frames_tick, 0);
    assert_eq!(stats.frames_bar, 0);
    assert_eq!(stats.shm_errors, 0);
    assert_eq!(stats.db_failed, 0);
    assert_eq!(stats.quotes, 1);

    assert!(!root.join("trade-cn-quote.shm").exists());
    assert!(!root.join("trade-cn-tick.shm").exists());
    assert!(!root.join("trade-cn-bar.shm").exists());
    assert!(!root.join("trade-cn-symbols.json").exists());

    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let klines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes, klines), (1, 1, 1));

    // 热切换开启（apply_runtime_config）：首次建环 epoch=1，发布恢复。
    let mut enabled_config = config.clone();
    enabled_config.shm.enabled = true;
    pipeline.apply_runtime_config(&enabled_config);
    let stats = pipeline.run_cycle(T0 + 1_000).await.expect("enabled cycle");
    assert_eq!(stats.frames_quote, 1);
    assert_eq!(stats.frames_tick, 1);
    assert_eq!(stats.frames_bar, 1);
    assert_eq!(stats.shm_errors, 0);
    assert_eq!(stats.db_failed, 0);
    let epoch_one_reader = ShmReader::open(&root, Kind::Quote).expect("epoch 1 quote reader");
    let header = epoch_one_reader.header().expect("epoch 1 header");
    assert_eq!(header.epoch, 1);
    assert_eq!(header.write_count, 1);
    match epoch_one_reader
        .read_since(0, StreamKey::SymbolId(1))
        .expect("epoch 1 read_since(0)")
    {
        ReadOutcome::Frames(frames) => {
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].header.seq, 1);
            assert_eq!(frames[0].header.ts_recv_ms, T0 + 1_000);
            assert_eq!(decode_quote(&frames[0]).last_e8, 321_000_000);
        }
        other => panic!("expected epoch 1 frame, got {other:?}"),
    }

    // 热切换关闭：既有回滚语义保持（不发帧、SHM 环不改、PG 照写）。
    let mut disabled_config = config.clone();
    disabled_config.shm.enabled = false;
    pipeline.apply_runtime_config(&disabled_config);
    let stats = pipeline
        .run_cycle(T0 + 2_000)
        .await
        .expect("disabled cycle 2");
    assert_eq!(stats.frames_quote, 0);
    assert_eq!(stats.frames_tick, 0);
    assert_eq!(stats.frames_bar, 0);
    assert_eq!(stats.shm_errors, 0);
    assert_eq!(stats.db_failed, 0);
    assert_eq!(stats.quotes, 1);
    assert_eq!(
        epoch_one_reader.epoch().expect("epoch while disabled"),
        1,
        "disabled toggle leaves the ring untouched"
    );
    match epoch_one_reader
        .read_since(1, StreamKey::SymbolId(1))
        .expect("read_since(1) while disabled")
    {
        ReadOutcome::Empty => {}
        other => panic!("disabled toggle must not publish frames, got {other:?}"),
    }

    // 再次热切换开启：同 root 新建 writer → epoch 2 清环，read_since(0) 只见新 epoch 帧。
    pipeline.apply_runtime_config(&enabled_config);
    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        let reader = ShmReader::open(&root, kind).expect("epoch 2 reader before write");
        let header = reader.header().expect("epoch 2 header before write");
        assert_eq!(header.epoch, 2, "{kind} epoch after hot re-enable");
        assert_eq!(
            header.write_count, 0,
            "{kind} write_count reset on hot re-enable"
        );
        assert_eq!(header.dropped, 0, "{kind} dropped reset on hot re-enable");
        assert!(
            reader.retained_frames().expect("retained").is_empty(),
            "{kind} old epoch frames cleared on hot re-enable"
        );
        assert!(
            matches!(
                reader
                    .read_since(0, StreamKey::SymbolId(1))
                    .expect("read_since(0) after hot re-enable"),
                ReadOutcome::Empty
            ),
            "{kind}: cleared ring has no frames"
        );
    }
    let stats = pipeline
        .run_cycle(T0 + 3_000)
        .await
        .expect("enabled cycle 2");
    assert_eq!(stats.frames_quote, 1);
    assert_eq!(stats.frames_tick, 1);
    assert_eq!(stats.frames_bar, 1);
    assert_eq!(stats.shm_errors, 0);
    assert_eq!(stats.db_failed, 0);

    match epoch_one_reader.retained_frames() {
        Err(ShmError::Stale { opened, current }) => {
            assert_eq!((opened, current), (1, 2));
        }
        other => panic!("expected Stale after hot re-enable, got {other:?}"),
    }
    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        let reader = ShmReader::open(&root, kind).expect("epoch 2 reader");
        let header = reader.header().expect("epoch 2 header");
        assert_eq!(header.epoch, 2, "{kind} epoch 2");
        assert_eq!(
            header.write_count, 1,
            "{kind} write_count counts the new epoch only"
        );
        let frames = match reader
            .read_since(0, StreamKey::SymbolId(1))
            .expect("epoch 2 read_since(0)")
        {
            ReadOutcome::Frames(frames) => frames,
            other => panic!("{kind}: expected Frames for epoch 2, got {other:?}"),
        };
        assert_eq!(frames.len(), 1, "{kind}: only new epoch frame");
        assert_eq!(frames[0].header.seq, 1, "{kind}: seq restarts at 1");
        assert_eq!(
            frames[0].header.ts_recv_ms,
            T0 + 3_000,
            "{kind}: new ts_recv"
        );
        match kind {
            Kind::Quote => {
                assert_eq!(frames[0].header.ts_exchange_ms, T0 + 3_000);
                assert_eq!(decode_quote(&frames[0]).last_e8, 321_400_000);
            }
            Kind::Tick => {
                assert_eq!(frames[0].header.ts_exchange_ms, T0 + 3_000);
                let tick = decode_tick(&frames[0]);
                assert_eq!(tick.price_e8, 321_400_000);
            }
            Kind::Bar => {
                assert_eq!(
                    frames[0].header.ts_exchange_ms, T0,
                    "bar ts_exchange is the bar start"
                );
                let bar = decode_bar(&frames[0]);
                assert_eq!(bar.close_e8, 321_400_000);
                assert_eq!(bar.bar_start_ms, T0);
            }
        }
        let retained = reader.retained_frames().expect("retained");
        assert_eq!(
            retained.len(),
            1,
            "{kind}: retained window holds only the new-epoch frame"
        );
        assert_eq!(retained[0].header.seq, 1);
        assert_eq!(retained[0].header.ts_recv_ms, T0 + 3_000);
        assert_eq!(retained[0].payload, frames[0].payload);
    }

    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let klines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes, klines), (4, 1, 1));

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn oversize_frame_is_dropped_fail_open_and_pg_still_written() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("oversize");
    let mut config = config_for(&["560010"], &["1m"], &root);
    config.shm.slot_size = 64; // 合法最小 geometry，但放不下 43B 信封 + payload。
    let chain = chain_for(vec![Ok(vec![simple_quote_data(
        T0,
        3.208,
        132_886_000.0,
        428_272_326.0,
    )])]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let stats = pipeline.run_cycle(T0).await.expect("cycle is fail-open");
    assert!(
        stats.shm_errors >= 1,
        "expected shm_errors, got {}",
        stats.shm_errors
    );
    assert_eq!(stats.db_failed, 0);

    // 超长帧被 writer 丢弃并计入 dropped，write_count 不前进。
    let quote_reader = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    let header = quote_reader.header().expect("quote header");
    assert_eq!(header.write_count, 0);
    assert!(header.dropped >= 1);

    // PG 照常写入。
    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let klines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes, klines), (1, 1, 1));

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn legacy_retention_is_disabled_by_default_and_usable_when_enabled() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("retention");
    let config = config_for(&["560010"], &["1m"], &root);
    assert!(!config.legacy_retention_enabled);

    let old_ts = T0 - 400 * DAY_MS;
    let symbol = symbol(market_protocol::v1::Market::A, "560010");
    db.insert_tick(
        &symbol,
        &Tick {
            ts: Some(old_ts),
            price: Some(1.0),
            volume: Some(1.0),
            buy_price: None,
            sell_price: None,
            inout_flag: None,
            serial: Some(1),
        },
    )
    .await
    .expect("insert old tick");
    db.upsert_kline(
        &symbol,
        &Kline {
            ts: Some(old_ts),
            period: Some(Period::M1 as i32),
            open: Some(1.0),
            high: Some(1.0),
            low: Some(1.0),
            close: Some(1.0),
            volume: Some(1.0),
            amount: Some(1.0),
            turnover: None,
            pre_close: None,
        },
    )
    .await
    .expect("insert old kline");

    let publisher = Publisher::new(&config).expect("build publisher");
    let pipeline = Pipeline::new(
        Arc::new(FallbackChain::new(vec![])),
        db.clone(),
        config.clone(),
        publisher,
    )
    .expect("pipeline");

    // 默认 false：不删 PG，直接返回跳过。
    let skipped = pipeline.run_retention(T0).await.expect("retention skipped");
    assert!(
        skipped.is_none(),
        "internal retention must be off by default"
    );
    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let klines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, klines), (1, 1));
    drop(pipeline);

    // legacy_retention_enabled=true：保留旧行为，可清理窗口外行。
    let mut legacy_config = config.clone();
    legacy_config.legacy_retention_enabled = true;
    let publisher = Publisher::new(&legacy_config).expect("build publisher");
    let pipeline = Pipeline::new(
        Arc::new(FallbackChain::new(vec![])),
        db.clone(),
        legacy_config,
        publisher,
    )
    .expect("pipeline");
    let stats = pipeline
        .run_retention(T0)
        .await
        .expect("retention run")
        .expect("legacy retention enabled");
    assert!(stats.ticks_deleted >= 1);
    assert!(stats.klines_deleted >= 1);
    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let klines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, klines), (0, 0));

    drop(pipeline);
    cleanup(test_db, root).await;
}
