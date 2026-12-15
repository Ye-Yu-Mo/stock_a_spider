//! `stock_a_spider` 二进制入口：配置 → DB → 三源 failover → 聚合 → 统一帧 SHM + PG 单写 → 主循环。

use chrono::{FixedOffset, NaiveDate, TimeZone};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use stock_a_spider::config::Config;
use stock_a_spider::db::Db;
use stock_a_spider::pipeline::Pipeline;
use stock_a_spider::publisher::Publisher;
use stock_a_spider::scheduler::{LoopAction, TradingSession, cn_now};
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

    let db = Db::connect(&config.psql.dsn).await?;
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

    let mut session = TradingSession::default();
    // 全 stale 限频：节假日会持续全 stale，不能每秒刷日志。
    let mut stale_streak: u32 = 0;
    let mut stale_warned = false;
    let mut last_config_mtime = config_mtime(&config_path);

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
                let cycle_timeout = Duration::from_millis(config.cycle_timeout_ms);
                let now_ms = chrono::Utc::now().timestamp_millis();
                match tokio::time::timeout(cycle_timeout, pipeline.run_cycle(now_ms)).await {
                    Ok(Ok(stats)) => {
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
                            "cycle 完成"
                        );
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
                        tracing::warn!(error = %err, "cycle 失败，跳过本周期");
                    }
                    Err(_) => {
                        tracing::warn!(
                            cycle_timeout_ms = config.cycle_timeout_ms,
                            "cycle 超时，跳过本周期"
                        );
                    }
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
                    match pipeline.finalize_day(day_start).await {
                        Ok(count) => {
                            tracing::info!(finalized = count, "收盘 finalize 完成");
                            session.mark_finalize_success(day);
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "收盘 finalize 失败，将重试");
                        }
                    }
                }

                if retention_due {
                    match pipeline
                        .run_retention(chrono::Utc::now().timestamp_millis())
                        .await
                    {
                        Ok(Some(stats)) => {
                            tracing::info!(
                                ticks_deleted = stats.ticks_deleted,
                                klines_deleted = stats.klines_deleted,
                                "legacy retention 清理完成"
                            );
                            session.mark_retention_success(day);
                        }
                        Ok(None) => {
                            tracing::info!(
                                "内部 retention 默认停用（7 天清理归 market_data pg_retention）；跳过"
                            );
                            session.mark_retention_success(day);
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "retention 清理失败，将重试");
                        }
                    }
                }

                if session.close_tasks_pending(day) {
                    tokio::time::sleep(poll_interval).await;
                }
            }
            LoopAction::WaitUntil(next) => {
                let wait = (next - now)
                    .to_std()
                    .unwrap_or_else(|_| Duration::from_secs(30));
                tracing::info!(
                    next_trading_start = %next,
                    wait_secs = wait.as_secs(),
                    "非交易时段，待机"
                );
                tokio::time::sleep(wait).await;
            }
        }
    }
}
