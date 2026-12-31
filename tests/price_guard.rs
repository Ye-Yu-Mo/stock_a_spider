//! M18 red tests（非 PG）：无效价（缺失/非有限/≤0）行情不得建 bar、改已有 bar 或 rollover；
//! SHM Quote 帧 `LAST_MISSING` 必须对缺失/非有限/≤0 置位、有效正价不置位。
//!
//! 契约见 TODO-M18.md §0：有效价 = `Some(p)` 且 `p.is_finite() && p > 0.0`。

#![allow(clippy::field_reassign_with_default)]

use market_protocol::v1::{Kline, Market, Period, Quote, Symbol};
use prost::Message as _;
use stock_a_spider::config::{Config, SymbolConfig};
use stock_a_spider::frame::{self, Kind};
use stock_a_spider::kline::KlineAggregator;
use stock_a_spider::publisher::Publisher;
use stock_a_spider::shm::ShmReader;
use stock_a_spider::symbol::symbol;

/// 2026-08-28 09:30:00 +08:00（东八区，分钟对齐）。
const T0: i64 = 1_787_880_600_000;
const MIN_MS: i64 = 60_000;

fn quote(ts: i64, price: Option<f64>, volume: f64, amount: f64) -> Quote {
    Quote {
        ts: Some(ts),
        price,
        open: price,
        high: price,
        low: price,
        pre_close: price,
        volume: Some(volume),
        amount: Some(amount),
        in_vol: None,
        out_vol: None,
    }
}

fn active_bar(agg: &KlineAggregator, s: &Symbol, period: Period) -> Kline {
    agg.active_klines_for_symbol(s)
        .into_iter()
        .find(|kline| kline.period == Some(period as i32))
        .unwrap_or_else(|| panic!("expected active {period:?} bar"))
}

#[test]
fn aggregator_ignores_invalid_price_samples_and_does_not_create_bars() {
    let s = symbol(Market::A, "560010");
    let invalid_prices: [Option<f64>; 6] = [
        Some(0.0),
        Some(-1.0),
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
        None,
    ];

    for invalid in invalid_prices {
        let label = format!("price={invalid:?}");
        let mut agg = KlineAggregator::new(vec![Period::M1, Period::D1]);

        let finalized = agg.feed(&s, &quote(T0, invalid, 1_000.0, 10_000.0));
        assert!(
            finalized.is_empty(),
            "{label}: 无效价样本不得 finalize 任何 bar"
        );
        assert_eq!(agg.active_bar_count(), 0, "{label}: 无效价样本不得创建 bar");
        assert!(
            agg.active_klines_for_symbol(&s).is_empty(),
            "{label}: 无效价样本不得产生 active kline"
        );

        // 随后有效价正常建 bar（M1 + D1）。
        let ok = agg.feed(&s, &quote(T0, Some(10.0), 1_000.0, 10_000.0));
        assert!(ok.is_empty(), "{label}: 首个有效样本不触发 finalize");
        assert_eq!(
            agg.active_bar_count(),
            2,
            "{label}: 有效价应建立 M1 + D1 bar"
        );
        for period in [Period::M1, Period::D1] {
            let bar = active_bar(&agg, &s, period);
            assert_eq!(bar.open, Some(10.0), "{label}: {period:?} open");
            assert_eq!(bar.high, Some(10.0), "{label}: {period:?} high");
            assert_eq!(bar.low, Some(10.0), "{label}: {period:?} low");
            assert_eq!(bar.close, Some(10.0), "{label}: {period:?} close");
        }
    }
}

