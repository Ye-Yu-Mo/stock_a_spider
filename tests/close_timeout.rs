//! M19（P1 #4）：Close 分支超时与 never-returning DB 下的主循环重试（非 PG，red）。
//!
//! 契约见 TODO-M19.md §0：
//! - `stock_a_spider::pipeline::{CloseStep, run_close_step}` 三态语义
//!   （`Done(v)` / `Failed(msg)` / `TimedOut`，超时 drop future）；
//! - 主循环 Close 分支按轮用 `run_close_step` 包装 finalize/retention：前两轮 DB stub
//!   永不返回只超时、不 mark；第三轮 `Ok` 才 `mark_finalize_success`；超时后
//!   `next_action` 仍返回 `Close{finalize_due: true, ..}` 以便下轮重试；
//! - 配置默认值 / TOML 解析 / `validate()`（> 0）/ `reload_from_path`
//!   （`close_task_timeout_ms` 生效，`[psql]` 结构参数保留旧值）。

#![allow(clippy::field_reassign_with_default)]

use chrono::NaiveDate;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use stock_a_spider::config::{Config, ConfigError, TradingHours};
use stock_a_spider::db::RetentionStats;
use stock_a_spider::pipeline::{CloseStep, PipelineError, run_close_step};
use stock_a_spider::scheduler::{LoopAction, TradingSession};
use stock_a_spider::source::SourceError;

#[tokio::test]
async fn run_close_step_returns_timed_out_for_pending_future() {
    let started = Instant::now();
    let step: CloseStep<usize> = run_close_step(
        Duration::from_millis(50),
        std::future::pending::<Result<usize, PipelineError>>(),
    )
    .await;
    assert_eq!(step, CloseStep::TimedOut);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "超时后应立即返回，实际耗时 {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn run_close_step_returns_done_for_ready_ok() {
    let step: CloseStep<usize> =
        run_close_step(Duration::from_millis(50), std::future::ready(Ok(7))).await;
    assert_eq!(step, CloseStep::Done(7));
}

#[tokio::test]
async fn run_close_step_returns_failed_with_original_message() {
    let step: CloseStep<usize> = run_close_step(
        Duration::from_millis(50),
        std::future::ready(Err(PipelineError::Source(SourceError::Unavailable(
            "x".into(),
        )))),
    )
    .await;
    match step {
        CloseStep::Failed(msg) => assert!(msg.contains('x'), "error message lost: {msg}"),
        other => panic!("expected Failed, got {other:?}"),
    }
}

/// 按 main.rs Close 分支语义驱动：never-returning DB stub 前两轮只超时，不 mark；
/// 第三轮就绪 `Ok(1)` 才 `mark_finalize_success`；整个驱动在 2s 内推进完。
#[tokio::test]
async fn never_returning_db_stub_retries_close_until_done() {
    // 2026-08-28 是周五；15:05 处于收盘后、非交易时段。
    let day = NaiveDate::from_ymd_opt(2026, 8, 28).expect("valid date");
    let close_time = day.and_hms_opt(15, 5, 0).expect("valid time");
    let hours = TradingHours::default();
    let per_round_timeout = Duration::from_millis(50);
    let poll_interval = Duration::from_millis(10);

    let mut session = TradingSession::default();
    let mut finalize_timed_out = 0usize;
    let mut finalize_done = 0usize;
    let started = Instant::now();

    for round in 0..3 {
        // finalize：前两轮 DB stub 永不返回（pending），第三轮就绪。
        let step = if round < 2 {
            run_close_step(
                per_round_timeout,
                std::future::pending::<Result<usize, PipelineError>>(),
            )
            .await
        } else {
            run_close_step(
                per_round_timeout,
                std::future::ready(Ok::<usize, PipelineError>(1)),
            )
            .await
        };
        match step {
            CloseStep::Done(_) => {
                finalize_done += 1;
                session.mark_finalize_success(day);
            }
            CloseStep::TimedOut => finalize_timed_out += 1,
            CloseStep::Failed(err) => panic!("unexpected finalize failure: {err}"),
        }

        // retention：与主循环一致同样包 run_close_step；默认停用返回 Ok(None) 并 mark。
        let retention = run_close_step(
            per_round_timeout,
            std::future::ready(Ok::<Option<RetentionStats>, PipelineError>(None)),
        )
        .await;
        assert_eq!(retention, CloseStep::Done(None));
        session.mark_retention_success(day);

        if round < 2 {
            assert!(
                session.close_tasks_pending(day),
                "第 {} 轮超时后 finalize 仍应待办",
                round + 1
            );
            match session.next_action(close_time, &hours, &[]) {
                LoopAction::Close {
                    day: action_day,
                    finalize_due,
                    ..
                } => {
                    assert_eq!(action_day, day);
                    assert!(finalize_due, "超时后 next_action 仍应要求 finalize 重试");
                }
                other => panic!("expected Close retry, got {other:?}"),
            }
            // 模拟 main.rs：有待办时按 poll_interval 小睡后进入下一轮重试。
            tokio::time::sleep(poll_interval).await;
        } else {
            assert!(
                !session.close_tasks_pending(day),
                "Done 后收盘任务应全部完成"
            );
        }
    }

    assert_eq!(finalize_timed_out, 2);
    assert_eq!(finalize_done, 1);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "3 轮 Close 重试应在 2s 内推进完，实际 {:?}",
        started.elapsed()
    );
}

