//! M26 red tests（PG ignored）：重启跨分钟/跨日边界后，启动 seed 对上一归期 stale bar
//! 补发一次 `finalized=true` 帧（值取 PG 现有行；只读 PG；同进程/同 epoch 幂等）。
//!
//! 契约来源：`TODO-M26.md` §0 契约 1/3（口径 A，plan 确认：latest-only + rollover guard）：
//! - A 跨分钟边界重启：pipeline#1 在 09:30 写入 1m bar；pipeline#2 在 09:31:05 `seed_at`
//!   （无当前分钟行）→ 旧 09:30 bar 收到 1 帧 `finalized=true`，`bar_start_ms == T0`、
//!   `bar_close_ms == T0 + 60_000`、OHLCV == PG 行、`ts_recv_ms == now`；
//! - B 跨日边界重启：PG 预置昨日 D1 与昨日最后 M1；次日 09:25 `seed_at` → 各收到 1 帧
//!   `finalized=true`（值 == PG 行），不凭空创建今日 bar 行；
//! - C PG 行不丢/不重复：恢复前后 `klines` 行数/逐行值快照完全一致；两次不同 Publisher 重启后仍一致；
//! - D SHM 帧幂等：同进程重复 seed 不增帧；两次重启每 epoch 恰好 1 帧（不放大）；
//!   rollover guard：PG 同时有 stale(09:30) 与 current(09:31) 时 stale 不补发（恢复帧 0）；
//! - E 口径 A：PG 有今日 D1（current）与昨日 D1；`seed_at(今日 15:01)` 恢复帧 0（latest 为今日
//!   D1，昨日 D1 不进 stale / 被 guard 跳过），今日 D1 由 `finalize_day` 封口恰 1 帧无重复。
//!
//! red（当前实现）：`seed_at` 只按 `record.ts == expected` seed 当前 bar，stale 无恢复帧 →
//! A/B/C（恢复前置断言）/D1/D2 失败；D3/E 为 guard/无重复回归断言。

#![allow(clippy::field_reassign_with_default, clippy::too_many_arguments)]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use market_protocol::v1::{Kline, Market, Period, Quote, Symbol};
use prost::Message as _;
use sqlx::Row as _;
use stock_a_spider::config::{Config, SymbolConfig};
use stock_a_spider::db::Db;
use stock_a_spider::frame::{self, Frame, Kind};
use stock_a_spider::pipeline::Pipeline;
use stock_a_spider::publisher::Publisher;
use stock_a_spider::shm::{ShmError, ShmReader};
use stock_a_spider::source::{FallbackChain, QuoteData, QuoteSource, SourceError};
use stock_a_spider::symbol::symbol;

mod support;
use support::TestDb;

/// 2026-08-28 09:30:00 +08:00（分钟对齐）。
const T0: i64 = 1_787_880_600_000;
const MIN_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;
/// 2026-08-28 00:00:00 +08:00（CN 零点）。
const DAY_START: i64 = T0 - 34_200_000;
/// 2026-08-27 00:00:00 +08:00（前一日 CN 零点）。
const PREV_DAY_START: i64 = DAY_START - DAY_MS;
/// 前一日最后 1m bar 起点：2026-08-27 14:59:00 +08:00。
const PREV_LAST_M1: i64 = PREV_DAY_START + 14 * 3_600_000 + 59 * MIN_MS;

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

fn kline(
    period: Period,
    ts: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    amount: f64,
) -> Kline {
    Kline {
        ts: Some(ts),
        period: Some(period as i32),
        open: Some(open),
        high: Some(high),
        low: Some(low),
        close: Some(close),
        volume: Some(volume),
        amount: Some(amount),
        turnover: None,
        pre_close: None,
    }
}

fn fresh_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("spider_shm_m26_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn config_for(periods: &[&str], root: &Path) -> Config {
    let mut config = Config::default();
    config.watchlist = vec![SymbolConfig {
        market: "A".into(),
        code: "560010".into(),
    }];
    config.periods = periods.iter().map(|p| (*p).to_string()).collect();
    config.shm.enabled = true;
    config.shm.root = root.to_path_buf();
    config.shm.slot_count = 16;
    config.shm.slot_size = 2048;
    config
}

