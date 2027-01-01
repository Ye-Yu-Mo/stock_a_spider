//! M24 red tests（PG，契约 2）：seed 仅在同 CN 自然日才恢复 tick 量基线。
//!
//! 验收（TODO-M24 §0 契约 2）：
//! - A：前日停牌 volume=0 → 今日首样本 tick volume == 0.0（旧日累计量不得当今日基线）；
//! - B：同日重启 prev=100 → tick volume == 400.0（500-100）且 serial 续接 == 2。
//!
//! red：A 当前实现把前日 quote volume=0.0 restore 到今日基线 → 今日首样本 delta=500.0 → 失败。

#![allow(clippy::field_reassign_with_default)]

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use market_protocol::v1::{Quote, Symbol};
use sqlx::Row as _;
use stock_a_spider::config::{Config, SymbolConfig};
use stock_a_spider::pipeline::Pipeline;
use stock_a_spider::publisher::Publisher;
use stock_a_spider::source::{FallbackChain, QuoteData, QuoteSource, SourceError};

mod support;
use support::TestDb;

/// 2026-08-28 09:30:00 +08:00（东八区）。
const T0: i64 = 1_787_880_600_000;
/// 2026-08-28 00:00:00 +08:00。
const DAY_START: i64 = T0 - 34_200_000;
const DAY_MS: i64 = 86_400_000;
/// 2026-08-27 00:00:00 +08:00。
const PREV_DAY_START: i64 = DAY_START - DAY_MS;
/// 前一日 10:00:00 +08:00。
const PREV_QUOTE_TS: i64 = PREV_DAY_START + 36_000_000;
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

fn chain_for(values: Vec<Result<Vec<QuoteData>, SourceError>>) -> Arc<FallbackChain> {
    Arc::new(FallbackChain::new(vec![Box::new(SequenceSource {
        values: Arc::new(Mutex::new(values)),
    })]))
}

fn quote_data(ts: i64, price: f64, volume: f64) -> QuoteData {
    QuoteData {
        quote: Quote {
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
        },
        snapshot: None,
    }
}

fn config_for() -> Config {
    let mut config = Config::default();
    config.watchlist = vec![SymbolConfig {
        market: "A".into(),
        code: "560010".into(),
    }];
    config.periods = vec!["1m".into()];
    // 本测试只观测 PG ticks，不需要 SHM 副作用。
    config.shm.enabled = false;
    config
}

/// 钉死测试时间常量（T0=2026-08-28 09:30 +08:00；前日 quote=10:00 +08:00）。
fn check_time_constants() {
    assert_eq!(DAY_START, T0 - 34_200_000, "DAY_START 应为 CN 零点");
    assert_eq!(
        PREV_DAY_START,
        DAY_START - DAY_MS,
        "PREV_DAY_START 应为前一日 CN 零点"
    );
    assert_eq!(
        PREV_QUOTE_TS,
        PREV_DAY_START + 36_000_000,
        "PREV_QUOTE_TS 应为前一日 10:00 +08:00"
    );
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn a_prev_day_suspended_zero_volume_does_not_poison_today_first_tick() {
    check_time_constants();
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let config = config_for();

    // pipeline#1：前日停牌（volume=0）写一条前日 quote 行。
    let chain1 = chain_for(vec![Ok(vec![quote_data(PREV_QUOTE_TS, 3.20, 0.0)])]);
    let publisher1 = Publisher::new(&config).expect("publisher 1");
    let mut pipeline1 =
        Pipeline::new(chain1, db.clone(), config.clone(), publisher1).expect("pipeline 1");
    pipeline1.seed_at(PREV_QUOTE_TS).await.expect("seed 1");
    let stats1 = pipeline1.run_cycle(PREV_QUOTE_TS).await.expect("cycle 1");
    assert_eq!(stats1.stale, 0);
    assert_eq!(stats1.ticks, 1);
    drop(pipeline1);

    // pipeline#2：今日重启；seed 读到前日最新 quote（volume=0）不得作为今日量基线。
    let chain2 = chain_for(vec![Ok(vec![quote_data(T0, 3.30, 500.0)])]);
    let publisher2 = Publisher::new(&config).expect("publisher 2");
    let mut pipeline2 =
        Pipeline::new(chain2, db.clone(), config.clone(), publisher2).expect("pipeline 2");
    pipeline2.seed_at(T0).await.expect("seed 2");
    let stats2 = pipeline2.run_cycle(T0).await.expect("cycle 2");
    assert_eq!(stats2.stale, 0);
    assert_eq!(stats2.ticks, 1);

    let volume: f64 = sqlx::query_scalar("SELECT volume FROM ticks WHERE ts = $1")
        .bind(T0)
        .fetch_one(db.pool())
        .await
        .expect("today tick row");
    assert_eq!(
        volume, 0.0,
        "前日停牌 volume=0 不得作为今日量基线（今日首样本 tick 增量应为 0）"
    );

    drop(pipeline2);
    test_db.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn b_same_day_restart_restores_volume_baseline_and_serial() {
    check_time_constants();
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let config = config_for();

    // pipeline#1：今日首样本累计量 100。
    let chain1 = chain_for(vec![Ok(vec![quote_data(T0, 3.20, 100.0)])]);
    let publisher1 = Publisher::new(&config).expect("publisher 1");
    let mut pipeline1 =
        Pipeline::new(chain1, db.clone(), config.clone(), publisher1).expect("pipeline 1");
    pipeline1.seed_at(T0).await.expect("seed 1");
    let stats1 = pipeline1.run_cycle(T0).await.expect("cycle 1");
    assert_eq!(stats1.stale, 0);
    assert_eq!(stats1.ticks, 1);
    drop(pipeline1);

    // pipeline#2：同一 CN 自然日重启；累计量 500 → 增量 500-100=400，serial 续接为 2。
    let t1 = T0 + MIN_MS;
    let chain2 = chain_for(vec![Ok(vec![quote_data(t1, 3.30, 500.0)])]);
    let publisher2 = Publisher::new(&config).expect("publisher 2");
    let mut pipeline2 =
        Pipeline::new(chain2, db.clone(), config.clone(), publisher2).expect("pipeline 2");
    pipeline2.seed_at(t1).await.expect("seed 2");
    let stats2 = pipeline2.run_cycle(t1).await.expect("cycle 2");
    assert_eq!(stats2.stale, 0);
    assert_eq!(stats2.ticks, 1);

    let row = sqlx::query("SELECT volume, serial FROM ticks WHERE ts = $1")
        .bind(t1)
        .fetch_one(db.pool())
        .await
        .expect("restarted tick row");
    let volume: f64 = row.get("volume");
    let serial: i64 = row.get("serial");
    assert_eq!(volume, 400.0, "同日重启应恢复量基线：500 - 100 = 400");
    assert_eq!(serial, 2, "同日重启 serial 应续接为 2");

    drop(pipeline2);
    test_db.cleanup().await;
}
