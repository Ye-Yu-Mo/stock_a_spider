//! `stock_a_spider` 二进制入口：配置 → DB → 三源 failover → 聚合 → 推送 → 主循环。

use chrono::{FixedOffset, NaiveDate, TimeZone};
use std::sync::Arc;
use std::time::Duration;
use stock_a_spider::config::Config;
use stock_a_spider::db::Db;
use stock_a_spider::metrics::MetricsServer;
use stock_a_spider::pipeline::Pipeline;
use stock_a_spider::push::PushClient;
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

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let config = Config::load()?;
    tracing::info!(
        watchlist = config.watchlist.len(),
        poll_interval_secs = config.poll_interval_secs,
        ws_url = %config.push.ws_url,
        "加载配置"
    );

    let db = Db::connect(&config.psql.dsn).await?;
    db.migrate().await?;
    let symbols = config.to_symbols()?;
    db.upsert_symbols(&symbols).await?;
    tracing::info!("psql 连接与迁移完成");

    let chain = Arc::new(FallbackChain::new(vec![
        Box::new(TencentSource::new(config.tencent_base_url.clone())),
        Box::new(SinaSource::new(config.sina_base_url.clone())),
        Box::new(EastmoneySource::new(config.eastmoney_base_url.clone())),
    ]));

    let push = PushClient::new_with_capacity(
        config.push.ws_url.clone(),
        config.push.reconnect_backoff.clone(),
        config.push.queue_capacity,
    );
    let _metrics_server = match config.push.metrics_bind.as_deref() {
        Some(bind) => {
            let server = MetricsServer::bind(bind, push.clone()).await?;
            tracing::info!(bind = %server.addr(), "WS metrics endpoint 已启动");
            Some(server)
        }
        None => None,
    };

    let mut pipeline = Pipeline::new(chain, db.clone(), config.clone(), push)?;
    pipeline.seed().await?;
    tracing::info!("spider 管道启动完成");

    let mut session = TradingSession::default();
    let cycle_timeout = Duration::from_secs(2);
    let poll_interval = Duration::from_secs(config.poll_interval_secs.max(1));

    loop {
        let now = cn_now();
        match session.next_action(now, &config.trading_hours, &config.holidays) {
            LoopAction::RunCycle => {
                match tokio::time::timeout(cycle_timeout, pipeline.run_cycle()).await {
                    Ok(Ok(stats)) => {
                        tracing::info!(
                            quotes = stats.quotes,
                            ticks = stats.ticks,
                            klines = stats.klines,
                            bundles_queued = stats.pushed,
                            bundles_rejected = stats.push_failed,
                            "cycle 完成"
                        );
                    }
                    Ok(Err(err)) => {
                        tracing::warn!(error = %err, "cycle 失败，跳过本周期");
                    }
                    Err(_) => {
                        tracing::warn!("cycle 超时，跳过本周期");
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
                    match db
                        .retention(
                            config.keep_ticks_days,
                            config.keep_klines_days,
                            chrono::Utc::now().timestamp_millis(),
                        )
                        .await
                    {
                        Ok(stats) => {
                            tracing::info!(
                                ticks_deleted = stats.ticks_deleted,
                                klines_deleted = stats.klines_deleted,
                                "retention 清理完成"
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
