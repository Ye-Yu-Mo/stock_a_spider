//! M8 Part A red tests：`cycle_timeout` 可观测（`CycleProgress`/`TimeoutReport`/`CycleMetrics`）
//! 与取消语义（协作停止 + 硬取消兜底）契约。
//!
//! 契约来源：canonical `TODO-M8.md` §2 A-T1/A-T3。
//! 非 ignored 测试覆盖纯逻辑（报告计算、指标累计、原子写 JSON、phase 序列化）；
//! PG 集成测试用 `#[ignore = "requires PostgreSQL"]` 标记，需 `TEST_DATABASE_URL`。

#![allow(clippy::field_reassign_with_default)]

use market_protocol::v1::{Quote, Symbol};
use prost::Message as _;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use stock_a_spider::config::{Config, SymbolConfig};
use stock_a_spider::frame::Kind;
use stock_a_spider::metrics::{CycleMetrics, METRICS_SCHEMA, TimeoutMetrics};
use stock_a_spider::pipeline::{CyclePhase, CycleProgress, CycleStats, Pipeline, TimeoutReport};
use stock_a_spider::publisher::Publisher;
use stock_a_spider::shm::ShmReader;
use stock_a_spider::source::{FallbackChain, QuoteData, QuoteSource, SourceError};

mod support;
use support::TestDb;

/// 2026-08-28 09:30:00 +08:00（东八区）。
const T0: i64 = 1_787_880_600_000;

fn progress(
    phase: CyclePhase,
    total: usize,
    committed: usize,
    done: usize,
    in_flight: Option<&str>,
) -> CycleProgress {
    CycleProgress {
        phase,
        started_ms: 1_700_000_000_000,
        symbols_total: total,
        symbols_committed: committed,
        symbols_done: done,
        in_flight_symbol: in_flight.map(str::to_string),
    }
}

// ---------------------------------------------------------------------------
// 纯逻辑：CycleProgress::timeout_report / TimeoutReport
// ---------------------------------------------------------------------------

#[test]
fn timeout_report_fetch_phase_hard_cancel_has_zero_gaps() {
    let p = progress(CyclePhase::Fetch, 3, 0, 0, None);
    let report = p.timeout_report(4000, 4012, false);
    assert_eq!(
        report,
        TimeoutReport {
            phase: CyclePhase::Fetch,
            cooperative: false,
            cycle_timeout_ms: 4000,
            elapsed_ms: 4012,
            symbols_total: 3,
            symbols_committed: 0,
            symbols_done: 0,
            symbols_dropped: 3,
            pg_rows_dropped: 0,
            expected_serial_gaps: 0,
            inflight_symbol: None,
        }
    );
}

#[test]
fn timeout_report_persist_hard_cancel_inflight_is_exactly_one_gap() {
    // 第一个标的尚在 PG 事务中：SHM 帧已发、serial 已提交，PG 未提交。
    let p = progress(CyclePhase::Persist, 2, 1, 0, Some("600000"));
    let report = p.timeout_report(4000, 4001, false);
    assert_eq!(report.phase, CyclePhase::Persist);
    assert!(!report.cooperative);
    assert_eq!(report.cycle_timeout_ms, 4000);
    assert_eq!(report.elapsed_ms, 4001);
    assert_eq!(report.symbols_total, 2);
    assert_eq!(report.symbols_committed, 1);
    assert_eq!(report.symbols_done, 0);
    assert_eq!(report.symbols_dropped, 2);
    assert_eq!(report.pg_rows_dropped, 1);
    assert_eq!(report.expected_serial_gaps, 1);
    assert_eq!(report.inflight_symbol.as_deref(), Some("600000"));

    // 第一个标的已完成、第二个在途：仍恰好 1 个 gap，剩余 1 个标的被丢弃。
    let p = progress(CyclePhase::Persist, 2, 2, 1, Some("000001"));
    let report = p.timeout_report(4000, 4002, false);
    assert_eq!(report.symbols_dropped, 1);
    assert_eq!(report.pg_rows_dropped, 1);
    assert_eq!(report.expected_serial_gaps, 1);
    assert_eq!(report.inflight_symbol.as_deref(), Some("000001"));
}

