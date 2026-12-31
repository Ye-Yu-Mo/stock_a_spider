//! M17 red tests：`finalize_day` 只收归属当日的 bar（W1/Month1 走 rollover；closed_days 覆盖全标的）。
//!
//! 契约来源：`TODO-M17.md` §0（钉死，red tests 按此写）：
//! 1. `finalize_day_with_symbols(day_start)` 只 finalize `bar.ts ∈ [day_start, day_start + DAY)`
//!    且 `bar.period ∈ {M1, M5, M15, M30, M60, D1}` 的 bar；`W1`/`Month1` 不在 `finalize_day`
//!    内 finalize/移除，保持 active 在 `self.bars` 中；
//! 2. W1/Month1 仍由 `feed` 在新周期首个样本时 rollover 收旧 bar；`finalize_all` 仍收全部 active bar；
//! 3. 凡当前有任意 bar（任意周期）的标的，`finalize_day_with_symbols(day_start)` 都要
//!    `closed_days.insert((symbol, day_start))`，当日收盘后同日样本被 `feed` 忽略；
//! 4. 返回值只含被 finalize 的 due bar（D1/intraday 语义保持）。
//!
//! 本文件当前应为 red：现行实现在周一/1 号把 W1/Month1 当 due bar 提前收口并移除。

use market_protocol::v1::{Kline, Market, Period, Quote, Symbol};
use stock_a_spider::kline::KlineAggregator;
use stock_a_spider::symbol::symbol;

const MIN: i64 = 60_000;
const DAY: i64 = 86_400_000;

/// 2026-08-31（周一）00:00:00 +08:00，即 2026-08-31 ~ 2026-09-06 这一周的 W1 起点。
const MON_DAY: i64 = 1_788_105_600_000;
/// 2026-08-31 09:30:00 +08:00。
const MON_0930: i64 = 1_788_139_800_000;
const MON_0931: i64 = MON_0930 + MIN;
/// 2026-08-31 15:00:00 +08:00。
const MON_1500: i64 = 1_788_159_600_000;
/// 2026-09-07（下周一）00:00:00 +08:00。
const NEXT_MON_DAY: i64 = 1_788_710_400_000;
/// 2026-09-07 09:30:00 +08:00。
const NEXT_MON_0930: i64 = 1_788_744_600_000;

/// 2026-09-01（周二，1 号）00:00:00 +08:00，即 9 月 Month1 起点。
const SEP1_DAY: i64 = 1_788_192_000_000;
/// 2026-09-01 09:30:00 +08:00。
const SEP1_0930: i64 = 1_788_226_200_000;
/// 2026-09-01 15:00:00 +08:00。
const SEP1_1500: i64 = 1_788_246_000_000;
/// 2026-09-02 09:30:00 +08:00。
const SEP2_0930: i64 = 1_788_312_600_000;
/// 2026-10-01（周四）00:00:00 +08:00。
const OCT1_DAY: i64 = 1_790_784_000_000;
/// 2026-10-01 09:30:00 +08:00。
const OCT1_0930: i64 = 1_790_818_200_000;

fn sample_symbol() -> Symbol {
    symbol(Market::A, "560010")
}

fn quote(ts: i64, price: f64, volume: f64, amount: f64) -> Quote {
    Quote {
        ts: Some(ts),
        price: Some(price),
        open: Some(price),
        high: Some(price),
        low: Some(price),
        pre_close: Some(price),
        volume: Some(volume),
        amount: Some(amount),
        in_vol: None,
        out_vol: None,
    }
}

fn period_is(period: Period) -> impl Fn(&Kline) -> bool {
    move |k| k.period == Some(period as i32)
}

fn active_of(agg: &KlineAggregator, symbol: &Symbol, period: Period) -> Option<Kline> {
    agg.active_klines_for_symbol(symbol)
        .into_iter()
        .find(|k| k.period == Some(period as i32))
}