fn decode_bar(frame: &Frame) -> frame::Bar {
    frame::Bar::decode(frame.payload.as_slice()).expect("decode bar payload")
}

fn bar_frames(root: &Path) -> Vec<Frame> {
    ShmReader::open(root, Kind::Bar)
        .expect("open bar ring")
        .retained_frames()
        .expect("bar frames")
}

fn bar_write_count(root: &Path) -> u64 {
    ShmReader::open(root, Kind::Bar)
        .expect("open bar ring")
        .header()
        .expect("bar header")
        .write_count
}

fn e8(value: f64) -> i64 {
    (value * 1e8).round() as i64
}

fn qty(value: f64) -> i64 {
    value.round() as i64
}

/// 在帧集中按 (period, bar_start_ms) 找唯一一帧并断言其 finalized=true。
fn expect_finalized_bar(frames: &[Frame], period: Period, bar_start: i64) -> frame::Bar {
    let period_u32 = period as i32 as u32;
    let hits: Vec<frame::Bar> = frames
        .iter()
        .map(decode_bar)
        .filter(|bar| bar.period == period_u32 && bar.bar_start_ms == bar_start)
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "expected exactly one bar frame for {period:?} @ {bar_start}, got {} (all finalized: {:?})",
        hits.len(),
        frames
            .iter()
            .map(decode_bar)
            .map(|bar| (bar.period, bar.bar_start_ms, bar.finalized))
            .collect::<Vec<_>>()
    );
    assert!(
        hits[0].finalized,
        "bar frame {period:?} @ {bar_start} must be finalized=true"
    );
    hits[0].clone()
}

/// PG `klines` 行快照（用于 C 的行数/逐行值不变断言）。
#[derive(Debug, Clone, PartialEq)]
struct KlineRow {
    market: String,
    code: String,
    period: String,
    ts: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    amount: f64,
}

async fn snapshot_klines(db: &Db) -> Vec<KlineRow> {
    let rows = sqlx::query(
        "SELECT market, code, period, ts, open, high, low, close, volume, amount \
         FROM klines ORDER BY market, code, period, ts",
    )
    .fetch_all(db.pool())
    .await
    .expect("snapshot klines");
    rows.into_iter()
        .map(|row| KlineRow {
            market: row.get("market"),
            code: row.get("code"),
            period: row.get("period"),
            ts: row.get("ts"),
            open: row.get("open"),
            high: row.get("high"),
            low: row.get("low"),
            close: row.get("close"),
            volume: row.get("volume"),
            amount: row.get("amount"),
        })
        .collect()
}

async fn kline_count(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .expect("count klines")
}

async fn kline_row_values(db: &Db, period: &str, ts: i64) -> (f64, f64, f64, f64, f64, f64) {
    let row = sqlx::query(
        "SELECT open, high, low, close, volume, amount FROM klines \
         WHERE market = 'A' AND code = '560010' AND period = $1 AND ts = $2",
    )
    .bind(period)
    .bind(ts)
    .fetch_one(db.pool())
    .await
    .expect("kline row exists");
    (
        row.get("open"),
        row.get("high"),
        row.get("low"),
        row.get("close"),
        row.get("volume"),
        row.get("amount"),
    )
}

async fn finish(test_db: TestDb, roots: &[PathBuf]) {
    test_db.cleanup().await;
    for root in roots {
        let _ = std::fs::remove_dir_all(root);
    }
}