#[test]
fn timeout_report_cooperative_stop_has_zero_gaps() {
    let p = progress(CyclePhase::Persist, 3, 1, 1, None);
    let report = p.timeout_report(4000, 4000, true);
    assert_eq!(report.phase, CyclePhase::Persist);
    assert!(report.cooperative);
    assert_eq!(report.symbols_total, 3);
    assert_eq!(report.symbols_committed, 1);
    assert_eq!(report.symbols_done, 1);
    assert_eq!(report.symbols_dropped, 2);
    assert_eq!(report.pg_rows_dropped, 0);
    assert_eq!(report.expected_serial_gaps, 0);
    assert_eq!(report.inflight_symbol, None);
}

#[test]
fn timeout_report_saturates_when_done_exceeds_committed_or_total() {
    // total < done → symbols_dropped saturating 到 0。
    let p = progress(CyclePhase::Persist, 1, 0, 2, None);
    let report = p.timeout_report(10, 20, false);
    assert_eq!(report.symbols_dropped, 0);
    assert_eq!(report.pg_rows_dropped, 0);
    assert_eq!(report.expected_serial_gaps, 0);

    // committed < done → pg_rows_dropped saturating 到 0。
    let p = progress(CyclePhase::Persist, 3, 1, 2, None);
    let report = p.timeout_report(10, 20, false);
    assert_eq!(report.symbols_dropped, 1);
    assert_eq!(report.pg_rows_dropped, 0);
    assert_eq!(report.expected_serial_gaps, 0);
}

#[test]
fn cycle_phase_and_progress_defaults_match_contract() {
    assert_eq!(CyclePhase::default(), CyclePhase::Idle);
    assert_eq!(CyclePhase::Idle, CyclePhase::default());

    let p = CycleProgress::default();
    assert_eq!(p.phase, CyclePhase::Idle);
    assert_eq!(p.started_ms, 0);
    assert_eq!(p.symbols_total, 0);
    assert_eq!(p.symbols_committed, 0);
    assert_eq!(p.symbols_done, 0);
    assert_eq!(p.in_flight_symbol, None);

    // 默认快照生成的超时报告等于 TimeoutReport::default()。
    assert_eq!(p.timeout_report(0, 0, false), TimeoutReport::default());

    // CycleStats 新增字段默认值（仍 Copy + Default + PartialEq + Eq）。
    let stats = CycleStats::default();
    assert!(!stats.timeout_stopped);
    assert_eq!(stats.symbols_skipped, 0);
    assert_eq!(stats, CycleStats::default());
}

// ---------------------------------------------------------------------------
// 纯逻辑：TimeoutMetrics / CycleMetrics
// ---------------------------------------------------------------------------

#[test]
fn timeout_metrics_phase_str_maps_all_phases() {
    assert_eq!(TimeoutMetrics::phase_str(CyclePhase::Fetch), "fetch");
    assert_eq!(TimeoutMetrics::phase_str(CyclePhase::Persist), "persist");
    assert_eq!(TimeoutMetrics::phase_str(CyclePhase::Idle), "idle");
}

#[test]
fn timeout_metrics_from_report_preserves_every_field() {
    let report = TimeoutReport {
        phase: CyclePhase::Persist,
        cooperative: false,
        cycle_timeout_ms: 4000,
        elapsed_ms: 4100,
        symbols_total: 5,
        symbols_committed: 3,
        symbols_done: 2,
        symbols_dropped: 3,
        pg_rows_dropped: 1,
        expected_serial_gaps: 1,
        inflight_symbol: Some("600000".into()),
    };
    let tm = TimeoutMetrics::from_report(1_234, &report);
    assert_eq!(
        tm,
        TimeoutMetrics {
            ts_ms: 1_234,
            phase: "persist".into(),
            cooperative: false,
            cycle_timeout_ms: 4000,
            elapsed_ms: 4100,
            symbols_total: 5,
            symbols_committed: 3,
            symbols_done: 2,
            symbols_dropped: 3,
            pg_rows_dropped: 1,
            expected_serial_gaps: 1,
            inflight_symbol: Some("600000".into()),
        }
    );

    let json = serde_json::to_value(&tm).expect("serialize TimeoutMetrics");
    assert_eq!(json["phase"], "persist");
    assert_eq!(json["ts_ms"], 1_234);
    assert_eq!(json["inflight_symbol"], "600000");
    let back: TimeoutMetrics = serde_json::from_value(json).expect("deserialize TimeoutMetrics");
    assert_eq!(back, tm);

    // Idle 阶段序列化为 "idle"。
    let idle = TimeoutMetrics::from_report(
        7,
        &TimeoutReport {
            phase: CyclePhase::Idle,
            ..TimeoutReport::default()
        },
    );
    assert_eq!(idle.phase, "idle");
    assert_eq!(idle.inflight_symbol, None);
    let fetch = TimeoutMetrics::from_report(
        8,
        &TimeoutReport {
            phase: CyclePhase::Fetch,
            ..TimeoutReport::default()
        },
    );
    assert_eq!(fetch.phase, "fetch");
}

