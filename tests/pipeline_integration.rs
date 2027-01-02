//! Pipeline 集成测试（SHM 发布 + PG 单写，red 版）。
//!
//! 保留原 failover / stale 语义断言；旧 mock WebSocket 断言改为本地 SHM 帧断言。
//! 帧字段级细节在 `tests/shm_publish_integration.rs`；配置热更新在
//! `tests/config_reload.rs`。

#![allow(clippy::field_reassign_with_default)]

use market_protocol::v1::{Kline, Level, Period, Quote, QuoteSnapshot, Symbol};
use prost::Message as _;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use stock_a_spider::config::{Config, SymbolConfig};
use stock_a_spider::frame::{self, Kind};
use stock_a_spider::pipeline::Pipeline;
use stock_a_spider::publisher::Publisher;
use stock_a_spider::shm::ShmReader;
use stock_a_spider::source::{FallbackChain, QuoteData, QuoteSource, SourceError};

mod support;
use support::TestDb;

#[derive(Clone)]
struct ErrorSource;

impl QuoteSource for ErrorSource {
    fn name(&self) -> &'static str {
        "failed-primary"
    }

    fn fetch_quotes(
        &self,
        _symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
        Box::pin(async { Err(SourceError::Unavailable("primary down".into())) })
    }
}

type QuoteDataSequence = Arc<Mutex<Vec<Result<Vec<QuoteData>, SourceError>>>>;

#[derive(Clone)]
struct SequenceSource {
    values: QuoteDataSequence,
}