// ---------------------------------------------------------------------------
// A 跨分钟边界重启 → 旧 bar 收到 finalized=true
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn a_cross_minute_restart_finalizes_stale_previous_minute_bar() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("a_cross_minute");
    let config = config_for(&["1m"], &root);

    // pipeline#1：09:30 分钟内两个样本 → PG 写入 09:30 的 1m bar（active）。
    let chain1 = chain_for(vec![
        Ok(vec![simple_quote_data(T0, 3.20, 1_000.0, 3_200.0)]),
        Ok(vec![simple_quote_data(T0 + 20_000, 3.24, 1_500.0, 4_860.0)]),
    ]);
    let publisher1 = Publisher::new(&config).expect("publisher 1");
    let mut pipeline1 =
        Pipeline::new(chain1, db.clone(), config.clone(), publisher1).expect("pipeline 1");
    pipeline1.seed_at(T0 + 5_000).await.expect("seed 1");
    let stats1 = pipeline1.run_cycle(T0 + 5_000).await.expect("cycle 1a");
    assert_eq!(stats1.ticks, 1);
    let stats2 = pipeline1.run_cycle(T0 + 20_000).await.expect("cycle 1b");
    assert_eq!(stats2.ticks, 1);
    drop(pipeline1);

    let (pg_open, pg_high, pg_low, pg_close, pg_volume, pg_amount) =
        kline_row_values(db, "1m", T0).await;
    assert_eq!(
        (pg_open, pg_high, pg_low, pg_close, pg_volume, pg_amount),
        (3.20, 3.24, 3.20, 3.24, 500.0, 1_660.0),
        "PG 09:30 1m bar 值（pipeline#1 写入）"
    );
    assert_eq!(kline_count(db).await, 1);

    // pipeline#2：09:31:05 重启；PG 无 09:31 当前分钟行 → 09:30 为 stale → 补发 1 帧。
    let now = T0 + 65_000;
    let chain2 = chain_for(vec![]);
    let publisher2 = Publisher::new(&config).expect("publisher 2");
    let mut pipeline2 =
        Pipeline::new(chain2, db.clone(), config.clone(), publisher2).expect("pipeline 2");
    pipeline2.seed_at(now).await.expect("seed 2");

    let reader = ShmReader::open(&root, Kind::Bar).expect("open bar ring");
    let header = reader.header().expect("bar header");
    assert_eq!(header.epoch, 2, "pipeline#2 重启后为新 epoch 且清环");
    let frames = reader.retained_frames().expect("bar frames");
    assert_eq!(
        frames.len(),
        1,
        "重启后应补发且仅补发 1 帧 finalized=true（当前实现 0 帧 → red）"
    );

    let bar = expect_finalized_bar(&frames, Period::M1, T0);
    assert_eq!(bar.symbol, "SSE:560010");
    assert_eq!(bar.bar_start_ms, T0, "bar_start_ms == PG 行 ts");
    assert_eq!(
        bar.bar_close_ms,
        T0 + MIN_MS,
        "bar_close_ms == bar_start + 1m"
    );
    assert_eq!(bar.open_e8, e8(pg_open), "open 取 PG 行值");
    assert_eq!(bar.high_e8, e8(pg_high), "high 取 PG 行值");
    assert_eq!(bar.low_e8, e8(pg_low), "low 取 PG 行值");
    assert_eq!(bar.close_e8, e8(pg_close), "close 取 PG 行值");
    assert_eq!(bar.volume, qty(pg_volume), "volume 取 PG 行值");
    assert_eq!(bar.total_amount_e8, e8(pg_amount), "amount 取 PG 行值");
    let frame = frames
        .iter()
        .find(|f| decode_bar(f).bar_start_ms == T0)
        .expect("recovery frame");
    assert_eq!(frame.header.seq, 1, "新 epoch 首帧 seq=1");
    assert_eq!(frame.header.ts_exchange_ms, T0, "ts_exchange = bar start");
    assert_eq!(frame.header.ts_recv_ms, now, "ts_recv_ms = 注入时钟 now");

    // 恢复不写 PG、不建当前分钟行。
    assert_eq!(kline_count(db).await, 1, "恢复不得新增 PG 行");
    let current_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM klines WHERE period = '1m' AND ts = $1")
            .bind(T0 + MIN_MS)
            .fetch_one(db.pool())
            .await
            .expect("count current minute");
    assert_eq!(current_rows, 0, "不得凭空创建 09:31 bar 行");

    drop(pipeline2);
    finish(test_db, &[root]).await;
}