#[test]
fn cycle_metrics_new_starts_zeroed_with_schema() {
    let m = CycleMetrics::new(1_000);
    assert_eq!(METRICS_SCHEMA, 1);
    assert_eq!(
        m,
        CycleMetrics {
            schema: METRICS_SCHEMA,
            started_at_ms: 1_000,
            updated_at_ms: 0,
            cycles_total: 0,
            cycles_ok: 0,
            cycles_failed: 0,
            cycles_timeout: 0,
            timeouts_fetch: 0,
            timeouts_persist: 0,
            cooperative_stops: 0,
            hard_cancels: 0,
            expected_serial_gaps: 0,
            last_timeout: None,
        }
    );
}

#[test]
fn cycle_metrics_record_ok_and_failed_update_counters_and_timestamp() {
    let mut m = CycleMetrics::new(1_000);

    m.record_cycle_ok(2_000);
    assert_eq!(m.cycles_total, 1);
    assert_eq!(m.cycles_ok, 1);
    assert_eq!(m.cycles_failed, 0);
    assert_eq!(m.cycles_timeout, 0);
    assert_eq!(m.updated_at_ms, 2_000);
    assert_eq!(m.started_at_ms, 1_000);
    assert_eq!(m.last_timeout, None);

    m.record_cycle_failed(3_000);
    assert_eq!(m.cycles_total, 2);
    assert_eq!(m.cycles_ok, 1);
    assert_eq!(m.cycles_failed, 1);
    assert_eq!(m.cycles_timeout, 0);
    assert_eq!(m.updated_at_ms, 3_000);
    assert_eq!(m.started_at_ms, 1_000);
    assert_eq!(m.last_timeout, None);
}

#[test]
fn cycle_metrics_record_timeout_accumulates_by_phase_and_cooperative() {
    let mut m = CycleMetrics::new(1_000);
    m.record_cycle_ok(2_000);

    let fetch_report = progress(CyclePhase::Fetch, 2, 0, 0, None).timeout_report(4000, 4005, false);
    m.record_timeout(10_000, &fetch_report);
    assert_eq!(m.cycles_total, 2);
    assert_eq!(m.cycles_ok, 1);
    assert_eq!(m.cycles_failed, 0);
    assert_eq!(m.cycles_timeout, 1);
    assert_eq!(m.timeouts_fetch, 1);
    assert_eq!(m.timeouts_persist, 0);
    assert_eq!(m.hard_cancels, 1);
    assert_eq!(m.cooperative_stops, 0);
    assert_eq!(m.expected_serial_gaps, 0);
    assert_eq!(m.updated_at_ms, 10_000);
    assert_eq!(
        m.last_timeout,
        Some(TimeoutMetrics::from_report(10_000, &fetch_report))
    );

    let persist_report =
        progress(CyclePhase::Persist, 2, 1, 0, Some("600000")).timeout_report(4000, 4001, false);
    m.record_timeout(20_000, &persist_report);
    assert_eq!(m.cycles_total, 3);
    assert_eq!(m.cycles_ok, 1);
    assert_eq!(m.cycles_timeout, 2);
    assert_eq!(m.timeouts_fetch, 1);
    assert_eq!(m.timeouts_persist, 1);
    assert_eq!(m.hard_cancels, 2);
    assert_eq!(m.cooperative_stops, 0);
    assert_eq!(m.expected_serial_gaps, 1);
    assert_eq!(m.updated_at_ms, 20_000);
    assert_eq!(
        m.last_timeout,
        Some(TimeoutMetrics::from_report(20_000, &persist_report))
    );

    let coop_report = progress(CyclePhase::Persist, 3, 1, 1, None).timeout_report(4000, 4002, true);
    m.record_timeout(30_000, &coop_report);
    assert_eq!(m.cycles_total, 4);
    assert_eq!(m.cycles_ok, 1);
    assert_eq!(m.cycles_failed, 0);
    assert_eq!(m.cycles_timeout, 3);
    assert_eq!(m.timeouts_fetch, 1);
    assert_eq!(m.timeouts_persist, 2);
    assert_eq!(m.hard_cancels, 2);
    assert_eq!(m.cooperative_stops, 1);
    assert_eq!(m.expected_serial_gaps, 1);
    assert_eq!(m.updated_at_ms, 30_000);
    assert_eq!(
        m.last_timeout,
        Some(TimeoutMetrics::from_report(30_000, &coop_report))
    );
}

