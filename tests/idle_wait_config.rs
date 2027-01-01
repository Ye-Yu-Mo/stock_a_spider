//! M24 red tests（非 PG，契约 3）：WaitUntil 分段待机 + 待机期间配置热更新。
//!
//! 验收（TODO-M24 §0 契约 3）：
//! - A1：周末长等待被切到 `IDLE_WAIT_SEGMENT`（≤ 30s）有界分段；
//! - A2：模拟待机循环每段 ≤ 30s，首段内 `reload_from_path` 生效（`poll_interval_secs==7`、
//!   holiday 跳过周一），不是一次睡 3 天，步数有界；
//! - A3：时钟回拨/已过期（`next <= now`）回退 30s，不忙等。
//!
//! red：`IDLE_WAIT_SEGMENT` / `idle_wait_duration` 尚不存在 → 本文件编译失败（预期 red）。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use stock_a_spider::config::{Config, TradingHours};
use stock_a_spider::scheduler::{
    IDLE_WAIT_SEGMENT, LoopAction, TradingSession, idle_wait_duration, next_trading_start,
};

fn dt(date: &str, time: &str) -> NaiveDateTime {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .expect("valid date")
        .and_time(NaiveTime::parse_from_str(time, "%H:%M:%S").expect("valid time"))
}

fn config_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
}

fn temp_config_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spider_idle_wait_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp config dir");
    dir
}

fn write_config(path: &Path, poll_interval_secs: u64, holidays: &str) {
    let body = format!(
        r#"
watchlist = [{{ market = "A", code = "560010" }}]
source_timeout_ms = 800
poll_interval_secs = {poll_interval_secs}
cycle_timeout_ms = 4000
periods = ["1m"]
holidays = {holidays}
legacy_retention_enabled = false

[psql]
dsn = "postgres://u:p@localhost/db_a"

[shm]
enabled = false
"#
    );
    fs::write(path, body).expect("write config.toml");
}

fn idle_next(session: &TradingSession, now: NaiveDateTime, config: &Config) -> NaiveDateTime {
    match session.next_action(now, &config.trading_hours, &config.holidays) {
        LoopAction::WaitUntil(next) => next,
        other => panic!("idle window must yield WaitUntil at {now}, got {other:?}"),
    }
}

#[test]
fn a1_weekend_long_wait_is_bounded_to_segment() {
    let hours = TradingHours::default();
    let holidays: Vec<NaiveDate> = Vec::new();
    let now = dt("2026-08-28", "15:00:01"); // 周五收盘后
    let next = next_trading_start(now, &hours, &holidays);
    assert_eq!(
        next,
        dt("2026-08-31", "09:30:00"),
        "周五收盘后应等到下周一开盘"
    );
    let total_wait = (next - now).to_std().expect("next is in the future");
    assert!(
        total_wait > Duration::from_secs(2 * 86_400),
        "跨周末总等待应超过 2 天，实际 {total_wait:?}"
    );

    assert_eq!(IDLE_WAIT_SEGMENT, Duration::from_secs(30));
    assert!(IDLE_WAIT_SEGMENT <= Duration::from_secs(60));
    assert!(IDLE_WAIT_SEGMENT < total_wait);
    assert_eq!(idle_wait_duration(next, now), IDLE_WAIT_SEGMENT);

    // 距下一交易起点不足一段时只睡剩余时间（不超过段长）。
    let almost = next - chrono::Duration::seconds(10);
    assert_eq!(idle_wait_duration(next, almost), Duration::from_secs(10));
}

