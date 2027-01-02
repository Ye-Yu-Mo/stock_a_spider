//! K 线聚合器：按 `(symbol, period)` 维护当前 bar，样本流 → OHLCV。
//!
//! 聚合语义（M3 定案）：
//! - `volume`/`amount` 使用累计量差分：`当前累计 - bar 起点累计`；
//! - bar 边界按 `Period` 对齐，越界 finalize；
//! - 收盘后样本归入当日 bar，但已 finalize 的 bar 不再改动；
//! - 重启用 `klines` 表最新未收 bar seed，避免缺口。
//!
//! 协议 `Quote`/`Kline` 的 OHLCV 字段是 `Option<T>`（proto3 optional），但 spider 内
//! 这些字段恒为 `Some`（源解析/DB NOT NULL 保证）；此处用 `expect` 表达该不变量。

use chrono::{Datelike, Duration, FixedOffset, NaiveDate, TimeZone};
use market_protocol::v1::{Kline, Period, Quote, Symbol};
use std::collections::{HashMap, HashSet};

/// 东八区偏移。
const CN_TZ_OFFSET_SECS: i32 = 8 * 3600;
const DAY_MS: i64 = 86_400_000;

/// 单个进行中的 bar。
#[derive(Debug, Clone)]
struct Bar {
    symbol: Symbol,
    period: Period,
    ts: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    /// 已知的 bar 起点累计量；`None` 表示从 DB seed 后尚未用首个新样本校准基线。
    start_volume: Option<f64>,
    volume: f64,
    start_amount: Option<f64>,
    amount: f64,
}

impl Bar {
    fn update(&mut self, quote: &Quote) {
        let price = quote.price.expect("quote price present");
        let volume = quote.volume.expect("quote volume present");
        let amount = quote.amount.expect("quote amount present");

        self.high = self.high.max(price);
        self.low = self.low.min(price);
        self.close = price;

        match self.start_volume {
            Some(start) => {
                let diff = volume - start;
                if diff >= 0.0 {
                    self.volume = diff;
                } else {
                    // 源累计量回退（新交易日/源重置）：以当前值为新基线，避免负量。
                    self.start_volume = Some(volume);
                    self.volume = 0.0;
                }
            }
            None => {
                // seed 恢复时只知道已聚合 volume，不知道原始起点累计。
                // 用首个新样本反推基线：起点累计 ≈ 当前累计 - 已聚合 volume。
                let baseline = (volume - self.volume).max(0.0);
                self.start_volume = Some(baseline);
                self.volume = volume - baseline;
            }
        }

        match self.start_amount {
            Some(start) => {
                let diff = amount - start;
                if diff >= 0.0 {
                    self.amount = diff;
                } else {
                    self.start_amount = Some(amount);
                    self.amount = 0.0;
                }
            }
            None => {
                let baseline = (amount - self.amount).max(0.0);
                self.start_amount = Some(baseline);
                self.amount = amount - baseline;
            }
        }
    }

    fn to_kline(&self) -> Kline {
        Kline {
            ts: Some(self.ts),
            period: Some(self.period as i32),
            open: Some(self.open),
            high: Some(self.high),
            low: Some(self.low),
            close: Some(self.close),
            volume: Some(self.volume),
            amount: Some(self.amount),
            turnover: None,
            pre_close: None,
        }
    }
}

/// K 线聚合器。
#[derive(Debug, Default, Clone)]
pub struct KlineAggregator {
    periods: Vec<Period>,
    bars: HashMap<(Symbol, Period), Bar>,
    closed_days: HashSet<(Symbol, i64)>,
}

impl KlineAggregator {
    /// 新建聚合器，按配置周期聚合。
    pub fn new(periods: Vec<Period>) -> Self {
        let mut seen = HashSet::new();
        let periods = periods
            .into_iter()
            .filter(|p| seen.insert(*p))
            .collect::<Vec<_>>();
        Self {
            periods,
            bars: HashMap::new(),
            closed_days: HashSet::new(),
        }
    }

    /// 当前进行中的 bar 数量（测试/观测用）。
    pub fn active_bar_count(&self) -> usize {
        self.bars.len()
    }

    /// 返回某标的当前所有进行中 bar 的只读快照，供 write-through 落库。
    pub fn active_klines_for_symbol(&self, symbol: &Symbol) -> Vec<Kline> {
        self.bars
            .iter()
            .filter(|((s, _), _)| s == symbol)
            .map(|(_, bar)| bar.to_kline())
            .collect()
    }

