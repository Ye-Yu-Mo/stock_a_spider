//! `stock_a_spider` 二进制入口：配置 → DB → 三源 failover → 聚合 → 统一帧 SHM + PG 单写 → 主循环。

use chrono::{FixedOffset, NaiveDate, NaiveDateTime, TimeZone};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use stock_a_spider::config::Config;
use stock_a_spider::db::Db;
use stock_a_spider::metrics::{CycleMetrics, TimeoutMetrics};
use stock_a_spider::pipeline::{CloseStep, Pipeline, TimeoutReport, run_close_step};
use stock_a_spider::publisher::Publisher;
use stock_a_spider::scheduler::{
    IDLE_WAIT_SEGMENT, LoopAction, TradingSession, cn_now, idle_wait_duration,
};
use stock_a_spider::source::{EastmoneySource, FallbackChain, SinaSource, TencentSource};

fn day_start_epoch_ms(day: NaiveDate) -> i64 {
    let tz = FixedOffset::east_opt(8 * 3600).expect("+08:00 offset valid");
    let midnight = day.and_hms_opt(0, 0, 0).expect("midnight is valid");
    tz.from_local_datetime(&midnight)
        .single()
        .expect("midnight maps to exactly one timestamp")
        .timestamp_millis()
}

fn config_mtime(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
}