#[test]
fn zero_price_sample_does_not_modify_active_bar_or_rollover() {
    let s = symbol(Market::A, "560010");
    let mut agg = KlineAggregator::new(vec![Period::M1, Period::D1]);

    // 09:30 有效样本建立 M1 + D1 active bar：OHLC 全 10.0，累计量基线 1000。
    let finalized = agg.feed(&s, &quote(T0, Some(10.0), 1_000.0, 10_000.0));
    assert!(finalized.is_empty());
    assert_eq!(agg.active_bar_count(), 2);
    let m1_before = active_bar(&agg, &s, Period::M1);
    assert_eq!(m1_before.ts, Some(T0));
    assert_eq!(m1_before.open, Some(10.0));
    assert_eq!(m1_before.high, Some(10.0));
    assert_eq!(m1_before.low, Some(10.0));
    assert_eq!(m1_before.close, Some(10.0));
    assert_eq!(m1_before.volume, Some(0.0));
    assert_eq!(m1_before.amount, Some(0.0));

    // 09:31 零价样本（累计量故意给 9999）：整条忽略，不 rollover、不改 09:30 bar。
    let finalized = agg.feed(&s, &quote(T0 + MIN_MS, Some(0.0), 9_999.0, 0.0));
    assert!(finalized.is_empty(), "零价样本不得触发 finalize/rollover");
    assert_eq!(agg.active_bar_count(), 2, "零价样本不得增删 bar");
    let m1_after_zero = active_bar(&agg, &s, Period::M1);
    assert_eq!(
        m1_after_zero.ts,
        Some(T0),
        "09:30 bar 仍 active，不得被零价样本 rollover"
    );
    assert_eq!(m1_after_zero.open, Some(10.0));
    assert_eq!(m1_after_zero.high, Some(10.0));
    assert_eq!(m1_after_zero.low, Some(10.0));
    assert_eq!(m1_after_zero.close, Some(10.0));
    assert_eq!(m1_after_zero.volume, Some(0.0));
    assert_eq!(m1_after_zero.amount, Some(0.0));
    let d1_after_zero = active_bar(&agg, &s, Period::D1);
    assert_eq!(d1_after_zero.close, Some(10.0), "D1 close 不得被 0 价覆盖");
    assert_eq!(d1_after_zero.low, Some(10.0), "D1 low 不得被 0 价污染");
    assert_eq!(d1_after_zero.volume, Some(0.0));
    assert_eq!(d1_after_zero.amount, Some(0.0));

    // 09:31 有效样本（10.2，累计量 5000）：正常 rollover，收 09:30。
    let finalized = agg.feed(&s, &quote(T0 + MIN_MS, Some(10.2), 5_000.0, 51_000.0));
    assert_eq!(
        finalized.len(),
        1,
        "只应收口 M1 09:30（D1 同日不 rollover）"
    );
    let done = &finalized[0];
    assert_eq!(done.ts, Some(T0));
    assert_eq!(done.period, Some(Period::M1 as i32));
    assert_eq!(done.open, Some(10.0));
    assert_eq!(done.high, Some(10.0));
    assert_eq!(done.low, Some(10.0));
    assert_eq!(done.close, Some(10.0));
    assert_eq!(
        done.volume,
        Some(0.0),
        "finalized volume 只含有效样本（零价样本累计量 9999 不计）"
    );
    assert_eq!(done.amount, Some(0.0));

    // 新 active：09:31 M1 为有效价 10.2（非 0）；D1 同 bar 累加有效样本差分。
    assert_eq!(agg.active_bar_count(), 2);
    let m1_new = active_bar(&agg, &s, Period::M1);
    assert_eq!(m1_new.ts, Some(T0 + MIN_MS));
    assert_eq!(m1_new.open, Some(10.2));
    assert_eq!(m1_new.high, Some(10.2));
    assert_eq!(m1_new.low, Some(10.2));
    assert_eq!(m1_new.close, Some(10.2));
    let d1_new = active_bar(&agg, &s, Period::D1);
    assert_eq!(d1_new.ts, Some(T0 - 34_200_000), "D1 bar 起点为当日零点");
    assert_eq!(d1_new.close, Some(10.2));
    assert_eq!(d1_new.low, Some(10.0), "D1 low 未被零价样本污染");
    assert_eq!(
        d1_new.volume,
        Some(4_000.0),
        "D1 仅累计有效样本差分 5000-1000"
    );
    assert_eq!(d1_new.amount, Some(41_000.0));
}