#[test]
fn config_defaults_include_close_and_psql_timeouts() {
    let cfg = Config::default();
    assert_eq!(cfg.close_task_timeout_ms, 30_000);
    assert_eq!(cfg.psql.acquire_timeout_ms, 5_000);
    assert_eq!(cfg.psql.statement_timeout_ms, 10_000);
}

/// 环境变量是进程级共享状态：本文件涉及配置读写的测试串行并恢复。
static ENV_LOCK: Mutex<()> = Mutex::new(());

const ENV_KEYS: &[&str] = &[
    "SPIDER_CONFIG",
    "SPIDER_PSQL_DSN",
    "SPIDER_POLL_INTERVAL_SECS",
    "SPIDER_SOURCE_TIMEOUT_MS",
    "SPIDER_CYCLE_TIMEOUT_MS",
    "SPIDER_SHM_ENABLED",
    "SPIDER_SHM_ROOT",
    "SPIDER_SHM_SLOT_COUNT",
    "SPIDER_SHM_SLOT_SIZE",
    "SPIDER_METRICS_PATH",
    "SPIDER_CLOSE_TASK_TIMEOUT_MS",
    "SPIDER_PSQL_ACQUIRE_TIMEOUT_MS",
    "SPIDER_PSQL_STATEMENT_TIMEOUT_MS",
];

fn env_lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// 进入测试时清空相关 SPIDER_* 环境变量，Drop 时恢复原值。
struct EnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl EnvGuard {
    fn clear() -> Self {
        let saved = ENV_KEYS
            .iter()
            .map(|key| (*key, env::var_os(key)))
            .collect();
        for key in ENV_KEYS {
            // SAFETY: 本文件所有配置测试都持有 ENV_LOCK，且集成测试各自是独立进程。
            unsafe { env::remove_var(key) };
        }
        Self { saved }
    }

    fn set(&self, key: &'static str, value: &str) {
        assert!(ENV_KEYS.contains(&key), "unexpected env key {key}");
        // SAFETY: 同 EnvGuard::clear：调用方持有 ENV_LOCK。
        unsafe { env::set_var(key, value) };
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in &self.saved {
            // SAFETY: 同 EnvGuard::clear：调用方持有 ENV_LOCK。
            match value {
                Some(value) => unsafe { env::set_var(key, value) },
                None => unsafe { env::remove_var(key) },
            }
        }
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("spider_cfg_m19_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp config dir");
    dir
}

fn write_config(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("config.toml");
    fs::write(&path, body).expect("write config");
    path
}

#[test]
fn parses_close_and_psql_timeouts_from_toml() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("toml_timeouts");
    let path = write_config(
        &dir,
        r#"
close_task_timeout_ms = 12345

[psql]
acquire_timeout_ms = 2345
statement_timeout_ms = 6789
"#,
    );

    let cfg = Config::load_from_path(path.to_str().unwrap()).expect("load config");
    assert_eq!(cfg.close_task_timeout_ms, 12345);
    assert_eq!(cfg.psql.acquire_timeout_ms, 2345);
    assert_eq!(cfg.psql.statement_timeout_ms, 6789);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn validate_rejects_zero_timeouts() {
    let zero_close = Config {
        close_task_timeout_ms: 0,
        ..Config::default()
    };
    assert!(matches!(
        zero_close.validate(),
        Err(ConfigError::Invalid(_))
    ));

    let mut zero_acquire = Config::default();
    zero_acquire.psql.acquire_timeout_ms = 0;
    assert!(matches!(
        zero_acquire.validate(),
        Err(ConfigError::Invalid(_))
    ));

    let mut zero_statement = Config::default();
    zero_statement.psql.statement_timeout_ms = 0;
    assert!(matches!(
        zero_statement.validate(),
        Err(ConfigError::Invalid(_))
    ));

    assert!(Config::default().validate().is_ok());
}

#[test]
fn env_overrides_close_task_timeout_ms() {
    let _lock = env_lock();
    let env = EnvGuard::clear();
    let dir = temp_dir("env_close_timeout");
    let path = write_config(&dir, "close_task_timeout_ms = 12000\n");
    env.set("SPIDER_CLOSE_TASK_TIMEOUT_MS", "4321");

    let cfg = Config::load_from_path(path.to_str().unwrap()).expect("load config");
    assert_eq!(cfg.close_task_timeout_ms, 4321);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reload_applies_close_timeout_but_keeps_structural_psql_timeouts() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("reload_timeouts");
    let path = write_config(
        &dir,
        r#"
close_task_timeout_ms = 10000

[psql]
acquire_timeout_ms = 2000
statement_timeout_ms = 3000
"#,
    );
    let path_str = path.to_str().unwrap().to_string();
    let mut cfg = Config::load_from_path(&path_str).expect("load initial config");
    assert_eq!(cfg.close_task_timeout_ms, 10000);
    assert_eq!(cfg.psql.acquire_timeout_ms, 2000);
    assert_eq!(cfg.psql.statement_timeout_ms, 3000);

    write_config(
        &dir,
        r#"
close_task_timeout_ms = 60000

[psql]
acquire_timeout_ms = 4000
statement_timeout_ms = 5000
"#,
    );
    cfg.reload_from_path(&path_str).expect("valid hot reload");

    // 安全运行参数立即生效。
    assert_eq!(cfg.close_task_timeout_ms, 60000);
    // psql 结构参数（含池/语句超时）需重启：保留旧值。
    assert_eq!(cfg.psql.acquire_timeout_ms, 2000);
    assert_eq!(cfg.psql.statement_timeout_ms, 3000);
    let _ = fs::remove_dir_all(&dir);
}
