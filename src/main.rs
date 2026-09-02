//! `stock_a_spider` 二进制入口：配置 → DB → 三源 failover → 聚合 → 推送 → 主循环。

use chrono::{FixedOffset, NaiveDate, TimeZone};
use std::sync::Arc;
use std::time::Duration;
use stock_a_spider::config::Config;
use stock_a_spider::db::Db;
use stock_a_spider::pipeline::Pipeline;
use stock_a_spider::push::PushClient;
use stock_a_spider::scheduler::{cn_now, end_of_day_due, in_trading_hours, next_trading_start};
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
    db.upsert_symbols(&config.watchlist).await?;
    tracing::info!("psql 连接与迁移完成");

    let chain = Arc::new(FallbackChain::new(vec![
        Box::new(TencentSource::new(config.tencent_base_url.clone())),
        Box::new(SinaSource::new(config.sina_base_url.clone())),
        Box::new(EastmoneySource::new(config.eastmoney_base_url.clone())),
    ]));

    let push = PushClient::new(
        config.push.ws_url.clone(),
        config.push.reconnect_backoff.clone(),
    );

    let mut pipeline = Pipeline::new(chain, db.clone(), config.clone(), push);
    pipeline.seed().await?;
    tracing::info!("spider 管道启动完成");

    let mut last_finalize_day: Option<NaiveDate> = None;
    let mut last_retention_day: Option<NaiveDate> = None;
    let cycle_timeout = Duration::from_secs(2);

    loop {
        let now = cn_now();
        if in_trading_hours(now, &config.trading_hours, &config.holidays) {
            match tokio::time::timeout(cycle_timeout, pipeline.run_cycle()).await {
                Ok(Ok(stats)) => {
                    tracing::info!(
                        quotes = stats.quotes,
                        ticks = stats.ticks,
                        klines = stats.klines,
                        queued = stats.pushed,
                        queue_rejected = stats.push_failed,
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
            tokio::time::sleep(Duration::from_secs(config.poll_interval_secs.max(1))).await;
        } else {
            if end_of_day_due(now, &config.trading_hours, &config.holidays) {
                let day = now.date();
                let day_start = day_start_epoch_ms(day);

                if last_finalize_day != Some(day) {
                    match pipeline.finalize_day(day_start).await {
                        Ok(count) => {
                            tracing::info!(finalized = count, "收盘 finalize 完成");
                            last_finalize_day = Some(day);
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "收盘 finalize 失败，将重试");
                        }
                    }
                }

                if last_retention_day != Some(day) {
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
                            last_retention_day = Some(day);
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "retention 清理失败，将重试");
                        }
                    }
                }

                if last_finalize_day != Some(day) || last_retention_day != Some(day) {
                    tokio::time::sleep(Duration::from_secs(config.poll_interval_secs.max(1))).await;
                    continue;
                }
            }

            let next = next_trading_start(now, &config.trading_hours, &config.holidays);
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