#[test]
fn monday_finalize_day_excludes_w1_and_w1_closes_only_on_next_week_rollover() {
    let mut agg = KlineAggregator::new(vec![Period::M1, Period::W1]);
    let s = sample_symbol();
    assert_eq!(NEXT_MON_DAY - MON_DAY, 7 * DAY);

    // 周一 09:30 首样本：建立 M1(09:30) 与 W1(周一零点)。
    let first = agg.feed(&s, &quote(MON_0930, 10.0, 1_000.0, 10_000.0));
    assert!(first.is_empty(), "首样本不应 finalize 任何 bar: {first:?}");

    // 周一 09:31 样本：09:30 M1 由 feed rollover 收口，W1 更新。
    let rolled = agg.feed(&s, &quote(MON_0931, 10.5, 1_500.0, 15_000.0));
    assert_eq!(rolled.len(), 1, "应只收 09:30 M1: {rolled:?}");
    assert_eq!(rolled[0].period, Some(Period::M1 as i32));
    assert_eq!(rolled[0].ts, Some(MON_0930));

    // 周一收盘：只收归属周一的 M1(09:31)，不得早收 W1。
    let finalized = agg.finalize_day(MON_DAY);
    assert_eq!(
        finalized.len(),
        1,
        "只能 finalize 归属周一的 M1，W1 不得出现: {finalized:?}"
    );
    assert_eq!(finalized[0].period, Some(Period::M1 as i32));
    assert_eq!(finalized[0].ts, Some(MON_0931));
    assert_eq!(finalized[0].close, Some(10.5));
    assert!(
        finalized.iter().all(|k| !period_is(Period::W1)(k)),
        "W1 不得出现在 finalize_day 返回值中: {finalized:?}"
    );

    // W1 仍 active，且数据未被早收/覆盖。
    let active = agg.active_klines_for_symbol(&s);
    assert_eq!(active.len(), 1, "W1 必须保持 active: {active:?}");
    let w1 = &active[0];
    assert_eq!(w1.period, Some(Period::W1 as i32));
    assert_eq!(w1.ts, Some(MON_DAY));
    assert_eq!(w1.open, Some(10.0));
    assert_eq!(w1.high, Some(10.5));
    assert_eq!(w1.low, Some(10.0));
    assert_eq!(w1.close, Some(10.5));
    assert_eq!(w1.volume, Some(500.0));
    assert_eq!(w1.amount, Some(5_000.0));

    // 周一 15:00 样本：当日已关闭，必须被忽略且不改 W1。
    let ignored = agg.feed(&s, &quote(MON_1500, 99.0, 9_000.0, 900_000.0));
    assert!(ignored.is_empty(), "收盘后同日样本应被忽略: {ignored:?}");
    let active = agg.active_klines_for_symbol(&s);
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].ts, Some(MON_DAY));
    assert_eq!(active[0].close, Some(10.5));
    assert_eq!(active[0].volume, Some(500.0));

    // 周二 09:30 样本：更新同一 W1（ts 仍为周一零点），不 finalize。
    let tue = agg.feed(&s, &quote(SEP1_0930, 11.0, 2_000.0, 20_000.0));
    assert!(
        tue.is_empty(),
        "周二样本不应 finalize W1（或旧 M1）: {tue:?}"
    );
    let w1 = active_of(&agg, &s, Period::W1).expect("W1 应仍 active");
    assert_eq!(w1.ts, Some(MON_DAY), "周二样本必须更新同一 W1");
    assert_eq!(w1.open, Some(10.0));
    assert_eq!(w1.high, Some(11.0));
    assert_eq!(w1.low, Some(10.0));
    assert_eq!(w1.close, Some(11.0));
    assert_eq!(w1.volume, Some(1_000.0), "累计 2000 - 周一基线 1000");
    assert_eq!(w1.amount, Some(10_000.0));

    // 下周一 09:30 样本：触发 rollover，才收上周 W1（ts=上周一，含周一+周二数据）。
    let next = agg.feed(&s, &quote(NEXT_MON_0930, 12.0, 2_500.0, 25_000.0));
    let w1_done: Vec<&Kline> = next.iter().filter(|k| period_is(Period::W1)(k)).collect();
    assert_eq!(w1_done.len(), 1, "rollover 应恰好收出一条 W1: {next:?}");
    let w1 = w1_done[0];
    assert_eq!(w1.ts, Some(MON_DAY), "收口的 W1 ts 应为上周一零点");
    assert_eq!(w1.open, Some(10.0));
    assert_eq!(w1.high, Some(11.0));
    assert_eq!(w1.low, Some(10.0));
    assert_eq!(w1.close, Some(11.0));
    assert_eq!(w1.volume, Some(1_000.0));
    assert_eq!(w1.amount, Some(10_000.0));

    let w1_new = active_of(&agg, &s, Period::W1).expect("新 W1 应 active");
    assert_eq!(w1_new.ts, Some(NEXT_MON_DAY), "active 新 W1 ts=下周一零点");
    assert_eq!(w1_new.open, Some(12.0));
    assert_eq!(w1_new.close, Some(12.0));
    assert_eq!(w1_new.volume, Some(0.0), "新 W1 首样本只建基线");
}