// ---------------------------------------------------------------------------
// B 跨日边界重启 → 前一日 D1 与最后 M1 各收到 finalized=true
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn b_cross_day_restart_finalizes_previous_day_d1_and_last_m1() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("b_cross_day");
    let config = config_for(&["1m", "1d"], &root);
    let sym = symbol(Market::A, "560010");

    // PG 预置：昨日 D1（3.20/3.25/3.19/3.22）与昨日最后 M1（14:59）。
    let d1_prev = kline(
        Period::D1,
        PREV_DAY_START,
        3.20,
        3.25,
        3.19,
        3.22,
        1_000_000.0,
        3_220_000.0,
    );
    let m1_prev = kline(
        Period::M1,
        PREV_LAST_M1,
        3.21,
        3.23,
        3.20,
        3.22,
        12_300.0,
        39_600.0,
    );
    db.upsert_kline(&sym, &d1_prev).await.expect("seed prev D1");
    db.upsert_kline(&sym, &m1_prev).await.expect("seed prev M1");
    let before = snapshot_klines(db).await;
    assert_eq!(before.len(), 2);

    // 次日 09:25 重启：无今日当前行 → D1 与 M1 均为 stale，各补发 1 帧。
    let now = DAY_START + 9 * 3_600_000 + 25 * MIN_MS;
    let chain = chain_for(vec![]);
    let publisher = Publisher::new(&config).expect("publisher");
    let mut pipeline =
        Pipeline::new(chain, db.clone(), config.clone(), publisher).expect("pipeline");
    pipeline.seed_at(now).await.expect("seed next day");

    let frames = bar_frames(&root);
    assert_eq!(
        frames.len(),
        2,
        "应补发 D1 + M1 共 2 帧 finalized=true（当前实现 0 帧 → red）"
    );

    let d1 = expect_finalized_bar(&frames, Period::D1, PREV_DAY_START);
    assert_eq!(d1.symbol, "SSE:560010");
    assert_eq!(d1.bar_start_ms, PREV_DAY_START);
    assert_eq!(
        d1.bar_close_ms,
        PREV_DAY_START + DAY_MS,
        "D1 bar_close_ms == 昨日零点 + 24h"
    );
    assert_eq!(d1.open_e8, e8(3.20));
    assert_eq!(d1.high_e8, e8(3.25));
    assert_eq!(d1.low_e8, e8(3.19));
    assert_eq!(d1.close_e8, e8(3.22));
    assert_eq!(d1.volume, qty(1_000_000.0));
    assert_eq!(d1.total_amount_e8, e8(3_220_000.0));
    let d1_frame = frames
        .iter()
        .find(|f| decode_bar(f).period == Period::D1 as i32 as u32)
        .expect("D1 frame");
    assert_eq!(d1_frame.header.ts_recv_ms, now, "D1 ts_recv_ms = now");

    let m1 = expect_finalized_bar(&frames, Period::M1, PREV_LAST_M1);
    assert_eq!(m1.bar_start_ms, PREV_LAST_M1);
    assert_eq!(m1.bar_close_ms, PREV_LAST_M1 + MIN_MS);
    assert_eq!(m1.open_e8, e8(3.21));
    assert_eq!(m1.high_e8, e8(3.23));
    assert_eq!(m1.low_e8, e8(3.20));
    assert_eq!(m1.close_e8, e8(3.22));
    assert_eq!(m1.volume, qty(12_300.0));
    assert_eq!(m1.total_amount_e8, e8(39_600.0));
    let m1_frame = frames
        .iter()
        .find(|f| decode_bar(f).period == Period::M1 as i32 as u32)
        .expect("M1 frame");
    assert_eq!(m1_frame.header.ts_recv_ms, now, "M1 ts_recv_ms = now");

    // 不凭空创建今日 bar 行；PG 快照不变。
    assert_eq!(snapshot_klines(db).await, before, "跨日恢复不得改 PG 行");
    let today_rows: i64 = sqlx::query_scalar("SELECT count(*) FROM klines WHERE ts >= $1")
        .bind(DAY_START)
        .fetch_one(db.pool())
        .await
        .expect("count today rows");
    assert_eq!(today_rows, 0, "不得凭空创建今日 bar 行");

    drop(pipeline);
    finish(test_db, &[root]).await;
}