impl QuoteSource for SequenceSource {
    fn name(&self) -> &'static str {
        "snapshot-secondary"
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

fn quote(ts: i64, price: f64, volume: f64) -> Quote {
    Quote {
        ts: Some(ts),
        price: Some(price),
        open: Some(price),
        high: Some(price),
        low: Some(price),
        pre_close: Some(price),
        volume: Some(volume),
        amount: Some(price * volume),
        in_vol: None,
        out_vol: None,
    }
}

fn quote_data(ts: i64, price: f64, volume: f64) -> QuoteData {
    QuoteData {
        quote: quote(ts, price, volume),
        snapshot: Some(QuoteSnapshot {
            ts: Some(ts),
            bids: vec![Level {
                price: Some(price - 0.01),
                volume: Some(100.0),
            }],
            asks: vec![Level {
                price: Some(price + 0.01),
                volume: Some(200.0),
            }],
        }),
    }
}

fn fresh_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("spider_pipeline_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn config_for(root: &Path, periods: &[&str]) -> Config {
    let mut config = Config::default();
    config.watchlist = vec![SymbolConfig {
        market: "A".into(),
        code: "560010".into(),
    }];
    config.periods = periods.iter().map(|period| (*period).to_string()).collect();
    config.shm.root = root.to_path_buf();
    config.shm.slot_count = 16;
    config.shm.slot_size = 2048;
    config
}

fn write_count(root: &Path, kind: Kind) -> u64 {
    let reader = ShmReader::open(root, kind).expect("open shm reader");
    reader.header().expect("read shm header").write_count
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn pipeline_publishes_frames_to_shm_and_persists_with_failover() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("failover");

    let t0 = 1_787_880_600_000_i64;
    let secondary = SequenceSource {
        values: Arc::new(Mutex::new(vec![
            Ok(vec![quote_data(t0, 3.20, 100.0)]),
            Ok(vec![quote_data(t0 + 60_000, 3.21, 150.0)]),
        ])),
    };
    let chain = Arc::new(FallbackChain::new(vec![
        Box::new(ErrorSource),
        Box::new(secondary),
    ]));
    let health = chain.health();

    let config = config_for(&root, &["1m"]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(t0).await.expect("seed pipeline");

    let first = pipeline.run_cycle(t0).await.expect("first cycle");
    assert_eq!(first.stale, 0);
    assert_eq!(first.quotes, 1);
    assert_eq!(first.ticks, 1);
    assert_eq!(first.frames_quote, 1);
    assert_eq!(first.frames_tick, 1);
    assert_eq!(first.frames_bar, 1);
    assert_eq!(first.db_failed, 0);
    assert_eq!(first.shm_errors, 0);
    assert_eq!(first.fallback_symbols, 0);

    let second = pipeline.run_cycle(t0 + 60_000).await.expect("second cycle");
    assert_eq!(second.frames_quote, 1);
    assert_eq!(second.frames_tick, 1);
    // 1m 边界：09:30 收口 finalized=true + 09:31 进行中 finalized=false。
    assert_eq!(second.frames_bar, 2);
    assert_eq!(second.db_failed, 0);

    assert_eq!(health.err_cycles("failed-primary"), 2);
    assert_eq!(health.ok_cycles("snapshot-secondary"), 2);

    // PG：serial 连续，quotes 最新覆盖，klines 两条（09:30 与 09:31）。
    let serials: Vec<i64> = sqlx::query_scalar("SELECT serial FROM ticks ORDER BY serial")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(serials, vec![1, 2]);

    let quote_ts: i64 =
        sqlx::query_scalar("SELECT ts FROM quotes WHERE market = 'A' AND code = '560010'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(quote_ts, t0 + 60_000);

    let kline_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kline_count, 2);

    // SHM：帧写出、seq 单调。
    assert_eq!(write_count(&root, Kind::Quote), 2);
    assert_eq!(write_count(&root, Kind::Tick), 2);
    assert_eq!(write_count(&root, Kind::Bar), 3);

    let quotes = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    let frames = quotes.retained_frames().expect("quote frames");
    let seqs: Vec<u64> = frames.iter().map(|frame| frame.header.seq).collect();
    assert_eq!(seqs, vec![1, 2]);
    let latest = frames.last().expect("latest quote frame");
    let payload = frame::Quote::decode(latest.payload.as_slice()).expect("decode quote");
    assert_eq!(payload.symbol, "SSE:560010");
    assert_eq!(payload.last_e8, 321_000_000);

    let ticks = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    let latest_tick = ticks
        .latest_by_symbol("SSE:560010")
        .expect("latest tick")
        .expect("tick frame present");
    let tick_payload = frame::Tick::decode(latest_tick.payload.as_slice()).expect("decode tick");
    assert_eq!(latest_tick.header.seq, 2);
    assert_eq!(tick_payload.serial, 2);
    assert_eq!(tick_payload.volume, 50);

    let bars = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let bar_frames = bars.retained_frames().expect("bar frames");
    let bar_seqs: Vec<u64> = bar_frames.iter().map(|frame| frame.header.seq).collect();
    assert_eq!(bar_seqs, vec![1, 2, 3]);
    let finalized: Vec<frame::Bar> = bar_frames
        .iter()
        .map(|frame| frame::Bar::decode(frame.payload.as_slice()).expect("decode bar"))
        .filter(|bar| bar.finalized)
        .collect();
    assert_eq!(finalized.len(), 1);
    assert_eq!(finalized[0].bar_start_ms, t0);
    assert_eq!(finalized[0].close_e8, 320_000_000);

    drop(pipeline);
    test_db.cleanup().await;
    let _ = std::fs::remove_dir_all(&root);
}

/// 节假日场景：来源返回上一交易日的 quote 时，不得写帧、不得写 PG，
/// 也不得覆盖已收盘日线。
#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("stale");

    // 2026-08-28 09:30 +08:00；前一日为 2026-08-27。
    let now = 1_787_880_600_000_i64;
    let today_start = now - 34_200_000; // 09:30 → 当日 00:00
    let prev_day_start = today_start - 86_400_000;
    let prev_quote_ts = prev_day_start + 36_000_000; // 前一日 10:00

    let symbol = stock_a_spider::symbol::symbol(market_protocol::v1::Market::A, "560010");

    db.upsert_kline(
        &symbol,
        &Kline {
            ts: Some(prev_day_start),
            period: Some(Period::D1 as i32),
            open: Some(3.20),
            high: Some(3.20),
            low: Some(3.20),
            close: Some(3.20),
            volume: Some(999.0),
            amount: Some(999.0),
            turnover: None,
            pre_close: None,
        },
    )
    .await
    .expect("seed closed daily kline");

    let secondary = SequenceSource {
        values: Arc::new(Mutex::new(vec![
            // 第一轮：上一交易日的陈旧行情。
            Ok(vec![quote_data(prev_quote_ts, 3.20, 999.0)]),
            // 第二轮：当日行情。
            Ok(vec![quote_data(now + 60_000, 3.30, 1_500.0)]),
        ])),
    };
    let chain = Arc::new(FallbackChain::new(vec![Box::new(secondary)]));

    let config = config_for(&root, &["1d"]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(now).await.expect("seed pipeline");

    // M26 §3.2：跨日重启无 current 行时，前一日最新 D1 补发 1 帧 finalized=true 重述。
    assert_eq!(write_count(&root, Kind::Bar), 1);
    assert_eq!(write_count(&root, Kind::Quote), 0);
    assert_eq!(write_count(&root, Kind::Tick), 0);
    let bars = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let bar_header = bars.header().expect("read bar header");
    assert_eq!(bar_header.epoch, 1, "新 ring 首帧 epoch 应为 1");
    let seed_frames = bars.retained_frames().expect("seed bar frames");
    assert_eq!(seed_frames.len(), 1, "seed 仅补发 1 帧上一归期 D1");
    let seed_frame = &seed_frames[0];
    assert_eq!(seed_frame.header.seq, 1, "seed 重述帧为新 ring 首帧");
    let seed_bar = frame::Bar::decode(seed_frame.payload.as_slice()).expect("decode seed bar");
    assert!(seed_bar.finalized, "seed 重述帧必须 finalized=true");
    assert_eq!(seed_bar.bar_start_ms, prev_day_start);
    assert_eq!(seed_bar.period, Period::D1 as i32 as u32);
    assert_eq!(seed_bar.close_e8, 320_000_000);
    assert_eq!(seed_bar.volume, 999);
    assert_eq!(seed_bar.total_amount_e8, 99_900_000_000);
    assert_eq!(seed_bar.symbol, "SSE:560010");

    let before_bar_write_count = write_count(&root, Kind::Bar);
    let before_bar_frames = bars.retained_frames().expect("bar frames before stale");
    let before_bar_seqs: Vec<u64> = before_bar_frames
        .iter()
        .map(|frame| frame.header.seq)
        .collect();

    let stale = pipeline.run_cycle(now).await.expect("stale cycle");
    assert_eq!(stale.stale, 1);
    assert_eq!(stale.quotes, 0);
    assert_eq!(stale.ticks, 0);
    assert_eq!(stale.frames_quote, 0);
    assert_eq!(stale.frames_tick, 0);
    assert_eq!(stale.frames_bar, 0);

    // 陈旧行情既不发帧也不写 PG；seed 重述帧保持唯一（增量 0）。
    assert_eq!(write_count(&root, Kind::Quote), 0);
    assert_eq!(write_count(&root, Kind::Tick), 0);
    assert_eq!(write_count(&root, Kind::Bar), before_bar_write_count);
    assert_eq!(write_count(&root, Kind::Bar), 1);
    let after_bar_frames = bars.retained_frames().expect("bar frames after stale");
    let after_bar_seqs: Vec<u64> = after_bar_frames
        .iter()
        .map(|frame| frame.header.seq)
        .collect();
    assert_eq!(
        after_bar_seqs, before_bar_seqs,
        "stale cycle 后 Bar ring 不应新增帧"
    );

    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes), (0, 0));