// ---------------------------------------------------------------------------
// write_atomic + JSON 字段名
// ---------------------------------------------------------------------------

#[test]
fn write_atomic_creates_parents_roundtrips_json_and_leaves_no_tmp() {
    let dir = std::env::temp_dir().join(format!("spider_m8_metrics_atomic_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let path = dir.join("nested").join("cycle_metrics.json");

    let mut m = CycleMetrics::new(1_000);
    m.record_cycle_ok(2_000);
    let report =
        progress(CyclePhase::Persist, 1, 1, 0, Some("600000")).timeout_report(4000, 4001, false);
    m.record_timeout(3_000, &report);

    m.write_atomic(&path).expect("first write");
    assert!(path.exists(), "target file created");
    let tmp_path = PathBuf::from(format!("{}.tmp", path.display()));
    assert!(!tmp_path.exists(), "no .tmp residue after rename");

    let parent = path.parent().expect("parent dir");
    let mut names: Vec<String> = fs::read_dir(parent)
        .expect("read parent dir")
        .map(|entry| entry.expect("dir entry").file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, vec!["cycle_metrics.json".to_string()]);

    let raw = fs::read_to_string(&path).expect("read metrics file");
    let json: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    let obj = json.as_object().expect("JSON object");
    let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "cooperative_stops",
            "cycles_failed",
            "cycles_ok",
            "cycles_timeout",
            "cycles_total",
            "expected_serial_gaps",
            "hard_cancels",
            "last_timeout",
            "schema",
            "started_at_ms",
            "timeouts_fetch",
            "timeouts_persist",
            "updated_at_ms",
        ]
    );
    assert_eq!(json["schema"], 1);
    assert_eq!(json["started_at_ms"], 1_000);
    assert_eq!(json["updated_at_ms"], 3_000);
    assert_eq!(json["cycles_total"], 2);
    assert_eq!(json["cycles_ok"], 1);
    assert_eq!(json["cycles_failed"], 0);
    assert_eq!(json["cycles_timeout"], 1);
    assert_eq!(json["timeouts_fetch"], 0);
    assert_eq!(json["timeouts_persist"], 1);
    assert_eq!(json["cooperative_stops"], 0);
    assert_eq!(json["hard_cancels"], 1);
    assert_eq!(json["expected_serial_gaps"], 1);

    let last = json["last_timeout"]
        .as_object()
        .expect("last_timeout object");
    let mut last_keys: Vec<&str> = last.keys().map(String::as_str).collect();
    last_keys.sort_unstable();
    assert_eq!(
        last_keys,
        vec![
            "cooperative",
            "cycle_timeout_ms",
            "elapsed_ms",
            "expected_serial_gaps",
            "inflight_symbol",
            "pg_rows_dropped",
            "phase",
            "symbols_committed",
            "symbols_done",
            "symbols_dropped",
            "symbols_total",
            "ts_ms",
        ]
    );
    assert_eq!(last["ts_ms"], 3_000);
    assert_eq!(last["phase"], "persist");
    assert_eq!(last["cooperative"], false);
    assert_eq!(last["cycle_timeout_ms"], 4000);
    assert_eq!(last["elapsed_ms"], 4001);
    assert_eq!(last["symbols_total"], 1);
    assert_eq!(last["symbols_committed"], 1);
    assert_eq!(last["symbols_done"], 0);
    assert_eq!(last["symbols_dropped"], 1);
    assert_eq!(last["pg_rows_dropped"], 1);
    assert_eq!(last["expected_serial_gaps"], 1);
    assert_eq!(last["inflight_symbol"], "600000");

    let parsed: CycleMetrics = serde_json::from_str(&raw).expect("deserialize CycleMetrics");
    assert_eq!(parsed, m);

    // 覆盖写：内容更新为新快照，仍无 .tmp 残留。
    m.record_cycle_ok(4_000);
    m.write_atomic(&path).expect("overwrite");
    let parsed2: CycleMetrics =
        serde_json::from_str(&fs::read_to_string(&path).expect("read overwritten"))
            .expect("deserialize overwritten");
    assert_eq!(parsed2, m);
    assert_eq!(parsed2.cycles_ok, 2);
    assert_eq!(parsed2.cycles_total, 3);
    assert!(!tmp_path.exists(), "no .tmp residue after overwrite");
    let mut names2: Vec<String> = fs::read_dir(parent)
        .expect("read parent dir again")
        .map(|entry| entry.expect("dir entry").file_name().into_string().unwrap())
        .collect();
    names2.sort();
    assert_eq!(names2, vec!["cycle_metrics.json".to_string()]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn write_atomic_serializes_null_last_timeout_when_absent() {
    let dir = std::env::temp_dir().join(format!("spider_m8_metrics_null_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let path = dir.join("cycle_metrics.json");
    let m = CycleMetrics::new(42);

    m.write_atomic(&path).expect("write fresh metrics");
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read metrics"))
            .expect("valid JSON");
    assert!(
        json.get("last_timeout").is_some(),
        "last_timeout key must be present"
    );
    assert!(json["last_timeout"].is_null());
    assert_eq!(json["schema"], 1);
    assert_eq!(json["started_at_ms"], 42);
    assert_eq!(json["cycles_total"], 0);

    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// PG 集成测试（#[ignore = "requires PostgreSQL"]）
// ---------------------------------------------------------------------------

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

/// fetch 阶段永久挂起：模拟真实 cycle 在源请求上超时。
struct SlowSource;

impl QuoteSource for SlowSource {
    fn name(&self) -> &'static str {
        "slow"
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
        Box::pin(std::future::pending())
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
    let root = std::env::temp_dir().join(format!(
        "spider_m8_cycle_timeout_{name}_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    root
}

fn config_for(codes: &[&str], root: &Path) -> Config {
    let mut config = Config::default();
    config.watchlist = codes
        .iter()
        .map(|code| SymbolConfig {
            market: "A".into(),
            code: (*code).to_string(),
        })
        .collect();
    config.periods = vec!["1m".into()];
    config.shm.root = root.to_path_buf();
    config.shm.slot_count = 16;
    config.shm.slot_size = 2048;
    config
}

fn write_count(root: &Path, kind: Kind) -> u64 {
    ShmReader::open(root, kind)
        .expect("open shm reader")
        .header()
        .expect("read shm header")
        .write_count
}

async fn table_count(test_db: &TestDb, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(test_db.db.pool())
        .await
        .expect("count rows")
}

async fn cleanup(test_db: TestDb, root: PathBuf) {
    test_db.cleanup().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn fetch_phase_hard_cancel_leaves_no_frames_no_pg_and_zero_gaps() {
    let test_db = TestDb::connect().await;
    let root = fresh_root("fetch_hard_cancel");
    let config = config_for(&["560010"], &root);
    let chain = Arc::new(FallbackChain::new(vec![Box::new(SlowSource)]));
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline =
        Pipeline::new(chain, test_db.db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    assert_eq!(pipeline.progress(), CycleProgress::default());

    let result = tokio::time::timeout(
        Duration::from_millis(10),
        pipeline.run_cycle_until(T0, None),
    )
    .await;
    assert!(
        result.is_err(),
        "slow fetch must hit the outer hard timeout"
    );

    let progress = pipeline.progress();
    assert_eq!(progress.phase, CyclePhase::Fetch);
    assert_eq!(progress.started_ms, T0);
    assert_eq!(progress.symbols_total, 1);
    assert_eq!(progress.symbols_committed, 0);
    assert_eq!(progress.symbols_done, 0);
    assert_eq!(progress.in_flight_symbol, None);

    let report = progress.timeout_report(4000, 10, false);
    assert_eq!(report.phase, CyclePhase::Fetch);
    assert!(!report.cooperative);
    assert_eq!(report.symbols_total, 1);
    assert_eq!(report.symbols_committed, 0);
    assert_eq!(report.symbols_done, 0);
    assert_eq!(report.symbols_dropped, 1);
    assert_eq!(report.pg_rows_dropped, 0);
    assert_eq!(report.expected_serial_gaps, 0);
    assert_eq!(report.inflight_symbol, None);

    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        assert_eq!(
            write_count(&root, kind),
            0,
            "{kind} frames must not be written on fetch cancel"
        );
    }
    for table in ["ticks", "quotes", "klines"] {
        assert_eq!(
            table_count(&test_db, table).await,
            0,
            "{table} must stay empty on fetch cancel"
        );
    }

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn source_error_resets_phase_to_idle_without_frames_or_pg() {
    let test_db = TestDb::connect().await;
    let root = fresh_root("source_error");
    let config = config_for(&["560010"], &root);
    let chain = Arc::new(FallbackChain::new(vec![Box::new(FailingSource)]));
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline =
        Pipeline::new(chain, test_db.db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let err = pipeline
        .run_cycle_until(T0, None)
        .await
        .expect_err("source failure returns Err");
    assert!(
        matches!(err, stock_a_spider::pipeline::PipelineError::Source(_)),
        "got {err:?}"
    );

    let progress = pipeline.progress();
    assert_eq!(progress.phase, CyclePhase::Idle);
    assert_eq!(progress.started_ms, T0);
    assert_eq!(progress.symbols_total, 1);
    assert_eq!(progress.symbols_committed, 0);
    assert_eq!(progress.symbols_done, 0);
    assert_eq!(progress.in_flight_symbol, None);

    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        assert_eq!(write_count(&root, kind), 0);
    }
    for table in ["ticks", "quotes", "klines"] {
        assert_eq!(table_count(&test_db, table).await, 0);
    }

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn persist_phase_cooperative_stop_skips_in_flight_symbol_with_zero_gaps() {
    let test_db = TestDb::connect().await;
    let root = fresh_root("coop_stop");
    let config = config_for(&["560010"], &root);
    let values = Arc::new(Mutex::new(vec![Ok(vec![simple_quote_data(
        T0,
        3.208,
        132_886_000.0,
        428_272_326.0,
    )])]));
    let chain = Arc::new(FallbackChain::new(vec![Box::new(SequenceSource {
        values,
    })]));
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline =
        Pipeline::new(chain, test_db.db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let stats = pipeline
        .run_cycle_until(T0, Some(tokio::time::Instant::now()))
        .await
        .expect("cooperative stop returns Ok");
    assert!(stats.timeout_stopped);
    assert_eq!(stats.symbols_skipped, 1);
    assert_eq!(stats.quotes, 0);
    assert_eq!(stats.ticks, 0);
    assert_eq!(stats.klines, 0);
    assert_eq!(stats.frames_quote, 0);
    assert_eq!(stats.frames_tick, 0);
    assert_eq!(stats.frames_bar, 0);
    assert_eq!(stats.shm_errors, 0);
    assert_eq!(stats.db_failed, 0);

    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        assert_eq!(
            write_count(&root, kind),
            0,
            "{kind} frames must not be written at cooperative stop"
        );
    }
    for table in ["ticks", "quotes", "klines"] {
        assert_eq!(table_count(&test_db, table).await, 0);
    }

    let progress = pipeline.progress();
    assert_eq!(progress.phase, CyclePhase::Persist);
    assert_eq!(progress.started_ms, T0);
    assert_eq!(progress.symbols_total, 1);
    assert_eq!(progress.symbols_committed, 0);
    assert_eq!(progress.symbols_done, 0);
    assert_eq!(progress.in_flight_symbol, None);

    let report = progress.timeout_report(4000, 4000, true);
    assert_eq!(report.phase, CyclePhase::Persist);
    assert!(report.cooperative);
    assert_eq!(report.symbols_total, 1);
    assert_eq!(report.symbols_dropped, 1);
    assert_eq!(report.pg_rows_dropped, 0);
    assert_eq!(report.expected_serial_gaps, 0);
    assert_eq!(report.inflight_symbol, None);

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn cooperative_stop_counts_all_remaining_symbols() {
    let test_db = TestDb::connect().await;
    let root = fresh_root("coop_stop_two");
    let config = config_for(&["560010", "000001"], &root);
    let values = Arc::new(Mutex::new(vec![Ok(vec![
        simple_quote_data(T0, 3.208, 1_000.0, 3_208.0),
        simple_quote_data(T0, 10.5, 2_000.0, 21_000.0),
    ])]));
    let chain = Arc::new(FallbackChain::new(vec![Box::new(SequenceSource {
        values,
    })]));
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline =
        Pipeline::new(chain, test_db.db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let stats = pipeline
        .run_cycle_until(T0, Some(tokio::time::Instant::now()))
        .await
        .expect("cooperative stop returns Ok");
    assert!(stats.timeout_stopped);
    assert_eq!(stats.symbols_skipped, 2);
    assert_eq!(stats.quotes, 0);
    assert_eq!(stats.frames_quote, 0);
    assert_eq!(stats.frames_tick, 0);
    assert_eq!(stats.frames_bar, 0);

    let progress = pipeline.progress();
    assert_eq!(progress.phase, CyclePhase::Persist);
    assert_eq!(progress.symbols_total, 2);
    assert_eq!(progress.symbols_committed, 0);
    assert_eq!(progress.symbols_done, 0);
    assert_eq!(progress.in_flight_symbol, None);
    let report = progress.timeout_report(4000, 4000, true);
    assert_eq!(report.symbols_dropped, 2);
    assert_eq!(report.pg_rows_dropped, 0);
    assert_eq!(report.expected_serial_gaps, 0);

    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        assert_eq!(write_count(&root, kind), 0);
    }
    for table in ["ticks", "quotes", "klines"] {
        assert_eq!(table_count(&test_db, table).await, 0);
    }

    drop(pipeline);
    cleanup(test_db, root).await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn normal_cycle_with_future_deadline_matches_run_cycle_behavior() {
    let test_db = TestDb::connect().await;
    let root = fresh_root("normal_deadline");
    let config = config_for(&["560010"], &root);
    let values = Arc::new(Mutex::new(vec![Ok(vec![simple_quote_data(
        T0,
        3.208,
        132_886_000.0,
        428_272_326.0,
    )])]));
    let chain = Arc::new(FallbackChain::new(vec![Box::new(SequenceSource {
        values,
    })]));
    let publisher = Publisher::new(&config).expect("build publisher");
    let mut pipeline =
        Pipeline::new(chain, test_db.db.clone(), config, publisher).expect("pipeline");
    pipeline.seed_at(T0).await.expect("seed pipeline");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let stats = pipeline
        .run_cycle_until(T0, Some(deadline))
        .await
        .expect("cycle with future deadline");
    assert!(!stats.timeout_stopped);
    assert_eq!(stats.symbols_skipped, 0);
    assert_eq!(stats.quotes, 1);
    assert_eq!(stats.ticks, 1);
    // 首样本尚无已收口 kline；active bar 仍会发布并落库（见下方 frames/PG 断言）。
    assert_eq!(stats.klines, 0);
    assert_eq!(stats.snapshots, 0);
    assert_eq!(stats.frames_quote, 1);
    assert_eq!(stats.frames_tick, 1);
    assert_eq!(stats.frames_bar, 1);
    assert_eq!(stats.shm_errors, 0);
    assert_eq!(stats.db_failed, 0);
    assert_eq!(stats.stale, 0);

    let progress = pipeline.progress();
    assert_eq!(progress.phase, CyclePhase::Idle);
    assert_eq!(progress.in_flight_symbol, None);
    assert_eq!(progress.started_ms, T0);
    assert_eq!(progress.symbols_total, 1);
    assert_eq!(progress.symbols_committed, 1);
    assert_eq!(progress.symbols_done, 1);

    for kind in [Kind::Quote, Kind::Tick, Kind::Bar] {
        assert_eq!(write_count(&root, kind), 1, "{kind} frames published");
    }
    let tick_reader = ShmReader::open(&root, Kind::Tick).expect("open tick ring");
    let latest_tick = tick_reader
        .latest_by_symbol("SSE:560010")
        .expect("latest tick")
        .expect("tick frame present");
    let tick = stock_a_spider::frame::Tick::decode(latest_tick.payload.as_slice())
        .expect("decode tick payload");
    assert_eq!(tick.serial, 1);
    assert_eq!(latest_tick.header.seq, 1);

    for table in ["ticks", "quotes", "klines"] {
        assert_eq!(table_count(&test_db, table).await, 1, "{table} row written");
    }
    let serials: Vec<i64> = sqlx::query_scalar("SELECT serial FROM ticks ORDER BY serial")
        .fetch_all(test_db.db.pool())
        .await
        .expect("query tick serials");
    assert_eq!(serials, vec![1]);

    drop(pipeline);
    cleanup(test_db, root).await;
}