#[test]
fn a2_simulated_idle_loop_segments_and_reload_within_first_segment() {
    let dir = temp_config_dir("reload");
    let path = dir.join("config.toml");
    write_config(&path, 1, "[]");
    let path_str = path.to_str().expect("utf8 path").to_string();
    let mut config = Config::load_from_path(&path_str).expect("initial config");
    assert_eq!(config.poll_interval_secs, 1);
    assert!(config.holidays.is_empty());

    let friday = NaiveDate::from_ymd_opt(2026, 8, 28).expect("2026-08-28");
    let mut session = TradingSession::default();
    // 周五收盘任务已完成 → 主循环下一步动作进入 WaitUntil 待机。
    session.mark_finalize_success(friday);
    session.mark_retention_success(friday);

    let start = dt("2026-08-28", "15:00:01"); // 周五收盘后
    let mut now = start;
    let mut next = idle_next(&session, now, &config);
    assert_eq!(next, dt("2026-08-31", "09:30:00"));
    let mut last_mtime = config_mtime(&path);

    let mut steps: u64 = 0;
    let mut reloaded_at_step: Option<u64> = None;
    let mut reloaded_next: Option<NaiveDateTime> = None;
    let mut reloaded_elapsed: Option<Duration> = None;

    while now < next {
        let step = idle_wait_duration(next, now);
        assert!(
            step <= IDLE_WAIT_SEGMENT,
            "step at {now} = {step:?} exceeds IDLE_WAIT_SEGMENT"
        );
        assert!(
            !step.is_zero(),
            "idle step at {now} must be non-zero (no busy loop)"
        );
        now += chrono::Duration::from_std(step).expect("segment fits chrono");
        steps += 1;

        if steps == 1 {
            // 首段结束后改配置：poll_interval_secs=7 + 周一 2026-08-31 休市。
            std::thread::sleep(Duration::from_millis(20));
            write_config(&path, 7, "[\"2026-08-31\"]");
        }

        // 模拟主循环顶部的 mtime 热更新检查。
        if let Some(mtime) = config_mtime(&path)
            && last_mtime != Some(mtime)
        {
            config
                .reload_from_path(&path_str)
                .expect("hot reload succeeds");
            last_mtime = Some(mtime);
            if steps == 1 {
                assert_eq!(
                    config.poll_interval_secs, 7,
                    "poll_interval_secs 应在首段内生效"
                );
                assert_eq!(
                    config.holidays,
                    vec![NaiveDate::from_ymd_opt(2026, 8, 31).expect("2026-08-31")]
                );
                reloaded_at_step = Some(steps);
                reloaded_elapsed = Some((now - start).to_std().expect("elapsed"));
            }
        }

        // 到达交易窗口后结束模拟（真实主循环下一轮会走 RunCycle）。
        if now >= next {
            break;
        }
        // 模拟主循环顶部按最新配置重算下一步动作。
        let recomputed = idle_next(&session, now, &config);
        if steps == 1 {
            reloaded_next = Some(recomputed);
        }
        next = recomputed;
    }

    // 首段内（≤ 1 段模拟时钟）新配置生效，且 holiday 让下一交易起点跳过周一 → 周二 09:30。
    assert_eq!(
        reloaded_at_step,
        Some(1),
        "config 修改应在首个待机段后即被 reload"
    );
    let reloaded_elapsed = reloaded_elapsed.expect("reload observed at step 1");
    assert!(
        reloaded_elapsed <= IDLE_WAIT_SEGMENT,
        "reload 应在 ≤ 1 段内生效，实际耗时 {reloaded_elapsed:?}"
    );
    assert_eq!(config.poll_interval_secs, 7);
    let reloaded_next = reloaded_next.expect("recomputed next after reload");
    assert_eq!(
        reloaded_next,
        dt("2026-09-01", "09:30:00"),
        "holiday 应跳过周一 2026-08-31"
    );
    assert_ne!(
        reloaded_next.date(),
        NaiveDate::from_ymd_opt(2026, 8, 31).expect("2026-08-31")
    );

    // 不是一次睡 3 天：分段循环，步数有界，模拟时钟到达新的交易起点。
    let total_wait = (next - start).to_std().expect("final next in future");
    let full_segments = total_wait.as_secs() / IDLE_WAIT_SEGMENT.as_secs();
    assert!(steps >= 2, "长待机必须分成多段，实际 steps={steps}");
    assert!(
        steps >= full_segments,
        "steps={steps} < 总等待/段长={full_segments}，说明可能一次睡过头"
    );
    assert!(
        steps <= full_segments + 2,
        "steps={steps} 超过上界 {}（每段应恰好消耗到段长）",
        full_segments + 2
    );
    assert!(now >= next, "模拟时钟应到达下一交易起点");
    let overshoot = (now - next).to_std().unwrap_or_default();
    assert!(
        overshoot <= IDLE_WAIT_SEGMENT,
        "到达误差应 ≤ 1 段，实际 {overshoot:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a3_clock_rollback_or_expired_falls_back_to_segment() {
    let next = dt("2026-08-31", "09:30:00");
    assert_eq!(
        idle_wait_duration(next, next),
        IDLE_WAIT_SEGMENT,
        "到期（next == now）应回退一段"
    );
    let after = next + chrono::Duration::seconds(5);
    assert_eq!(
        idle_wait_duration(next, after),
        IDLE_WAIT_SEGMENT,
        "时钟回拨/已过期（next < now）应回退一段"
    );
    assert!(!IDLE_WAIT_SEGMENT.is_zero(), "回退段长必须非零，避免忙等");
}