    /// 从已有 kline seed 当前未收 bar。
    pub fn seed(&mut self, symbol: Symbol, period: Period, kline: Kline) {
        if !self.periods.contains(&period) {
            self.periods.push(period);
        }
        let bar = Bar {
            symbol: symbol.clone(),
            period,
            ts: kline.ts.expect("kline ts present"),
            open: kline.open.expect("kline open present"),
            high: kline.high.expect("kline high present"),
            low: kline.low.expect("kline low present"),
            close: kline.close.expect("kline close present"),
            start_volume: None,
            volume: kline.volume.expect("kline volume present"),
            start_amount: None,
            amount: kline.amount.expect("kline amount present"),
        };
        self.bars.insert((symbol, period), bar);
    }

    /// 喂入一个行情快照，返回被 finalize 的 K 线。
    ///
    /// 同一交易日已收盘（调用过 `finalize_all`/`finalize_day`）后的样本不再改动已收 bar。
    pub fn feed(&mut self, symbol: &Symbol, quote: &Quote) -> Vec<Kline> {
        // 无效价（缺失/非有限/≤0）样本整条忽略：不建/不改 bar、不 rollover、不动 closed_days。
        if !valid_price(quote.price) {
            return Vec::new();
        }
        let day = cn_day_start(quote.ts.expect("quote ts present"));
        if self.closed_days.contains(&(symbol.clone(), day)) {
            return Vec::new();
        }

        let mut finalized = Vec::new();
        let periods = self.periods.clone();
        for period in periods {
            let key = (symbol.clone(), period);
            let bar_start = bar_start_for(period, quote.ts.expect("quote ts present"));

            if let Some(bar) = self.bars.get(&key) {
                if bar.ts == bar_start {
                    self.bars
                        .get_mut(&key)
                        .expect("just borrowed")
                        .update(quote);
                } else if bar.ts < bar_start {
                    finalized.push(bar.to_kline());
                    self.bars.remove(&key);
                    self.start_bar(symbol.clone(), period, quote);
                }
                // bar.ts > bar_start：乱序/陈旧样本，忽略。
            } else {
                self.start_bar(symbol.clone(), period, quote);
            }
        }
        finalized
    }

    /// 收盘：finalize 指定交易日内的所有未收 bar，并标记该日已关闭。
    pub fn finalize_day(&mut self, day_start: i64) -> Vec<Kline> {
        self.finalize_day_with_symbols(day_start)
            .into_iter()
            .map(|(_, kline)| kline)
            .collect()
    }

    /// 收盘 finalize，同时返回标的，供落库使用。
    ///
    /// 只收归属该交易日（`bar.ts ∈ [day_start, day_start + DAY_MS)`）且周期 ≤ 1 天
    /// （M1–M60/D1）的 bar；W1/Month1 保持 active，由 `feed` 新周期首个样本 rollover
    /// 或 `finalize_all` 收口。凡当前有任意 bar 的标的都标记该日已关闭。
    pub fn finalize_day_with_symbols(&mut self, day_start: i64) -> Vec<(Symbol, Kline)> {
        let symbols = self
            .bars
            .keys()
            .map(|(symbol, _)| symbol.clone())
            .collect::<HashSet<_>>();
        let keys = self
            .bars
            .iter()
            .filter(|(_, bar)| bar_is_due_for_day(day_start, bar))
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();

        let mut finalized = Vec::new();
        for key in keys {
            if let Some(bar) = self.bars.remove(&key) {
                finalized.push((bar.symbol.clone(), bar.to_kline()));
            }
        }
        for symbol in symbols {
            self.closed_days.insert((symbol, day_start));
        }
        finalized
    }

    /// 关闭所有未收 bar（进程退出/测试收尾）。
    pub fn finalize_all(&mut self) -> Vec<Kline> {
        let bars = self.bars.drain().map(|(_, bar)| bar).collect::<Vec<_>>();
        let mut finalized = Vec::new();
        for bar in bars {
            let day = cn_day_start(bar.ts);
            self.closed_days.insert((bar.symbol.clone(), day));
            finalized.push(bar.to_kline());
        }
        finalized
    }

    fn start_bar(&mut self, symbol: Symbol, period: Period, quote: &Quote) {
        let price = quote.price.expect("quote price present");
        let volume = quote.volume.expect("quote volume present");
        let amount = quote.amount.expect("quote amount present");
        let bar = Bar {
            symbol: symbol.clone(),
            period,
            ts: bar_start_for(period, quote.ts.expect("quote ts present")),
            open: price,
            high: price,
            low: price,
            close: price,
            start_volume: Some(volume),
            volume: 0.0,
            start_amount: Some(amount),
            amount: 0.0,
        };
        self.bars.insert((symbol, period), bar);
    }
}