    let closed_volume: f64 = sqlx::query_scalar("SELECT volume FROM klines WHERE ts = $1")
        .bind(prev_day_start)
        .fetch_one(db.pool())
        .await
        .expect("closed daily kline still present");
    assert_eq!(closed_volume, 999.0, "已收盘日线不得被陈旧行情覆盖");

    let fresh = pipeline.run_cycle(now).await.expect("fresh cycle");
    assert_eq!(fresh.stale, 0);
    assert_eq!(fresh.quotes, 1);
    assert_eq!(fresh.frames_quote, 1);
    assert_eq!(fresh.frames_tick, 1);
    assert_eq!(fresh.frames_bar, 1);
    assert_eq!(write_count(&root, Kind::Quote), 1);
    assert_eq!(write_count(&root, Kind::Tick), 1);
    assert_eq!(
        write_count(&root, Kind::Bar),
        2,
        "seed 重述 1 + 当日 active 1"
    );

    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes), (1, 1));

    let today_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines WHERE ts = $1")
        .bind(today_start)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(today_rows, 1, "当日行情应正常生成当日日线");

    let closed_volume: f64 = sqlx::query_scalar("SELECT volume FROM klines WHERE ts = $1")
        .bind(prev_day_start)
        .fetch_one(db.pool())
        .await
        .expect("closed daily kline still present");
    assert_eq!(closed_volume, 999.0, "fresh 周期后已收盘日线仍不得被覆盖");

    drop(pipeline);
    test_db.cleanup().await;
    let _ = std::fs::remove_dir_all(&root);
}