#[test]
fn first_of_month_finalize_day_excludes_month1_and_month1_closes_only_on_next_month_rollover() {
    let mut agg = KlineAggregator::new(vec![Period::M1, Period::Month1]);
    let s = sample_symbol();

    // 2026-09-01（周二，1 号）09:30：建立 M1 与 Month1(9/1 零点)。
    let first = agg.feed(&s, &quote(SEP1_0930, 10.0, 1_000.0, 10_000.0));
    assert!(first.is_empty(), "首样本不应 finalize 任何 bar: {first:?}");

    // 9/1 收盘：只收 M1，不得早收 Month1。
    let finalized = agg.finalize_day(SEP1_DAY);
    assert_eq!(
        finalized.len(),
        1,
        "只应 finalize M1，Month1 不得出现: {finalized:?}"
    );
    assert_eq!(finalized[0].period, Some(Period::M1 as i32));
    assert_eq!(finalized[0].ts, Some(SEP1_0930));
    assert_eq!(finalized[0].close, Some(10.0));
    assert!(
        finalized.iter().all(|k| !period_is(Period::Month1)(k)),
        "Month1 不得出现在 finalize_day 返回值中: {finalized:?}"
    );

    let month = active_of(&agg, &s, Period::Month1).expect("Month1 必须保持 active");
    assert_eq!(month.ts, Some(SEP1_DAY));
    assert_eq!(month.open, Some(10.0));
    assert_eq!(month.close, Some(10.0));
    assert_eq!(month.volume, Some(0.0));

    // 9/2 09:30：更新同一 Month1（ts 仍 9/1），不 finalize Month1。
    let sep2 = agg.feed(&s, &quote(SEP2_0930, 10.5, 1_500.0, 15_000.0));
    assert!(
        sep2.iter().all(|k| !period_is(Period::Month1)(k)),
        "9/2 样本不得 finalize Month1: {sep2:?}"
    );
    let month = active_of(&agg, &s, Period::Month1).expect("Month1 应仍 active");
    assert_eq!(month.ts, Some(SEP1_DAY));
    assert_eq!(month.open, Some(10.0));
    assert_eq!(month.high, Some(10.5));
    assert_eq!(month.low, Some(10.0));
    assert_eq!(month.close, Some(10.5));
    assert_eq!(month.volume, Some(500.0));
    assert_eq!(month.amount, Some(5_000.0));
    assert_eq!(SEP1_DAY, 1_788_192_000_000);
    assert_eq!(OCT1_DAY, 1_790_784_000_000);

    // 10/1（周四）09:30：rollover 才收 9 月 Month1（ts=9/1）。
    let oct = agg.feed(&s, &quote(OCT1_0930, 11.0, 2_000.0, 20_000.0));
    let month_done: Vec<&Kline> = oct
        .iter()
        .filter(|k| period_is(Period::Month1)(k))
        .collect();
    assert_eq!(
        month_done.len(),
        1,
        "rollover 应恰好收出一条 Month1: {oct:?}"
    );
    let m = month_done[0];
    assert_eq!(m.ts, Some(SEP1_DAY), "收口的 Month1 ts 应为 9/1 零点");
    assert_eq!(m.open, Some(10.0));
    assert_eq!(m.high, Some(10.5));
    assert_eq!(m.low, Some(10.0));
    assert_eq!(m.close, Some(10.5));
    assert_eq!(m.volume, Some(500.0));
    assert_eq!(m.amount, Some(5_000.0));

    let month_new = active_of(&agg, &s, Period::Month1).expect("新 Month1 应 active");
    assert_eq!(
        month_new.ts,
        Some(OCT1_DAY),
        "active 新 Month1 ts=10/1 零点"
    );
    assert_eq!(month_new.open, Some(11.0));
    assert_eq!(month_new.close, Some(11.0));
    assert_eq!(month_new.volume, Some(0.0));
}

#[test]
fn d1_regression_finalize_day_still_finalizes_d1_and_closes_day() {
    let mut agg = KlineAggregator::new(vec![Period::D1]);
    let s = sample_symbol();

    let first = agg.feed(&s, &quote(MON_0930, 10.0, 1_000.0, 10_000.0));
    assert!(first.is_empty());
    let second = agg.feed(&s, &quote(MON_0931, 11.0, 2_000.0, 20_000.0));
    assert!(second.is_empty());

    let finalized = agg.finalize_day(MON_DAY);
    assert_eq!(finalized.len(), 1, "D1 应被 finalize: {finalized:?}");
    assert_eq!(finalized[0].period, Some(Period::D1 as i32));
    assert_eq!(finalized[0].ts, Some(MON_DAY));
    assert_eq!(finalized[0].open, Some(10.0));
    assert_eq!(finalized[0].high, Some(11.0));
    assert_eq!(finalized[0].low, Some(10.0));
    assert_eq!(finalized[0].close, Some(11.0));
    assert_eq!(finalized[0].volume, Some(1_000.0));
    assert_eq!(finalized[0].amount, Some(10_000.0));

    // closed 后同日样本忽略。
    let after = agg.feed(&s, &quote(MON_1500, 12.0, 3_000.0, 30_000.0));
    assert!(after.is_empty(), "closed 后同日样本应被忽略: {after:?}");
    assert_eq!(agg.active_bar_count(), 0);
}