/// `finalize_day` 的 due 判据：bar 起点归属该交易日，且周期不超过 1 天。
/// W1/Month1（及 Unspecified）不在此收口，保持 active 走 rollover / `finalize_all`。
fn bar_is_due_for_day(day_start: i64, bar: &Bar) -> bool {
    let in_day = bar.ts >= day_start && bar.ts < day_start + DAY_MS;
    let at_most_one_day = matches!(
        bar.period,
        Period::M1 | Period::M5 | Period::M15 | Period::M30 | Period::M60 | Period::D1
    );
    in_day && at_most_one_day
}

/// 有效价格：`Some(p)` 且 `p` 有限且 `> 0`；缺失/NaN/Inf/≤0 均无效。
pub fn valid_price(price: Option<f64>) -> bool {
    price.is_some_and(|p| p.is_finite() && p > 0.0)
}

/// 东八区某 epoch ms 的当日零点。
pub fn cn_day_start(ts: i64) -> i64 {
    let tz = FixedOffset::east_opt(CN_TZ_OFFSET_SECS).expect("+08:00 offset valid");
    let date = tz.timestamp_millis_opt(ts).unwrap().naive_local().date();
    cn_day_start_for_date(date)
}

/// 东八区某自然日的零点 epoch ms。
pub fn cn_day_start_for_date(day: NaiveDate) -> i64 {
    let tz = FixedOffset::east_opt(CN_TZ_OFFSET_SECS).expect("+08:00 offset valid");
    let midnight = day.and_hms_opt(0, 0, 0).expect("midnight valid");
    tz.from_local_datetime(&midnight)
        .single()
        .expect("midnight maps to exactly one timestamp")
        .timestamp_millis()
}

/// bar 起点：分钟/小时按 epoch 对齐；日/周/月按东八区自然日对齐。
pub(crate) fn bar_start_for(period: Period, ts: i64) -> i64 {
    match period {
        Period::M1 => ts - ts.rem_euclid(60_000),
        Period::M5 => ts - ts.rem_euclid(300_000),
        Period::M15 => ts - ts.rem_euclid(900_000),
        Period::M30 => ts - ts.rem_euclid(1_800_000),
        Period::M60 => ts - ts.rem_euclid(3_600_000),
        Period::D1 => cn_day_start(ts),
        Period::W1 => cn_week_start(ts),
        Period::Month1 => cn_month_start(ts),
        Period::Unspecified => ts,
    }
}

fn cn_week_start(ts: i64) -> i64 {
    let tz = FixedOffset::east_opt(CN_TZ_OFFSET_SECS).expect("+08:00 offset valid");
    let dt = tz.timestamp_millis_opt(ts).unwrap();
    let date = dt.naive_local().date();
    let days_from_monday = i64::from(date.weekday().num_days_from_monday());
    let monday = date - Duration::days(days_from_monday);
    let midnight = monday.and_hms_opt(0, 0, 0).expect("midnight valid");
    tz.from_local_datetime(&midnight)
        .single()
        .expect("midnight maps to exactly one timestamp")
        .timestamp_millis()
}

