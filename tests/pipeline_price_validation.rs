//! M18 red tests（PG）：pipeline 必须把无效价（缺失/非有限/≤0）标的按 stale 跳过——
//! 不发任何 SHM 帧、不喂 aggregator、不推进 serial/volume、不写 PG；同轮有效标的照常，
//! 零价样本不得污染已有 active bar 或触发 rollover。
//!
//! 运行：
//! `TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test \
//!   cargo test -p stock_a_spider --locked --test pipeline_price_validation -- --ignored --test-threads=1`

#![allow(clippy::field_reassign_with_default)]

use market_protocol::v1::{Quote, Symbol};
use prost::Message as _;
use sqlx::Row as _;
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

/// 2026-08-28 09:30:00 +08:00（东八区，分钟对齐）。
const T0: i64 = 1_787_880_600_000;
const MIN_MS: i64 = 60_000;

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

fn quote(ts: i64, price: Option<f64>, volume: f64, amount: f64) -> Quote {
    Quote {
        ts: Some(ts),
        price,
        open: price,
        high: price,
        low: price,
        pre_close: price,
        volume: Some(volume),
        amount: Some(amount),
        in_vol: None,
        out_vol: None,
    }
}

fn quote_data(ts: i64, price: Option<f64>, volume: f64, amount: f64) -> QuoteData {
    QuoteData {
        quote: quote(ts, price, volume, amount),
        snapshot: None,
    }
}

fn chain_for(values: Vec<Result<Vec<QuoteData>, SourceError>>) -> Arc<FallbackChain> {
    Arc::new(FallbackChain::new(vec![Box::new(SequenceSource {
        values: Arc::new(Mutex::new(values)),
    })]))
}