#[test]
fn w1_only_finalize_day_returns_empty_keeps_w1_active_and_marks_day_closed() {
    let mut agg = KlineAggregator::new(vec![Period::W1]);
    let s = sample_symbol();

    let first = agg.feed(&s, &quote(MON_0930, 10.0, 1_000.0, 10_000.0));
    assert!(first.is_empty());
    assert_eq!(agg.active_bar_count(), 1);

    // 契约 1：只配 [W1] 时 finalize_day 不得收/移除 W1，返回空。
    let finalized = agg.finalize_day_with_symbols(MON_DAY);
    assert!(
        finalized.is_empty(),
        "只配 [W1] 时 finalize_day_with_symbols 必须返回空: {finalized:?}"
    );

    // 契约 1/3：W1 仍 active。
    let active = agg.active_klines_for_symbol(&s);
    assert_eq!(active.len(), 1, "W1 必须保持 active: {active:?}");
    assert_eq!(active[0].period, Some(Period::W1 as i32));
    assert_eq!(active[0].ts, Some(MON_DAY));
    assert_eq!(active[0].close, Some(10.0));

    // 契约 3：closed_days 仍要打标 —— 当日更晚样本被忽略，W1 不得被改。
    let ignored = agg.feed(&s, &quote(MON_1500, 10.8, 1_800.0, 18_000.0));
    assert!(ignored.is_empty(), "close 后同日样本应被忽略: {ignored:?}");
    let active = agg.active_klines_for_symbol(&s);
    assert_eq!(active.len(), 1, "W1 不得被收盘后样本改掉或移除: {active:?}");
    assert_eq!(active[0].ts, Some(MON_DAY));
    assert_eq!(active[0].close, Some(10.0));
    assert_eq!(active[0].volume, Some(0.0));

    // 契约 2：finalize_all 仍收 W1。
    let all = agg.finalize_all();
    assert_eq!(all.len(), 1, "finalize_all 应收回 W1: {all:?}");
    assert_eq!(all[0].period, Some(Period::W1 as i32));
    assert_eq!(all[0].ts, Some(MON_DAY));
    assert_eq!(all[0].close, Some(10.0));
    assert_eq!(agg.active_bar_count(), 0);
}

#[test]
fn month1_only_finalize_day_returns_empty_keeps_month1_active_and_marks_day_closed() {
    let mut agg = KlineAggregator::new(vec![Period::Month1]);
    let s = sample_symbol();

    let first = agg.feed(&s, &quote(SEP1_0930, 10.0, 1_000.0, 10_000.0));
    assert!(first.is_empty());
    assert_eq!(agg.active_bar_count(), 1);

    let finalized = agg.finalize_day(SEP1_DAY);
    assert!(
        finalized.is_empty(),
        "只配 [Month1] 时 finalize_day 必须返回空: {finalized:?}"
    );

    let active = agg.active_klines_for_symbol(&s);
    assert_eq!(active.len(), 1, "Month1 必须保持 active: {active:?}");
    assert_eq!(active[0].period, Some(Period::Month1 as i32));
    assert_eq!(active[0].ts, Some(SEP1_DAY));
    assert_eq!(active[0].close, Some(10.0));

    let ignored = agg.feed(&s, &quote(SEP1_1500, 10.8, 1_800.0, 18_000.0));
    assert!(ignored.is_empty(), "close 后同日样本应被忽略: {ignored:?}");
    let active = agg.active_klines_for_symbol(&s);
    assert_eq!(
        active.len(),
        1,
        "Month1 不得被收盘后样本改掉或移除: {active:?}"
    );
    assert_eq!(active[0].ts, Some(SEP1_DAY));
    assert_eq!(active[0].close, Some(10.0));
    assert_eq!(active[0].volume, Some(0.0));

    let all = agg.finalize_all();
    assert_eq!(all.len(), 1, "finalize_all 应收回 Month1: {all:?}");
    assert_eq!(all[0].period, Some(Period::Month1 as i32));
    assert_eq!(all[0].ts, Some(SEP1_DAY));
    assert_eq!(all[0].close, Some(10.0));
    assert_eq!(agg.active_bar_count(), 0);
}