fn cn_month_start(ts: i64) -> i64 {
    let tz = FixedOffset::east_opt(CN_TZ_OFFSET_SECS).expect("+08:00 offset valid");
    let dt = tz.timestamp_millis_opt(ts).unwrap();
    let date = dt.naive_local().date();
    let first = NaiveDate::from_ymd_opt(date.year(), date.month(), 1).expect("first day valid");
    let midnight = first.and_hms_opt(0, 0, 0).expect("midnight valid");
    tz.from_local_datetime(&midnight)
        .single()
        .expect("midnight maps to exactly one timestamp")
        .timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;
    use market_protocol::v1::Market;

    fn symbol() -> Symbol {
        crate::symbol::symbol(Market::A, "560010")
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

    const T0: i64 = 1_787_880_600_000; // 2026-08-28 09:30:00 +08:00
    const MIN: i64 = 60_000;

    #[test]
    fn aggregates_1m_ohlcv_and_volume_diff() {
        let mut agg = KlineAggregator::new(vec![Period::M1]);
        let s = symbol();

        // 第一根 09:30 bar：首样本 volume=0，后续按累计量差分。
        agg.feed(&s, &quote(T0, 10.0, 1_000.0, 10_000.0));
        let finalized = agg.feed(&s, &quote(T0 + 20_000, 10.5, 1_500.0, 15_000.0));
        assert!(finalized.is_empty());

        // 09:31 第一样本触发 09:30 bar finalize。
        let finalized = agg.feed(&s, &quote(T0 + MIN, 10.8, 1_800.0, 18_000.0));
        assert_eq!(finalized.len(), 1);
        let k = &finalized[0];
        assert_eq!(k.ts, Some(T0));
        assert_eq!(k.period, Some(Period::M1 as i32));
        assert_eq!(k.open, Some(10.0));
        assert_eq!(k.high, Some(10.5));
        assert_eq!(k.low, Some(10.0));
        assert_eq!(k.close, Some(10.5));
        assert_eq!(k.volume, Some(500.0));
        assert_eq!(k.amount, Some(5_000.0));

        // 新 bar 当前存在。
        assert_eq!(agg.active_bar_count(), 1);
    }

    #[test]
    fn volume_diff_handles_first_mid_bar_and_pause() {
        let mut agg = KlineAggregator::new(vec![Period::M5]);
        let s = symbol();

        // 第一样本在 09:31（bar 起点 09:30），volume=0。
        agg.feed(&s, &quote(T0 + MIN, 10.0, 5_000.0, 50_000.0));
        // 同 bar 内下一样本在 09:33，volume=1000。
        agg.feed(&s, &quote(T0 + 3 * MIN, 10.1, 6_000.0, 60_000.0));
        // 09:36 触发 09:30-09:35 bar finalize。
        let finalized = agg.feed(&s, &quote(T0 + 6 * MIN, 10.2, 7_000.0, 70_000.0));
        assert_eq!(finalized.len(), 1);
        assert_eq!(finalized[0].ts, Some(T0));
        assert_eq!(finalized[0].volume, Some(1_000.0));
        assert_eq!(finalized[0].close, Some(10.1));
    }

    #[test]
    fn daily_close_belongs_to_current_day_and_after_hours_does_not_reopen() {
        let mut agg = KlineAggregator::new(vec![Period::D1]);
        let s = symbol();
        // 使用真实当日零点：T0 - 9*3600_000 - 30*60_000
        let day_start = T0 - 9 * 3_600_000 - 30 * 60_000;
        let open_ts = day_start + 9 * 3_600_000 + 30 * 60_000;
        assert_eq!(open_ts, T0);

        agg.feed(&s, &quote(open_ts, 10.0, 1_000.0, 10_000.0));
        let finalized = agg.feed(&s, &quote(open_ts + 60_000, 11.0, 2_000.0, 20_000.0));
        assert!(finalized.is_empty());

        // 收盘 finalize。
        let close_ts = day_start + 15 * 3_600_000;
        agg.feed(&s, &quote(close_ts, 11.5, 3_000.0, 30_000.0));
        let finalized = agg.finalize_day(day_start);
        assert_eq!(finalized.len(), 1);
        assert_eq!(finalized[0].ts, Some(day_start));
        assert_eq!(finalized[0].close, Some(11.5));
        assert_eq!(finalized[0].volume, Some(2_000.0));

        // 收盘后样本：不产生新 bar，也不改动已收 bar。
        let after = agg.feed(&s, &quote(close_ts + 60_000, 11.5, 3_000.0, 30_000.0));
        assert!(after.is_empty());
        assert_eq!(agg.active_bar_count(), 0);
    }

    #[test]
    fn finalize_all_closes_days() {
        let mut agg = KlineAggregator::new(vec![Period::M1, Period::D1]);
        let s = symbol();
        agg.feed(&s, &quote(T0, 10.0, 1_000.0, 10_000.0));
        let finalized = agg.finalize_all();
        assert_eq!(finalized.len(), 2);
        assert!(
            agg.feed(&s, &quote(T0 + 30_000, 10.0, 1_000.0, 10_000.0))
                .is_empty()
        );
    }

    #[test]
    fn seed_restores_bar_and_continues_volume_without_double_count() {
        let mut agg = KlineAggregator::new(vec![Period::M1]);
        let s = symbol();
        // DB 中已有 09:30 bar volume=500，amount=5000。
        agg.seed(
            s.clone(),
            Period::M1,
            Kline {
                ts: Some(T0),
                period: Some(Period::M1 as i32),
                open: Some(10.0),
                high: Some(10.5),
                low: Some(10.0),
                close: Some(10.5),
                volume: Some(500.0),
                amount: Some(5_000.0),
                turnover: None,
                pre_close: None,
            },
        );
        // 重启后首个样本累计量 1600：反推基线 1100，volume 保持已入库的 500。
        agg.feed(&s, &quote(T0 + 20_000, 10.6, 1_600.0, 16_000.0));
        // 同一 bar 内再涨 100，聚合 volume 应到 600。
        agg.feed(&s, &quote(T0 + 40_000, 10.65, 1_700.0, 17_000.0));
        // 下一分钟边界 finalize。
        let finalized = agg.feed(&s, &quote(T0 + MIN, 10.7, 1_800.0, 18_000.0));
        assert_eq!(finalized.len(), 1);
        assert_eq!(finalized[0].volume, Some(600.0));
        assert_eq!(finalized[0].amount, Some(6_000.0));
    }
}