// ---------------------------------------------------------------------------
// C PG 行不丢/不重复（count + 逐行值快照一致；两次不同 Publisher 重启）
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn c_recovery_keeps_pg_klines_snapshot_identical_across_restarts() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("c_pg_unchanged");
    let config = config_for(&["1m", "1d"], &root);
    let sym = symbol(Market::A, "560010");

    let d1_prev = kline(
        Period::D1,
        PREV_DAY_START,
        3.20,
        3.25,
        3.19,
        3.22,
        1_000_000.0,
        3_220_000.0,
    );
    let m1_prev = kline(
        Period::M1,
        PREV_LAST_M1,
        3.21,
        3.23,
        3.20,
        3.22,
        12_300.0,
        39_600.0,
    );
    db.upsert_kline(&sym, &d1_prev).await.expect("seed prev D1");
    db.upsert_kline(&sym, &m1_prev).await.expect("seed prev M1");

    let before = snapshot_klines(db).await;
    let count_before = kline_count(db).await;
    assert_eq!(before.len(), 2);
    assert_eq!(count_before, 2);

    // 第 1 次启动：恢复 2 帧（前置断言：确实发生恢复，red 失败点）。
    let chain1 = chain_for(vec![]);
    let publisher1 = Publisher::new(&config).expect("publisher 1");
    let mut pipeline1 =
        Pipeline::new(chain1, db.clone(), config.clone(), publisher1).expect("pipeline 1");
    pipeline1.seed_at(T0 + 65_000).await.expect("seed 1");
    let frames1 = bar_frames(&root);
    assert_eq!(
        frames1.len(),
        2,
        "第 1 次启动应恢复 2 帧 stale（D1 + M1；当前实现 0 帧 → red）"
    );
    assert!(frames1.iter().map(decode_bar).all(|bar| bar.finalized));
    assert_eq!(
        snapshot_klines(db).await,
        before,
        "第 1 次恢复后 PG 行数/逐行值必须与 seed 前完全一致"
    );
    assert_eq!(kline_count(db).await, count_before);
    drop(pipeline1);

    // 第 2 次启动（同 root 新 Publisher → 新 epoch 清环）：再次恢复 2 帧，PG 仍一致。
    let chain2 = chain_for(vec![]);
    let publisher2 = Publisher::new(&config).expect("publisher 2");
    let mut pipeline2 =
        Pipeline::new(chain2, db.clone(), config.clone(), publisher2).expect("pipeline 2");
    pipeline2.seed_at(T0 + 130_000).await.expect("seed 2");
    let frames2 = bar_frames(&root);
    assert_eq!(frames2.len(), 2, "第 2 次启动同样恢复 2 帧（新 epoch）");
    assert!(frames2.iter().map(decode_bar).all(|bar| bar.finalized));

    let after = snapshot_klines(db).await;
    assert_eq!(after, before, "两次重启后 PG 行数与逐行值必须仍完全一致");
    assert_eq!(kline_count(db).await, count_before);
    assert_eq!(after.len(), 2, "不得新增/重复 ts 行");
    // 无新 ts 行（今日/未来）；唯一 ts 仍为昨日 D1 与昨日 14:59 M1。
    assert!(
        after
            .iter()
            .all(|row| row.ts == PREV_DAY_START || row.ts == PREV_LAST_M1),
        "PG 行 ts 集合不得变化: {after:?}"
    );

    drop(pipeline2);
    finish(test_db, &[root]).await;
}