fn fresh_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "spider_price_validation_{name}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn config_for(root: &Path, codes: &[&str], periods: &[&str]) -> Config {
    let mut config = Config::default();
    config.watchlist = codes
        .iter()
        .map(|code| SymbolConfig {
            market: "A".into(),
            code: (*code).into(),
        })
        .collect();
    config.periods = periods.iter().map(|period| (*period).to_string()).collect();
    config.shm.enabled = true;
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
async fn zero_price_symbol_is_skipped_as_stale_while_valid_symbol_persists() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("mixed_round");

    // watchlist：A=560010 零价；B=000001 有效价。canonical 前缀为 SSE / SZSE。
    let chain = chain_for(vec![Ok(vec![
        quote_data(T0, Some(0.0), 1_000.0, 0.0),
        quote_data(T0, Some(10.5), 2_000.0, 21_000.0),
    ])]);
    let config = config_for(&root, &["560010", "000001"], &["1m"]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let stats = pipeline.run_cycle(T0).await.expect("cycle");
    assert_eq!(stats.stale, 1, "零价标的计入 stale");
    assert_eq!(stats.quotes, 1, "仅有效标的计入 quotes");
    assert_eq!(stats.ticks, 1);
    assert_eq!(stats.klines, 0);
    assert_eq!(stats.frames_quote, 1, "仅有效标的发 Quote 帧");
    assert_eq!(stats.frames_tick, 1);
    assert_eq!(stats.frames_bar, 1);
    assert_eq!(stats.shm_errors, 0);
    assert_eq!(stats.db_failed, 0);

    let progress = pipeline.progress();
    assert_eq!(
        progress.symbols_committed, 1,
        "零价标的不推进 symbols_committed"
    );
    assert_eq!(progress.symbols_done, 1, "零价标的不推进 symbols_done");

    // SHM：零价标的没有任何帧；有效标的正常发帧。
    assert_eq!(write_count(&root, Kind::Quote), 1);
    assert_eq!(write_count(&root, Kind::Tick), 1);
    assert_eq!(write_count(&root, Kind::Bar), 1);

    let quote_reader = ShmReader::open(&root, Kind::Quote).expect("open quote ring");
    assert!(
        quote_reader
            .latest_by_symbol("SSE:560010")
            .expect("latest SSE quote")
            .is_none(),
        "零价标的不得发布 Quote 帧"
    );
    let valid_quote = quote_reader
        .latest_by_symbol("SZSE:000001")
        .expect("latest SZSE quote")
        .expect("有效标的应有 Quote 帧");
    let payload = frame::Quote::decode(valid_quote.payload.as_slice()).expect("decode quote");
    assert_eq!(payload.symbol, "SZSE:000001");
    assert_eq!(payload.last_e8, 1_050_000_000);
    assert_eq!(payload.flags & frame::payload_flags::LAST_MISSING, 0);

    let tick_reader = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    assert!(
        tick_reader
            .latest_by_symbol("SSE:560010")
            .expect("latest SSE tick")
            .is_none(),
        "零价标的不得发布 Tick 帧"
    );
    assert!(
        tick_reader
            .latest_by_symbol("SZSE:000001")
            .expect("latest SZSE tick")
            .is_some(),
        "有效标的应有 Tick 帧"
    );

    let bar_reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    assert!(
        bar_reader
            .latest_by_symbol("SSE:560010")
            .expect("latest SSE bar")
            .is_none(),
        "零价标的不得发布 Bar 帧"
    );
    assert!(
        bar_reader
            .latest_by_symbol("SZSE:000001")
            .expect("latest SZSE bar")
            .is_some(),
        "有效标的应有 Bar 帧"
    );

    // PG：零价标的 ticks/quotes/klines 行数 0；有效标的 > 0。
    for table in ["ticks", "quotes", "klines"] {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE code = $1");
        let zero_rows: i64 = sqlx::query_scalar(&sql)
            .bind("560010")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(zero_rows, 0, "{table} 不得有零价标的行");
        let valid_rows: i64 = sqlx::query_scalar(&sql)
            .bind("000001")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert!(valid_rows > 0, "{table} 应有有效标的行");
    }

    drop(pipeline);
    test_db.cleanup().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn all_zero_price_cycle_publishes_nothing_and_writes_no_pg_rows() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("all_zero");

    let chain = chain_for(vec![Ok(vec![
        quote_data(T0, Some(0.0), 1_000.0, 0.0),
        quote_data(T0, Some(0.0), 2_000.0, 0.0),
    ])]);
    let config = config_for(&root, &["560010", "000001"], &["1m"]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let stats = pipeline.run_cycle(T0).await.expect("cycle");
    assert_eq!(stats.stale, 2, "全零价周期 stale == 标的数");
    assert_eq!(stats.quotes, 0);
    assert_eq!(stats.ticks, 0);
    assert_eq!(stats.klines, 0);
    assert_eq!(stats.frames_quote, 0);
    assert_eq!(stats.frames_tick, 0);
    assert_eq!(stats.frames_bar, 0);
    assert_eq!(stats.shm_errors, 0);
    assert_eq!(stats.db_failed, 0);

    let progress = pipeline.progress();
    assert_eq!(progress.symbols_committed, 0);
    assert_eq!(progress.symbols_done, 0);

    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        assert_eq!(write_count(&root, kind), 0, "{kind} 不得写帧");
    }
    for table in ["ticks", "quotes", "klines"] {
        let sql = format!("SELECT COUNT(*) FROM {table}");
        let rows: i64 = sqlx::query_scalar(&sql).fetch_one(db.pool()).await.unwrap();
        assert_eq!(rows, 0, "{table} 不得新增行");
    }

    drop(pipeline);
    test_db.cleanup().await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn zero_price_sample_does_not_pollute_active_bar_or_rollover() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("no_pollution");

    let chain = chain_for(vec![
        // 第 1 轮：09:30 有效价 10.0，累计量 1000。
        Ok(vec![quote_data(T0, Some(10.0), 1_000.0, 10_000.0)]),
        // 第 2 轮：09:31 零价（累计量故意给 9999）——必须整条跳过。
        Ok(vec![quote_data(T0 + MIN_MS, Some(0.0), 9_999.0, 0.0)]),
        // 第 3 轮：09:32 有效价 10.3，累计量 1500。
        Ok(vec![quote_data(
            T0 + 2 * MIN_MS,
            Some(10.3),
            1_500.0,
            15_450.0,
        )]),
    ]);
    let config = config_for(&root, &["560010"], &["1m"]);
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline = Pipeline::new(chain, db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    // 第 1 轮：正常建 09:30 active bar，并写 SHM/PG。
    let first = pipeline.run_cycle(T0).await.expect("first cycle");
    assert_eq!(first.stale, 0);
    assert_eq!(first.quotes, 1);
    assert_eq!(first.ticks, 1);
    assert_eq!(first.frames_quote, 1);
    assert_eq!(first.frames_tick, 1);
    assert_eq!(first.frames_bar, 1);

    let kline_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines WHERE code = '560010'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kline_count, 1, "第 1 轮只写 09:30 active bar");
    let row = sqlx::query(
        "SELECT open, high, low, close FROM klines \
         WHERE code = '560010' AND period = '1m' AND ts = $1",
    )
    .bind(T0)
    .fetch_one(db.pool())
    .await
    .expect("09:30 active kline");
    assert_eq!(row.get::<f64, _>("open"), 10.0);
    assert_eq!(row.get::<f64, _>("high"), 10.0);
    assert_eq!(row.get::<f64, _>("low"), 10.0);
    assert_eq!(row.get::<f64, _>("close"), 10.0);

    let bar_reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let bar_frame = bar_reader
        .latest_by_symbol("SSE:560010")
        .expect("latest bar")
        .expect("bar frame present");
    let bar = frame::Bar::decode(bar_frame.payload.as_slice()).expect("decode bar");
    assert_eq!(bar.bar_start_ms, T0);
    assert_eq!(bar.close_e8, 1_000_000_000);
    assert!(!bar.finalized);
    let quote_writes = write_count(&root, Kind::Quote);
    let tick_writes = write_count(&root, Kind::Tick);
    let bar_writes = write_count(&root, Kind::Bar);

    // 第 2 轮：零价样本 @09:31——stale，不发帧、不动 bar、不写 PG。
    let second = pipeline.run_cycle(T0 + MIN_MS).await.expect("zero cycle");
    assert_eq!(second.stale, 1);
    assert_eq!(second.quotes, 0);
    assert_eq!(second.ticks, 0);
    assert_eq!(second.klines, 0);
    assert_eq!(second.frames_quote, 0);
    assert_eq!(second.frames_tick, 0);
    assert_eq!(second.frames_bar, 0);
    assert_eq!(second.shm_errors, 0);
    assert_eq!(second.db_failed, 0);

    assert_eq!(
        write_count(&root, Kind::Quote),
        quote_writes,
        "零价轮不得写 Quote 帧"
    );
    assert_eq!(
        write_count(&root, Kind::Tick),
        tick_writes,
        "零价轮不得写 Tick 帧"
    );
    assert_eq!(
        write_count(&root, Kind::Bar),
        bar_writes,
        "零价轮不得写 Bar 帧"
    );

    // active 1m bar 仍为 09:30（未 rollover）：SHM 最新 bar 帧仍是 09:30。
    let bar_frame = bar_reader
        .latest_by_symbol("SSE:560010")
        .expect("latest bar")
        .expect("bar frame present");
    let bar = frame::Bar::decode(bar_frame.payload.as_slice()).expect("decode bar");
    assert_eq!(bar.bar_start_ms, T0, "零价样本不得触发 rollover");
    assert_eq!(bar.close_e8, 1_000_000_000, "零价不得覆盖 active bar close");

    // PG：仍只有 09:30 一行，无 09:31 / 0 价行。
    let kline_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines WHERE code = '560010'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kline_count, 1, "零价轮不写 klines");
    let rows_0931: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM klines WHERE code = '560010' AND ts = $1")
            .bind(T0 + MIN_MS)
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(rows_0931, 0, "不得出现 09:31 行");
    let zero_price_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM klines WHERE code = '560010' \
         AND (open <= 0 OR high <= 0 OR low <= 0 OR close <= 0)",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(zero_price_rows, 0, "klines 不得出现 0 价污染");
    let tick_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks WHERE code = '560010'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(tick_count, 1, "零价轮不写 ticks");
    let quote_ts: i64 = sqlx::query_scalar("SELECT ts FROM quotes WHERE code = '560010'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(quote_ts, T0, "零价轮不得覆盖 quotes");

    // 第 3 轮：有效价 10.3 @09:32——正常收 09:30 bar（close=10.0），开 09:32 active。
    let third = pipeline
        .run_cycle(T0 + 2 * MIN_MS)
        .await
        .expect("third cycle");
    assert_eq!(third.stale, 0);
    assert_eq!(third.quotes, 1);
    assert_eq!(third.ticks, 1);
    assert_eq!(third.klines, 1, "收口 1 条 09:30 1m bar");
    assert_eq!(third.frames_quote, 1);
    assert_eq!(third.frames_tick, 1);
    assert_eq!(third.frames_bar, 2, "finalized 09:30 + active 09:32");
    assert_eq!(third.db_failed, 0);

    let row = sqlx::query(
        "SELECT open, high, low, close, volume FROM klines \
         WHERE code = '560010' AND period = '1m' AND ts = $1",
    )
    .bind(T0)
    .fetch_one(db.pool())
    .await
    .expect("finalized 09:30 kline");
    assert_eq!(row.get::<f64, _>("open"), 10.0, "09:30 bar 不含零价污染");
    assert_eq!(row.get::<f64, _>("high"), 10.0);
    assert_eq!(row.get::<f64, _>("low"), 10.0);
    assert_eq!(row.get::<f64, _>("close"), 10.0);
    assert_eq!(row.get::<f64, _>("volume"), 0.0);

    let new_close: f64 =
        sqlx::query_scalar("SELECT close FROM klines WHERE code = '560010' AND ts = $1")
            .bind(T0 + 2 * MIN_MS)
            .fetch_one(db.pool())
            .await
            .expect("new active 09:32 kline");
    assert_eq!(new_close, 10.3);

    let kline_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines WHERE code = '560010'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kline_count, 2, "仅 09:30 与 09:32 两行（无 09:31/0 价行）");
    let rows_0931: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM klines WHERE code = '560010' AND ts = $1")
            .bind(T0 + MIN_MS)
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(rows_0931, 0);

    // serial/volume 未被零价轮推进：ticks 仅 2 条连续 serial 1,2。
    let serials: Vec<i64> =
        sqlx::query_scalar("SELECT serial FROM ticks WHERE code = '560010' ORDER BY serial")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(serials, vec![1, 2], "零价轮不得消耗 serial");
    let prices: Vec<f64> =
        sqlx::query_scalar("SELECT price FROM ticks WHERE code = '560010' ORDER BY serial")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(prices, vec![10.0, 10.3], "ticks 不得出现 0 价样本");
    let volumes: Vec<f64> =
        sqlx::query_scalar("SELECT volume FROM ticks WHERE code = '560010' ORDER BY serial")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(volumes, vec![0.0, 500.0], "volume 差分不被零价轮 9999 污染");

    // SHM：最新 bar 帧为 09:32 active（close=10.3）；存在 finalized 09:30 帧（close=10.0）。
    let bar_frame = bar_reader
        .latest_by_symbol("SSE:560010")
        .expect("latest bar")
        .expect("bar frame present");
    let bar = frame::Bar::decode(bar_frame.payload.as_slice()).expect("decode bar");
    assert_eq!(bar.bar_start_ms, T0 + 2 * MIN_MS);
    assert_eq!(bar.close_e8, 1_030_000_000);
    assert!(!bar.finalized);

    let frames = bar_reader.retained_frames().expect("retained bar frames");
    let finalized: Vec<frame::Bar> = frames
        .iter()
        .map(|f| frame::Bar::decode(f.payload.as_slice()).expect("decode bar"))
        .filter(|bar| bar.finalized && bar.bar_start_ms == T0)
        .collect();
    assert_eq!(finalized.len(), 1, "09:30 bar 应按 finalized 帧收口一次");
    assert_eq!(finalized[0].close_e8, 1_000_000_000);

    drop(pipeline);
    test_db.cleanup().await;
    let _ = std::fs::remove_dir_all(&root);
}
