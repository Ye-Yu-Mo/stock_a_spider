//! M26 red tests（非 PG）：`valid_price` / `cn_day_start` / `cn_day_start_for_date` helper 边界。
//!
//! 契约来源：`TODO-M26.md` §0 契约 2/3（口径 A）：
//! - `valid_price(Option<f64>) -> bool`：仅 `Some(p)` 且 `p.is_finite() && p > 0.0` 为真；
//! - `cn_day_start(ts: i64) -> i64` 为东八区（UTC+08:00）当日零点，唯一实现并公开；
//! - `cn_day_start_for_date(day: NaiveDate) -> i64` 同一口径的 CN 零点 epoch ms。
//!
//! red：当前实现中 `valid_price`/`cn_day_start_for_date` 不存在、`cn_day_start` 为
//! `pub(crate)` → 本测试编译失败（预期 red）。

use chrono::NaiveDate;
use stock_a_spider::kline::{cn_day_start, cn_day_start_for_date, valid_price};

const MIN_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;

/// 2026-08-28 00:00:00 +08:00（既有常量口径，见 `tests/three_source_consistency.rs`
/// 与 `src/source/tencent.rs` 测试 `DAY_START_560010`）。
const DAY_2026_08_28_START: i64 = 1_787_846_400_000;
/// 2026-08-27 00:00:00 +08:00。
const DAY_2026_08_27_START: i64 = DAY_2026_08_28_START - DAY_MS;
/// 2026-08-29 00:00:00 +08:00。
const DAY_2026_08_29_START: i64 = DAY_2026_08_28_START + DAY_MS;
/// 2027-01-01 00:00:00 +08:00（跨年）。
const DAY_2027_01_01_START: i64 = 1_798_732_800_000;
/// UTC 2026-08-27 16:00:00 == CN 2026-08-28 00:00:00（跨 UTC 日/CN 日边界）。
const UTC_16_2026_08_27: i64 = DAY_2026_08_28_START;

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).expect("valid test date")
}

fn check_constants() {
    assert_eq!(
        DAY_2026_08_27_START, 1_787_760_000_000,
        "2026-08-27 CN 零点常量口径"
    );
    assert_eq!(
        DAY_2026_08_28_START, 1_787_846_400_000,
        "2026-08-28 CN 零点常量口径"
    );
    assert_eq!(
        DAY_2026_08_29_START, 1_787_932_800_000,
        "2026-08-29 CN 零点常量口径"
    );
    assert_eq!(
        DAY_2026_08_29_START - DAY_2026_08_28_START,
        DAY_MS,
        "相邻 CN 自然日零点相差 24h"
    );
    assert_eq!(
        UTC_16_2026_08_27, DAY_2026_08_28_START,
        "UTC 16:00 即 CN 次日 00:00"
    );
}

#[test]
fn valid_price_accepts_only_positive_finite_values() {
    let invalid: [Option<f64>; 7] = [
        None,
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
        Some(0.0),
        Some(-0.0),
        Some(-1.0),
    ];
    for price in invalid {
        assert!(!valid_price(price), "price={price:?} 必须判为无效价");
    }

    let valid: [Option<f64>; 2] = [Some(1e-9), Some(3.2)];
    for price in valid {
        assert!(valid_price(price), "price={price:?} 必须判为有效价");
    }
}

#[test]
fn valid_price_matches_positive_finite_predicate_exhaustively_on_samples() {
    // 与既有谓词 `is_some_and(|p| p.is_finite() && p > 0.0)` 逐点一致。
    let samples: [Option<f64>; 11] = [
        None,
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
        Some(0.0),
        Some(-0.0),
        Some(-1.0),
        Some(f64::MIN_POSITIVE),
        Some(1e-9),
        Some(3.2),
        Some(1e12),
    ];
    for price in samples {
        let expected = price.is_some_and(|p| p.is_finite() && p > 0.0);
        assert_eq!(
            valid_price(price),
            expected,
            "price={price:?} 与既有 valid-price 谓词不一致"
        );
    }
}

#[test]
fn cn_day_start_and_for_date_agree_on_cn_midnight() {
    check_constants();

    assert_eq!(
        cn_day_start_for_date(date(2026, 8, 28)),
        DAY_2026_08_28_START,
        "cn_day_start_for_date(2026-08-28) 应为 CN 零点"
    );
    assert_eq!(
        cn_day_start_for_date(date(2026, 8, 27)),
        DAY_2026_08_27_START,
        "cn_day_start_for_date(2026-08-27) 应为 CN 零点"
    );
    assert_eq!(
        cn_day_start_for_date(date(2026, 8, 29)),
        DAY_2026_08_29_START,
        "cn_day_start_for_date(2026-08-29) 应为 CN 零点"
    );
    assert_eq!(
        cn_day_start_for_date(date(2027, 1, 1)),
        DAY_2027_01_01_START,
        "cn_day_start_for_date(2027-01-01) 跨年 CN 零点"
    );

    // 两个入口对同一 CN 自然日必须给出同一答案。
    for (day, midnight) in [
        (date(2026, 8, 27), DAY_2026_08_27_START),
        (date(2026, 8, 28), DAY_2026_08_28_START),
        (date(2026, 8, 29), DAY_2026_08_29_START),
        (date(2027, 1, 1), DAY_2027_01_01_START),
    ] {
        assert_eq!(
            cn_day_start_for_date(day),
            cn_day_start(cn_day_start_for_date(day)),
            "{day}: cn_day_start 对 CN 零点应幂等"
        );
        assert_eq!(
            cn_day_start(midnight),
            midnight,
            "{day}: CN 零点应映射回自身"
        );
        assert_eq!(
            cn_day_start(midnight + 1),
            midnight,
            "{day}: 零点 +1ms 仍属当日"
        );
        assert_eq!(
            cn_day_start(midnight + DAY_MS - 1),
            midnight,
            "{day}: 当日最后一毫秒仍属当日"
        );
        assert_eq!(
            cn_day_start(midnight - 1),
            midnight - DAY_MS,
            "{day}: 零点 -1ms 属于前一日"
        );
    }
}

#[test]
fn cn_day_start_handles_utc_1600_boundary() {
    check_constants();

    // UTC 16:00:00 == CN 次日 00:00:00。
    assert_eq!(
        cn_day_start(UTC_16_2026_08_27),
        DAY_2026_08_28_START,
        "UTC 2026-08-27T16:00:00Z 属于 CN 2026-08-28"
    );
    assert_eq!(
        cn_day_start(UTC_16_2026_08_27 - 1),
        DAY_2026_08_27_START,
        "UTC 2026-08-27T15:59:59.999Z 属于 CN 2026-08-27"
    );
    assert_eq!(
        cn_day_start(UTC_16_2026_08_27 + 1),
        DAY_2026_08_28_START,
        "UTC 2026-08-27T16:00:00.001Z 仍属于 CN 2026-08-28"
    );
    assert_eq!(
        cn_day_start(DAY_2026_08_28_START + 9 * 3_600_000 + 30 * MIN_MS),
        DAY_2026_08_28_START,
        "CN 09:30 属于当日"
    );
    assert_eq!(
        cn_day_start(DAY_2026_08_28_START + 15 * 3_600_000),
        DAY_2026_08_28_START,
        "CN 15:00 属于当日"
    );
    assert_eq!(
        cn_day_start(DAY_2026_08_29_START - 1),
        DAY_2026_08_28_START,
        "CN 23:59:59.999 属于当日"
    );
}