// ---------------------------------------------------------------------------
// D SHM 帧幂等
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn d1_same_process_reseed_does_not_duplicate_finalized_frame() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("d1_same_process");
    let root2 = fresh_root("d1_direct_publisher");
    let config = config_for(&["1m"], &root);
    let config2 = config_for(&["1m"], &root2);
    let sym = symbol(Market::A, "560010");

    // PG 预置 09:30 stale 1m 行（无 09:31 当前行）。
    let stale = kline(Period::M1, T0, 3.20, 3.24, 3.20, 3.24, 500.0, 1_660.0);
    db.upsert_kline(&sym, &stale).await.expect("seed stale M1");

    let now = T0 + 65_000;
    let chain = chain_for(vec![]);
    let publisher = Publisher::new(&config).expect("publisher");
    let mut pipeline =
        Pipeline::new(chain, db.clone(), config.clone(), publisher).expect("pipeline");
    pipeline.seed_at(now).await.expect("seed 1st");
    assert_eq!(
        bar_write_count(&root),
        1,
        "首次 seed 应补发 1 帧（当前实现 0 帧 → red）"
    );
    let first = expect_finalized_bar(&bar_frames(&root), Period::M1, T0);
    assert_eq!(first.close_e8, e8(3.24));

    // 同进程重复 seed（等价于再次恢复）：publisher 既有 finalized 集合去重，不增帧。
    pipeline.seed_at(now).await.expect("seed 2nd");
    assert_eq!(
        bar_write_count(&root),
        1,
        "同进程重复恢复不得增帧（同 epoch 去重）"
    );
    let frames = bar_frames(&root);
    assert_eq!(frames.len(), 1, "窗口内仍恰好 1 帧");
    let bar = decode_bar(&frames[0]);
    assert!(bar.finalized);
    assert_eq!(bar.bar_start_ms, T0);

    // 直接验证 publisher 幂等：第二次 publish_bar(finalized=true) 返回 written=false。
    let mut direct = Publisher::new(&config2).expect("direct publisher");
    let r1 = direct.publish_bar(&sym, &stale, true, now);
    assert!(r1.written && !r1.error, "首次 publish_bar 应写入: {r1:?}");
    let r2 = direct.publish_bar(&sym, &stale, true, now);
    assert!(
        !r2.written && !r2.error,
        "同 bar 再次 publish_bar(finalized=true) 应返回 written=false: {r2:?}"
    );
    assert_eq!(bar_frames(&root2).len(), 1, "直接发布窗口内该 bar 恰 1 帧");
    assert_eq!(bar_write_count(&root2), 1);

    drop(direct);
    drop(pipeline);
    finish(test_db, &[root, root2]).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn d2_each_restart_epoch_replays_at_most_one_finalized_frame() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("d2_restart_epochs");
    let config = config_for(&["1m"], &root);
    let sym = symbol(Market::A, "560010");

    let stale = kline(Period::M1, T0, 3.20, 3.24, 3.20, 3.24, 500.0, 1_660.0);
    db.upsert_kline(&sym, &stale).await.expect("seed stale M1");

    // epoch 1：Publisher#1 seed → 1 帧。
    let chain1 = chain_for(vec![]);
    let publisher1 = Publisher::new(&config).expect("publisher 1");
    let mut pipeline1 =
        Pipeline::new(chain1, db.clone(), config.clone(), publisher1).expect("pipeline 1");
    pipeline1.seed_at(T0 + 65_000).await.expect("seed epoch 1");
    let reader1 = ShmReader::open(&root, Kind::Bar).expect("reader epoch 1");
    assert_eq!(reader1.header().expect("header 1").epoch, 1);
    let frames1 = reader1.retained_frames().expect("frames 1");
    assert_eq!(frames1.len(), 1, "epoch 1 恰 1 帧（当前实现 0 帧 → red）");
    expect_finalized_bar(&frames1, Period::M1, T0);
    drop(reader1);
    drop(pipeline1);

    // epoch 2：Publisher#2（同 root 新 epoch 清环）seed → 1 帧（不随重启放大）。
    let chain2 = chain_for(vec![]);
    let publisher2 = Publisher::new(&config).expect("publisher 2");
    let mut pipeline2 =
        Pipeline::new(chain2, db.clone(), config.clone(), publisher2).expect("pipeline 2");
    pipeline2.seed_at(T0 + 125_000).await.expect("seed epoch 2");
    let reader2 = ShmReader::open(&root, Kind::Bar).expect("reader epoch 2");
    let header2 = reader2.header().expect("header 2");
    assert_eq!(header2.epoch, 2, "重启后 epoch=2");
    assert_eq!(header2.write_count, 1, "新 epoch 只计 1 帧");
    let frames2 = reader2.retained_frames().expect("frames 2");
    assert_eq!(frames2.len(), 1, "epoch 2 恰 1 帧，不放大");
    expect_finalized_bar(&frames2, Period::M1, T0);
    drop(pipeline2);

    // epoch 3：再次重启（第二次重启）→ 新 epoch 仍恰 1 帧。
    let chain3 = chain_for(vec![]);
    let publisher3 = Publisher::new(&config).expect("publisher 3");
    match reader2.retained_frames() {
        Err(ShmError::Stale { opened, current }) => {
            assert_eq!((opened, current), (2, 3), "旧 epoch reader 应 Stale (2→3)");
        }
        other => panic!("expected Stale after restart, got {other:?}"),
    }
    let mut pipeline3 =
        Pipeline::new(chain3, db.clone(), config.clone(), publisher3).expect("pipeline 3");
    pipeline3.seed_at(T0 + 185_000).await.expect("seed epoch 3");
    let reader3 = ShmReader::open(&root, Kind::Bar).expect("reader epoch 3");
    let header3 = reader3.header().expect("header 3");
    assert_eq!(header3.epoch, 3, "第二次重启后 epoch=3");
    assert_eq!(header3.write_count, 1, "epoch 3 只计 1 帧");
    let frames3 = reader3.retained_frames().expect("frames 3");
    assert_eq!(frames3.len(), 1, "epoch 3 恰 1 帧，不随重启次数放大");
    expect_finalized_bar(&frames3, Period::M1, T0);

    drop(reader2);
    drop(reader3);
    drop(pipeline3);
    finish(test_db, &[root]).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn d3_rollover_guard_skips_stale_when_current_bar_exists() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("d3_rollover_guard");
    let config = config_for(&["1m"], &root);
    let sym = symbol(Market::A, "560010");

    // PG 同时有 stale（09:30）与 current（09:31）1m 行。
    let stale = kline(Period::M1, T0, 3.20, 3.24, 3.20, 3.24, 500.0, 1_660.0);
    let current = kline(
        Period::M1,
        T0 + MIN_MS,
        3.20,
        3.25,
        3.19,
        3.22,
        100.0,
        320.0,
    );
    db.upsert_kline(&sym, &stale).await.expect("seed stale M1");
    db.upsert_kline(&sym, &current)
        .await
        .expect("seed current M1");

    // seed_at(09:31:05)：current 被 seed，stale 被 rollover guard 跳过（恢复帧 0）。
    let now = T0 + 65_000;
    let chain = chain_for(vec![Ok(vec![simple_quote_data(
        T0 + 70_000,
        3.30,
        600.0,
        1_980.0,
    )])]);
    let publisher = Publisher::new(&config).expect("publisher");
    let mut pipeline =
        Pipeline::new(chain, db.clone(), config.clone(), publisher).expect("pipeline");
    pipeline.seed_at(now).await.expect("seed");
    assert_eq!(
        bar_write_count(&root),
        0,
        "有 current 行时 rollover guard 必须跳过 stale：恢复帧数 == 0"
    );
    assert!(bar_frames(&root).is_empty(), "seed_at 后不得有任何恢复帧");

    // 证实 current 09:31 bar 确实被 seed 为 active：下一样本沿用其 OHLCV 继续更新。
    let stats = pipeline.run_cycle(T0 + 70_000).await.expect("cycle");
    assert_eq!(stats.stale, 0);
    assert_eq!(stats.ticks, 1);
    let frames = bar_frames(&root);
    assert_eq!(frames.len(), 1, "cycle 只发 1 帧 active bar");
    let bar = decode_bar(&frames[0]);
    assert_eq!(bar.bar_start_ms, T0 + MIN_MS);
    assert!(!bar.finalized, "active bar 必须 finalized=false");
    assert_eq!(bar.open_e8, e8(3.20), "沿用 PG seed 的 open");
    assert_eq!(bar.high_e8, e8(3.30), "seed bar 被新样本更新 high");
    assert_eq!(bar.low_e8, e8(3.19), "沿用 PG seed 的 low");
    assert_eq!(bar.close_e8, e8(3.30));
    assert_eq!(
        bar.volume,
        qty(100.0),
        "seed 后增量继续累计在既有 volume 上"
    );
    assert_eq!(bar.total_amount_e8, e8(320.0));
    assert!(
        frames.iter().map(decode_bar).all(|bar| !bar.finalized),
        "不得出现 finalized=true 恢复帧"
    );

    // PG：两行都在；09:31 行被 cycle 更新（open 沿用 seeded 值），无 09:30 补帧痕迹。
    assert_eq!(kline_count(db).await, 2);
    let (open, high, low, close, volume, amount) = kline_row_values(db, "1m", T0 + MIN_MS).await;
    assert_eq!(open, 3.20);
    assert_eq!(high, 3.30);
    assert_eq!(low, 3.19);
    assert_eq!(close, 3.30);
    assert_eq!(volume, 100.0);
    assert_eq!(amount, 320.0);
    let (s_open, s_high, s_low, s_close, s_volume, s_amount) = kline_row_values(db, "1m", T0).await;
    assert_eq!(
        (s_open, s_high, s_low, s_close, s_volume, s_amount),
        (3.20, 3.24, 3.20, 3.24, 500.0, 1_660.0),
        "stale 行未被改动"
    );

    drop(pipeline);
    finish(test_db, &[root]).await;
}

