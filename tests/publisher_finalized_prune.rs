//! M24 red tests（非 PG，契约 1）：finalized 去重集合按 CN 自然日裁剪。
//!
//! 验收（TODO-M24 §0 契约 1；只观测 `PublishResult.written`，不访问私有字段）：
//! - A：窗口内（当前 CN 自然日 + 前 1 个 CN 自然日）finalized 去重不变；
//! - B：D-3 旧 key 被裁剪（触发 prune 后重发 `written == true`），D-1/当前日 key 保留。
//!
//! red：当前实现只插入不删除 → B 第 3 步重发 D-3 bar 返回 `written == false` → 断言失败。

#![allow(clippy::field_reassign_with_default)]

use std::path::{Path, PathBuf};

use market_protocol::v1::{Kline, Market, Period};
use stock_a_spider::config::{Config, SymbolConfig};
use stock_a_spider::publisher::Publisher;
use stock_a_spider::symbol::symbol;

/// 2026-08-28 09:30:00 +08:00（东八区，分钟对齐）——「今天」CN 自然日内的 now。
const T0: i64 = 1_787_880_600_000;
const DAY_MS: i64 = 86_400_000;
/// 2026-08-28 00:00:00 +08:00（今天 CN 零点）。
const DAY_START: i64 = T0 - 34_200_000;
/// D-1 / D-3 的 CN 零点。
const D1_START: i64 = DAY_START - DAY_MS;
const D3_START: i64 = DAY_START - 3 * DAY_MS;
const HOUR_MS: i64 = 3_600_000;
const MIN_MS: i64 = 60_000;

fn fresh_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "spider_finalized_prune_{tag}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn publisher_config(root: &Path) -> Config {
    let mut config = Config::default();
    config.watchlist = vec![SymbolConfig {
        market: "A".into(),
        code: "560010".into(),
    }];
    config.periods = vec!["1m".into(), "1d".into()];
    config.shm.enabled = true;
    config.shm.root = root.to_path_buf();
    config.shm.slot_count = 16;
    config.shm.slot_size = 2048;
    config
}

fn bar(period: Period, ts: i64, price: f64) -> Kline {
    Kline {
        ts: Some(ts),
        period: Some(period as i32),
        open: Some(price),
        high: Some(price),
        low: Some(price),
        close: Some(price),
        volume: Some(1_000.0),
        amount: Some(price * 1_000.0),
        turnover: None,
        pre_close: None,
    }
}

#[test]
fn a_dedup_unchanged_within_today_and_previous_day_window() {
    let root = fresh_root("window");
    let mut publisher = Publisher::new(&publisher_config(&root)).expect("build publisher");
    let s = symbol(Market::A, "560010");

    // 今天 finalized 1m bar：第一次写入，第二次去重。
    let today = bar(Period::M1, T0, 3.20);
    assert!(
        publisher.publish_bar(&s, &today, true, T0).written,
        "今天 finalized bar 首次发布应写入"
    );
    assert!(
        !publisher.publish_bar(&s, &today, true, T0).written,
        "今天 finalized bar 重复发布应被去重"
    );

    // D-1 finalized 1m bar（D-1 14:30 起点）。
    let d1_1m = bar(Period::M1, D1_START + 14 * HOUR_MS + 30 * MIN_MS, 3.10);
    assert!(
        publisher.publish_bar(&s, &d1_1m, true, T0).written,
        "D-1 finalized 1m bar 首次发布应写入（保留前 1 个 CN 自然日）"
    );
    assert!(
        !publisher.publish_bar(&s, &d1_1m, true, T0).written,
        "D-1 finalized 1m bar 重复发布应被去重"
    );

    // D-1 日线 bar 起点恰为保留窗口下界（cn_day_start(now) - DAY_MS），同样保留并去重。
    let d1_daily = bar(Period::D1, D1_START, 3.10);
    assert!(
        publisher.publish_bar(&s, &d1_daily, true, T0).written,
        "D-1 日线 finalized bar 首次发布应写入（窗口下界保留）"
    );
    assert!(
        !publisher.publish_bar(&s, &d1_daily, true, T0).written,
        "D-1 日线 finalized bar 重复发布应被去重"
    );

    // finalized=false 路径不去重：同一 active bar 连续发布两次都应写入。
    let active = bar(Period::M1, T0 + MIN_MS, 3.21);
    assert!(
        publisher.publish_bar(&s, &active, false, T0).written,
        "finalized=false 首次发布应写入"
    );
    assert!(
        publisher.publish_bar(&s, &active, false, T0).written,
        "finalized=false 重复发布仍应写入（不去重）"
    );

    drop(publisher);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn b_old_d3_key_is_pruned_after_prune_while_current_and_previous_day_kept() {
    let root = fresh_root("old_key");
    let mut publisher = Publisher::new(&publisher_config(&root)).expect("build publisher");
    let s = symbol(Market::A, "560010");

    // 步骤 1：D-3 15:00（CN）作为 ts_recv_ms 发布 D-3 14:30 的 finalized 1m bar → 写入；
    // 同一窗口内重发去重。
    let t_old = D3_START + 15 * HOUR_MS;
    let d3 = bar(Period::M1, D3_START + 14 * HOUR_MS + 30 * MIN_MS, 3.00);
    assert!(
        publisher.publish_bar(&s, &d3, true, t_old).written,
        "D-3 finalized bar 首次发布应写入"
    );
    assert!(
        !publisher.publish_bar(&s, &d3, true, t_old).written,
        "D-3 当时窗口内重复发布应被去重"
    );

    // 步骤 2：以 now = 今天 09:30 触发 prune（只保留当前 + 前 1 个 CN 自然日）。
    let today = bar(Period::M1, T0, 3.20);
    assert!(
        publisher.publish_bar(&s, &today, true, T0).written,
        "今天 finalized bar 首次发布应写入"
    );
    assert!(
        !publisher.publish_bar(&s, &today, true, T0).written,
        "今天 finalized bar 重复发布应被去重"
    );
    let d1 = bar(Period::M1, D1_START + 14 * HOUR_MS + 30 * MIN_MS, 3.10);
    assert!(
        publisher.publish_bar(&s, &d1, true, T0).written,
        "D-1 finalized bar 首次发布应写入（保留）"
    );
    assert!(
        !publisher.publish_bar(&s, &d1, true, T0).written,
        "D-1 finalized bar 重复发布应被去重（保留）"
    );

    // 步骤 3：回到 now 重发 D-3 旧 bar → 旧 key 已被裁剪，必须再次 written。
    // red：当前实现从不删除 → 返回 written=false → 此处失败。
    assert!(
        publisher.publish_bar(&s, &d3, true, T0).written,
        "D-3 旧 finalized key 在触发 prune 后应被裁剪，重发应 written=true"
    );

    // 步骤 4：当前日 key 仍在窗口内 → 仍去重（written=false）。
    assert!(
        !publisher.publish_bar(&s, &today, true, T0).written,
        "当前 CN 自然日 finalized key 应保留，重复发布仍去重"
    );

    drop(publisher);
    let _ = std::fs::remove_dir_all(&root);
}