fn log_cycle_timeout(report: &TimeoutReport, timeouts_total: u64) {
    tracing::warn!(
        kind = "cycle_timeout",
        phase = TimeoutMetrics::phase_str(report.phase),
        cooperative = report.cooperative,
        cycle_timeout_ms = report.cycle_timeout_ms,
        elapsed_ms = report.elapsed_ms,
        symbols_total = report.symbols_total,
        symbols_committed = report.symbols_committed,
        symbols_done = report.symbols_done,
        symbols_dropped = report.symbols_dropped,
        pg_rows_dropped = report.pg_rows_dropped,
        expected_serial_gaps = report.expected_serial_gaps,
        inflight_symbol = report.inflight_symbol.as_deref().unwrap_or(""),
        timeouts_total = timeouts_total,
        "cycle 超时，跳过本周期"
    );
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let config_path = std::env::var("SPIDER_CONFIG").unwrap_or_else(|_| "config.toml".to_string());
    let mut config = Config::load()?;
    tracing::info!(
        watchlist = config.watchlist.len(),
        poll_interval_secs = config.poll_interval_secs,
        source_timeout_ms = config.source_timeout_ms,
        cycle_timeout_ms = config.cycle_timeout_ms,
        shm_enabled = config.shm.enabled,
        shm_root = %config.shm.root.display(),
        metrics_path = %config.metrics_path,
        legacy_retention_enabled = config.legacy_retention_enabled,
        "加载配置"
    );
    if config.holidays.is_empty() {
        tracing::warn!("holidays 为空，节假日只靠陈旧行情保护，建议维护交易日历");
    }
    tracing::warn!(
        keep_ticks_days = config.keep_ticks_days,
        keep_klines_days = config.keep_klines_days,
        "keep_ticks_days/keep_klines_days 已弃用；7 天清理归 market_data pg_retention\
         （legacy_retention_enabled 默认 false）"
    );

    let db = Db::connect_with_timeouts(
        &config.psql.dsn,
        Duration::from_millis(config.psql.acquire_timeout_ms),
        Duration::from_millis(config.psql.statement_timeout_ms),
    )
    .await?;
    db.migrate().await?;
    let symbols = config.to_symbols()?;
    db.upsert_symbols(&symbols).await?;
    tracing::info!("psql 连接与迁移完成");

    let chain = Arc::new(
        FallbackChain::new(vec![
            Box::new(TencentSource::new(config.tencent_base_url.clone())),
            Box::new(SinaSource::new(config.sina_base_url.clone())),
            Box::new(EastmoneySource::new(config.eastmoney_base_url.clone())),
        ])
        .with_source_timeout(Duration::from_millis(config.source_timeout_ms)),
    );

    let publisher = Publisher::new(&config)?;
    tracing::info!(
        shm_enabled = config.shm.enabled,
        shm_root = %publisher.root().display(),
        "SHM 发布器初始化完成"
    );

    let mut pipeline = Pipeline::new(chain, db.clone(), config.clone(), publisher)?;
    pipeline.seed().await?;
    tracing::info!("spider 管道启动完成");

    let mut metrics = CycleMetrics::new(chrono::Utc::now().timestamp_millis());
    let mut session = TradingSession::default();
    // 全 stale 限频：节假日会持续全 stale，不能每秒刷日志。
    let mut stale_streak: u32 = 0;
    let mut stale_warned = false;
    let mut last_config_mtime = config_mtime(&config_path);
    // 待机日志降噪：同一 next 只记一次 info。
    let mut idle_logged_next: Option<NaiveDateTime> = None;

    loop {
        // D25 热更新：按 mtime 重读配置；解析/校验失败保留旧值 + warn。
        if let Some(mtime) = config_mtime(&config_path)
            && last_config_mtime != Some(mtime)
        {
            match config.reload_from_path(&config_path) {
                Ok(()) => {
                    pipeline.apply_runtime_config(&config);
                    tracing::info!(
                        poll_interval_secs = config.poll_interval_secs,
                        cycle_timeout_ms = config.cycle_timeout_ms,
                        shm_enabled = config.shm.enabled,
                        legacy_retention_enabled = config.legacy_retention_enabled,
                        "配置热更新生效"
                    );
                }
                Err(err) => {
                    tracing::warn!(error = %err, "配置热更新失败，整体保留旧值");
                }
            }
            last_config_mtime = Some(mtime);
        }

        let poll_interval = Duration::from_secs(config.poll_interval_secs.max(1));
        let now = cn_now();
        match session.next_action(now, &config.trading_hours, &config.holidays) {
            LoopAction::RunCycle => {
                let cycle_timeout_ms = config.cycle_timeout_ms;
                let cycle_timeout = Duration::from_millis(cycle_timeout_ms);
                let now_ms = chrono::Utc::now().timestamp_millis();
                let cycle_started = tokio::time::Instant::now();
                let deadline = cycle_started + cycle_timeout;
                match tokio::time::timeout(
                    cycle_timeout,
                    pipeline.run_cycle_until(now_ms, Some(deadline)),
                )
                .await
                {
                    Ok(Ok(stats)) => {
                        metrics.record_cycle_ok(now_ms);
                        tracing::info!(
                            quotes = stats.quotes,
                            ticks = stats.ticks,
                            klines = stats.klines,
                            stale = stats.stale,
                            frames_quote = stats.frames_quote,
                            frames_tick = stats.frames_tick,
                            frames_bar = stats.frames_bar,
                            shm_errors = stats.shm_errors,
                            db_failed = stats.db_failed,
                            fallback_symbols = stats.fallback_symbols,
                            timeout_stopped = stats.timeout_stopped,
                            symbols_skipped = stats.symbols_skipped,
                            "cycle 完成"
                        );
                        if stats.timeout_stopped {
                            let elapsed_ms = cycle_started.elapsed().as_millis() as u64;
                            let report = pipeline.progress().timeout_report(
                                cycle_timeout_ms,
                                elapsed_ms,
                                true,
                            );
                            metrics.record_timeout(now_ms, &report);
                            log_cycle_timeout(&report, metrics.cycles_timeout);
                        }
                        let all_stale = stats.quotes == 0 && stats.stale > 0;
                        if all_stale {
                            stale_streak = stale_streak.saturating_add(1);
                            if stale_streak >= 600 && !stale_warned {
                                stale_warned = true;
                                tracing::warn!(
                                    stale = stats.stale,
                                    cycles = stale_streak,
                                    "连续 600 个 cycle 全部为陈旧行情，疑似节假日或源时间异常"
                                );
                            }
                        } else {
                            if stale_warned {
                                tracing::info!("陈旧行情告警解除，已恢复当日行情");
                            }
                            stale_streak = 0;
                            stale_warned = false;
                        }
                    }
                    Ok(Err(err)) => {
                        metrics.record_cycle_failed(now_ms);
                        tracing::warn!(error = %err, "cycle 失败，跳过本周期");
                    }
                    Err(_) => {
                        let elapsed_ms = cycle_started.elapsed().as_millis() as u64;
                        let report =
                            pipeline
                                .progress()
                                .timeout_report(cycle_timeout_ms, elapsed_ms, false);
                        metrics.record_timeout(now_ms, &report);
                        log_cycle_timeout(&report, metrics.cycles_timeout);
                    }
                }
                if !config.metrics_path.is_empty()
                    && let Err(err) = metrics.write_atomic(Path::new(&config.metrics_path))
                {
                    tracing::warn!(
                        error = %err,
                        path = %config.metrics_path,
                        "指标文件写入失败（fail-open）"
                    );
                }
                tokio::time::sleep(poll_interval).await;
            }
            LoopAction::Close {
                day,
                finalize_due,
                retention_due,
            } => {
                if finalize_due {
                    let day_start = day_start_epoch_ms(day);
                    let close_timeout = Duration::from_millis(config.close_task_timeout_ms);
                    match run_close_step(close_timeout, pipeline.finalize_day(day_start)).await {
                        CloseStep::Done(count) => {
                            tracing::info!(finalized = count, "收盘 finalize 完成");
                            session.mark_finalize_success(day);
                        }
                        CloseStep::TimedOut => {
                            tracing::warn!(
                                timeout_ms = config.close_task_timeout_ms,
                                "收盘 finalize 超时，将重试"
                            );
                        }
                        CloseStep::Failed(err) => {
                            tracing::warn!(error = %err, "收盘 finalize 失败，将重试");
                        }
                    }
                }

                if retention_due {
                    let close_timeout = Duration::from_millis(config.close_task_timeout_ms);
                    let retention_fut =
                        pipeline.run_retention(chrono::Utc::now().timestamp_millis());
                    match run_close_step(close_timeout, retention_fut).await {
                        CloseStep::Done(Some(stats)) => {
                            tracing::info!(
                                ticks_deleted = stats.ticks_deleted,
                                klines_deleted = stats.klines_deleted,
                                "legacy retention 清理完成"
                            );
                            session.mark_retention_success(day);
                        }
                        CloseStep::Done(None) => {
                            tracing::info!(
                                "内部 retention 默认停用（7 天清理归 market_data pg_retention）；跳过"
                            );
                            session.mark_retention_success(day);
                        }
                        CloseStep::TimedOut => {
                            tracing::warn!(
                                timeout_ms = config.close_task_timeout_ms,
                                "retention 清理超时，将重试"
                            );
                        }
                        CloseStep::Failed(err) => {
                            tracing::warn!(error = %err, "retention 清理失败，将重试");
                        }
                    }
                }

                if session.close_tasks_pending(day) {
                    tokio::time::sleep(poll_interval).await;
                }
            }
            LoopAction::WaitUntil(next) => {
                let wait = idle_wait_duration(next, now);
                if idle_logged_next != Some(next) {
                    tracing::info!(
                        next_trading_start = %next,
                        wait_secs = (next - now).to_std().unwrap_or_default().as_secs(),
                        segment_secs = IDLE_WAIT_SEGMENT.as_secs(),
                        "非交易时段，待机"
                    );
                    idle_logged_next = Some(next);
                }
                tokio::time::sleep(wait).await;
            }
        }
    }
}