// ---------------------------------------------------------------------------
// E 当前 D1 seeded 后由 finalize_day 封口（口径 A：不重叠）
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn e_current_d1_seeded_then_finalize_day_emits_exactly_one_frame() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let root = fresh_root("e_current_d1_finalize");
    let config = config_for(&["1d"], &root);
    let sym = symbol(Market::A, "560010");

    // PG 预置昨日 D1 与今日 D1（今日行是 latest → current；口径 A：恢复帧 0）。
    let d1_prev = kline(
        Period::D1,
        PREV_DAY_START,
        3.20,
        3.25,
        3.19,
        3.22,
        1_000_000.0,
        3_220_000.0,
    );
    let d1_today = kline(
        Period::D1,
        DAY_START,
        3.22,
        3.30,
        3.21,
        3.28,
        500_000.0,
        1_640_000.0,
    );
    db.upsert_kline(&sym, &d1_prev).await.expect("seed prev D1");
    db.upsert_kline(&sym, &d1_today)
        .await
        .expect("seed today D1");

    // 今日 15:01 重启：latest_kline 为今日 D1 == expected → current seeded；恢复帧 0。
    let now = DAY_START + 15 * 3_600_000 + MIN_MS;
    let chain = chain_for(vec![]);
    let publisher = Publisher::new(&config).expect("publisher");
    let mut pipeline =
        Pipeline::new(chain, db.clone(), config.clone(), publisher).expect("pipeline");
    pipeline.seed_at(now).await.expect("seed");
    assert_eq!(
        bar_write_count(&root),
        0,
        "今日 D1 为 current 时不得补发恢复帧（口径 A：昨日 D1 不再进 stale/被 guard 跳过）"
    );
    assert!(bar_frames(&root).is_empty());

    // 收盘 finalize_day(今日零点)：今日 D1 由既有路径封口恰 1 帧。
    let finalized = pipeline
        .finalize_day(DAY_START)
        .await
        .expect("finalize_day");
    assert_eq!(finalized, 1, "finalize_day 应封口今日 D1 恰 1 个 bar");
    let frames = bar_frames(&root);
    assert_eq!(frames.len(), 1, "今日 D1 finalized=true 恰 1 帧");
    let today = expect_finalized_bar(&frames, Period::D1, DAY_START);
    assert_eq!(today.bar_close_ms, DAY_START + DAY_MS);
    assert_eq!(today.open_e8, e8(3.22));
    assert_eq!(today.high_e8, e8(3.30));
    assert_eq!(today.low_e8, e8(3.21));
    assert_eq!(today.close_e8, e8(3.28));
    assert_eq!(today.volume, qty(500_000.0));
    assert_eq!(today.total_amount_e8, e8(1_640_000.0));
    assert!(
        frames
            .iter()
            .map(decode_bar)
            .all(|bar| bar.bar_start_ms != PREV_DAY_START),
        "昨日 D1 不得被恢复补帧（口径 A）"
    );

    // 同一 / 重复 finalize_day：不重复发帧。
    let again = pipeline
        .finalize_day(DAY_START)
        .await
        .expect("finalize_day again");
    assert_eq!(again, 0, "重复 finalize_day 不产生新封口");
    let frames_after = bar_frames(&root);
    assert_eq!(frames_after.len(), 1, "同 bar 无重复帧");
    let today_finalized = frames_after
        .iter()
        .map(decode_bar)
        .filter(|bar| bar.bar_start_ms == DAY_START && bar.finalized)
        .count();
    assert_eq!(today_finalized, 1, "今日 D1 finalized=true 帧数 == 1");

    // PG：两行都在（昨日 D1 未动；今日 D1 值不变）。
    assert_eq!(kline_count(db).await, 2);
    assert_eq!(
        kline_row_values(db, "1d", PREV_DAY_START).await,
        (3.20, 3.25, 3.19, 3.22, 1_000_000.0, 3_220_000.0),
        "昨日 D1 行不变"
    );
    assert_eq!(
        kline_row_values(db, "1d", DAY_START).await,
        (3.22, 3.30, 3.21, 3.28, 500_000.0, 1_640_000.0),
        "今日 D1 行值不变"
    );

    drop(pipeline);
    finish(test_db, &[root]).await;
}