fn fresh_root(tag: &str) -> std::path::PathBuf {
    let root =
        std::env::temp_dir().join(format!("spider_price_guard_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn publisher_config(root: &std::path::Path) -> Config {
    let mut config = Config::default();
    config.watchlist = vec![SymbolConfig {
        market: "A".into(),
        code: "560010".into(),
    }];
    config.shm.enabled = true;
    config.shm.root = root.to_path_buf();
    config.shm.slot_count = 16;
    config.shm.slot_size = 2048;
    config
}

fn latest_quote(root: &std::path::Path) -> frame::Quote {
    let reader = ShmReader::open(root, Kind::Quote).expect("open quote ring");
    let latest = reader
        .latest_by_symbol("SSE:560010")
        .expect("read latest quote")
        .expect("quote frame present");
    frame::Quote::decode(latest.payload.as_slice()).expect("decode quote")
}

#[test]
fn publisher_sets_last_missing_for_zero_negative_nonfinite_and_none_price() {
    let root = fresh_root("publisher");
    let mut publisher = Publisher::new(&publisher_config(&root)).expect("build publisher");
    let s = symbol(Market::A, "560010");

    // price=Some(0.0)：帧仍写出，但 LAST_MISSING 置位且 last_e8 == 0。
    let zero = publisher.publish_quote(&s, &quote(T0, Some(0.0), 1_000.0, 0.0), None, T0);
    assert!(
        zero.written,
        "零价 Quote 帧仍应写出（带 LAST_MISSING 标记）"
    );
    let payload = latest_quote(&root);
    assert_eq!(payload.symbol, "SSE:560010");
    assert_eq!(payload.last_e8, 0, "price=0 时 last_e8 应为 0");
    assert_ne!(
        payload.flags & frame::payload_flags::LAST_MISSING,
        0,
        "price=Some(0.0) 必须置 LAST_MISSING"
    );

    // price=Some(-1.0)：负价同样视为缺失。
    let negative = publisher.publish_quote(&s, &quote(T0 + 1, Some(-1.0), 1_000.0, 0.0), None, T0);
    assert!(negative.written);
    let payload = latest_quote(&root);
    assert_ne!(
        payload.flags & frame::payload_flags::LAST_MISSING,
        0,
        "price=Some(-1.0) 必须置 LAST_MISSING"
    );

    // price=Some(NaN)：非有限视为缺失。
    let nan = publisher.publish_quote(&s, &quote(T0 + 2, Some(f64::NAN), 1_000.0, 0.0), None, T0);
    assert!(nan.written);
    let payload = latest_quote(&root);
    assert_eq!(payload.last_e8, 0, "NaN price 时 last_e8 应为 0");
    assert_ne!(
        payload.flags & frame::payload_flags::LAST_MISSING,
        0,
        "price=Some(NaN) 必须置 LAST_MISSING"
    );

    // price=Some(10.5)：有效正价不置位，last_e8 正常。
    let valid =
        publisher.publish_quote(&s, &quote(T0 + 3, Some(10.5), 2_000.0, 21_000.0), None, T0);
    assert!(valid.written);
    let payload = latest_quote(&root);
    assert_eq!(payload.last_e8, 1_050_000_000);
    assert_eq!(
        payload.flags & frame::payload_flags::LAST_MISSING,
        0,
        "有效正价不得置 LAST_MISSING"
    );

    // price=None：既有行为，置位且 last_e8 == 0。
    let missing = publisher.publish_quote(&s, &quote(T0 + 4, None, 2_000.0, 21_000.0), None, T0);
    assert!(missing.written);
    let payload = latest_quote(&root);
    assert_eq!(payload.last_e8, 0, "None price 时 last_e8 应为 0");
    assert_ne!(
        payload.flags & frame::payload_flags::LAST_MISSING,
        0,
        "price=None 必须置 LAST_MISSING"
    );

    drop(publisher);
    let _ = std::fs::remove_dir_all(&root);
}
