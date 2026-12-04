//! 主数据管道：拉取 → 落库（ticks/quotes）→ kline 聚合落库 → 推送。
//!
//! 顺序保证：先落库成功再推送；推送失败只记日志/计数，不阻塞下一 cycle。
//! 同一 `ts` 内消息全序：Quote → Tick → Kline → QuoteSnapshot。

use crate::config::ConfigError;
use crate::db::Db;
use crate::kline::{KlineAggregator, cn_day_start};
use crate::push::PushClient;
use crate::source::{FallbackChain, QuoteData, SourceError};
use market_protocol::v1::{Period, Symbol, Tick};
use std::collections::HashMap;
use std::sync::Arc;

/// 管道错误。
#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error("行情源错误: {0}")]
    Source(#[from] SourceError),
    #[error("数据库错误: {0}")]
    Db(#[from] sqlx::Error),
}

/// 单轮 cycle 统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CycleStats {
    pub quotes: usize,
    pub ticks: usize,
    pub klines: usize,
    pub snapshots: usize,
    /// 本轮因 quote 日期不是当日（东八区自然日）而跳过的标的数。
    pub stale: usize,
    /// 兼容字段：本轮每个有行情标的的相关消息都成功进入 WS 内存队列；不代表 socket 写入或对端 ACK。
    pub pushed: usize,
    /// 兼容字段：本轮每个有行情标的至少有一条相关消息未能进入 WS 内存队列。
    pub push_failed: usize,
}

/// 每标的每日 serial 计数器。重启时从 `ticks` 表 `max(serial)` 续接，不重置。
#[derive(Debug, Default)]
struct SerialCounter {
    last: HashMap<(Symbol, i64), i64>,
}

impl SerialCounter {
    fn peek_next(&self, symbol: &Symbol, day_start: i64) -> i64 {
        self.last
            .get(&(symbol.clone(), day_start))
            .copied()
            .unwrap_or(0)
            + 1
    }

    fn commit(&mut self, symbol: &Symbol, day_start: i64, serial: i64) {
        self.last
            .entry((symbol.clone(), day_start))
            .and_modify(|last| *last = (*last).max(serial))
            .or_insert(serial);
    }

    #[cfg(test)]
    fn next(&mut self, symbol: &Symbol, day_start: i64) -> i64 {
        let serial = self.peek_next(symbol, day_start);
        self.commit(symbol, day_start, serial);
        serial
    }

    fn restore(&mut self, symbol: &Symbol, day_start: i64, max: i64) {
        let entry = self.last.entry((symbol.clone(), day_start)).or_insert(0);
        if max > *entry {
            *entry = max;
        }
    }
}

/// 每标的每日累计量基线，用于 tick 增量。
#[derive(Debug, Default)]
struct VolumeTracker {
    last: HashMap<(Symbol, i64), f64>,
}

impl VolumeTracker {
    fn peek_delta(&self, symbol: &Symbol, day_start: i64, cumulative: f64) -> f64 {
        match self.last.get(&(symbol.clone(), day_start)) {
            Some(prev) if cumulative >= *prev => cumulative - *prev,
            // 当日首样本或源累计回退/重置：tick 增量取 0，与 kline 首样本口径一致。
            Some(_) | None => 0.0,
        }
    }

    fn commit(&mut self, symbol: &Symbol, day_start: i64, cumulative: f64) {
        self.last.insert((symbol.clone(), day_start), cumulative);
    }

    #[cfg(test)]
    fn delta(&mut self, symbol: &Symbol, day_start: i64, cumulative: f64) -> f64 {
        let delta = self.peek_delta(symbol, day_start, cumulative);
        self.commit(symbol, day_start, cumulative);
        delta
    }

    fn restore(&mut self, symbol: &Symbol, day_start: i64, cumulative: f64) {
        self.last
            .entry((symbol.clone(), day_start))
            .or_insert(cumulative);
    }
}

/// 行情管道。
pub struct Pipeline {
    chain: Arc<FallbackChain>,
    db: Db,
    symbols: Vec<Symbol>,
    periods: Vec<Period>,
    aggregator: KlineAggregator,
    push: PushClient,
    serials: SerialCounter,
    volumes: VolumeTracker,
}

impl Pipeline {
    /// 新建管道；解析 watchlist/periods 为协议类型，需在首个 cycle 前调用 [`Pipeline::seed`]。
    pub fn new(
        chain: Arc<FallbackChain>,
        db: Db,
        config: crate::config::Config,
        push: PushClient,
    ) -> Result<Self, ConfigError> {
        let symbols = config.to_symbols()?;
        let periods = config.to_periods()?;
        let aggregator = KlineAggregator::new(periods.clone());
        Ok(Self {
            chain,
            db,
            symbols,
            periods,
            aggregator,
            push,
            serials: SerialCounter::default(),
            volumes: VolumeTracker::default(),
        })
    }

    /// 启动恢复：upsert watchlist、恢复 serial 与累计量基线、seed 当前 kline bar。
    pub async fn seed(&mut self) -> Result<(), sqlx::Error> {
        let now = chrono::Utc::now().timestamp_millis();
        self.seed_at(now).await
    }

    /// 可注入时钟的 seed。
    pub async fn seed_at(&mut self, now: i64) -> Result<(), sqlx::Error> {
        let symbols = self.symbols.clone();
        self.db.upsert_symbols(&symbols).await?;

        for symbol in &symbols {
            let day = cn_day_start(now);
            let max = self.db.max_serial(symbol, day).await?;
            self.serials.restore(symbol, day, max);

            if let Some(quote) = self.db.latest_quote(symbol).await? {
                let volume = quote.volume.expect("quote volume present");
                self.volumes.restore(symbol, day, volume);
            }
        }

        let klines = self
            .db
            .load_current_klines(&symbols, &self.periods, now)
            .await?;
        for (symbol, period, kline) in klines {
            self.aggregator.seed(symbol, period, kline);
        }
        Ok(())
    }

    /// 收盘落库：finalize 指定交易日的所有未收 bar，并把最终值写入 `klines`。
    pub async fn finalize_day(&mut self, day_start: i64) -> Result<usize, PipelineError> {
        let mut candidate = self.aggregator.clone();
        let finalized = candidate.finalize_day_with_symbols(day_start);
        for (symbol, kline) in &finalized {
            self.db.upsert_kline(symbol, kline).await?;
        }
        self.aggregator = candidate;
        Ok(finalized.len())
    }

    /// 执行一轮完整 cycle。`now_ms` 用于判断来源行情是否为当日（东八区自然日）。
    pub async fn run_cycle(&mut self, now_ms: i64) -> Result<CycleStats, PipelineError> {
        let symbols = self.symbols.clone();
        if symbols.is_empty() {
            return Ok(CycleStats::default());
        }

        let data = self.chain.fetch_quote_data(&symbols).await?;
        let paired = Self::pair_quote_data_with_symbols(&symbols, data)?;

        let mut stats = CycleStats::default();
        for (symbol, data) in paired {
            let quote = data.quote;
            let quote_ts = quote.ts.expect("quote ts present");
            if !quote_day_matches(now_ms, quote_ts) {
                // 陈旧行情（节假日/源延迟）：整条数据都不写，避免覆盖已收盘日线。
                stats.stale += 1;
                continue;
            }
            let day = cn_day_start(quote_ts);
            let cumulative = quote.volume.expect("quote volume present");
            let tick_volume = self.volumes.peek_delta(&symbol, day, cumulative);
            let serial = self.serials.peek_next(&symbol, day);
            let mut candidate_aggregator = self.aggregator.clone();
            let tick = Tick {
                ts: quote.ts,
                price: quote.price,
                volume: Some(tick_volume),
                buy_price: None,
                sell_price: None,
                inout_flag: None,
                serial: Some(serial),
            };

            let klines = candidate_aggregator.feed(&symbol, &quote);
            let active_klines = candidate_aggregator.active_klines_for_symbol(&symbol);
            // 所有本轮数据库写入在同一事务中完成，成功后才推送。
            self.db
                .persist_cycle(&symbol, &tick, &quote, &klines, &active_klines)
                .await?;

            // 所有数据库写入成功后才提交内存状态；失败时候选状态随本轮丢弃。
            self.aggregator = candidate_aggregator;
            self.serials.commit(&symbol, day, serial);
            self.volumes.commit(&symbol, day, cumulative);

            // 推送失败不进入数据路径。
            let quote_ok = self.push.send_quote(&symbol, &quote);
            let tick_ok = self.push.send_tick(&symbol, &tick);
            let kline_ok = klines
                .iter()
                .all(|kline| self.push.send_kline(&symbol, kline));
            let snapshot_ok = data
                .snapshot
                .as_ref()
                .is_none_or(|snapshot| self.push.send_snapshot(&symbol, snapshot));

            stats.quotes += 1;
            stats.ticks += 1;
            stats.klines += klines.len();
            stats.snapshots += usize::from(data.snapshot.is_some());
            if quote_ok && tick_ok && kline_ok && snapshot_ok {
                stats.pushed += 1;
            } else {
                stats.push_failed += 1;
            }
        }

        Ok(stats)
    }

    /// 只接受完整 batch；部分结果不能在没有 symbol 身份的情况下安全配对。
    fn pair_quote_data_with_symbols(
        symbols: &[Symbol],
        data: Vec<QuoteData>,
    ) -> Result<Vec<(Symbol, QuoteData)>, PipelineError> {
        if data.len() != symbols.len() {
            return Err(PipelineError::Source(SourceError::Unavailable(format!(
                "行情源批量结果不完整: got {}, want {}",
                data.len(),
                symbols.len()
            ))));
        }
        Ok(symbols.iter().cloned().zip(data).collect())
    }
}

/// 判断 quote 时间与当前时间是否属于同一东八区自然日。
pub(crate) fn quote_day_matches(now_ms: i64, quote_ts: i64) -> bool {
    cn_day_start(now_ms) == cn_day_start(quote_ts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use market_protocol::v1::{Market, Quote};

    fn mk_symbol(code: &str) -> Symbol {
        crate::symbol::symbol(Market::A, code)
    }

    #[test]
    fn serial_counter_is_daily_monotonic_and_restart_resumes() {
        let mut counter = SerialCounter::default();
        let s = mk_symbol("560010");
        let day1 = 1_000_000;
        let day2 = day1 + 86_400_000;

        assert_eq!(counter.next(&s, day1), 1);
        assert_eq!(counter.next(&s, day1), 2);
        // 新的一天重新从 1 开始。
        assert_eq!(counter.next(&s, day2), 1);

        // 重启恢复：max=5，下一次应为 6。
        counter.restore(&s, day1, 5);
        assert_eq!(counter.next(&s, day1), 6);
    }

    #[test]
    fn candidate_state_does_not_advance_until_commit() {
        let s = mk_symbol("560010");
        let day = 1_000_000;
        let mut serials = SerialCounter::default();
        let mut volumes = VolumeTracker::default();

        serials.commit(&s, day, 1);
        volumes.commit(&s, day, 100.0);
        assert_eq!(serials.peek_next(&s, day), 2);
        assert_eq!(serials.peek_next(&s, day), 2);
        assert_eq!(volumes.peek_delta(&s, day, 150.0), 50.0);
        assert_eq!(volumes.peek_delta(&s, day, 150.0), 50.0);

        serials.commit(&s, day, 2);
        volumes.commit(&s, day, 150.0);
        assert_eq!(serials.peek_next(&s, day), 3);
        assert_eq!(volumes.peek_delta(&s, day, 180.0), 30.0);
    }

    #[test]
    fn volume_tracker_delta_is_cumulative_difference() {
        let mut tracker = VolumeTracker::default();
        let s = mk_symbol("560010");
        let day = 1_000_000;

        // 当日首个样本与 kline 首样本口径一致：增量 0。
        assert_eq!(tracker.delta(&s, day, 1_000.0), 0.0);
        assert_eq!(tracker.delta(&s, day, 1_500.0), 500.0);
        // 累计量回退/重置时同样取 0，避免虚增。
        assert_eq!(tracker.delta(&s, day, 1_200.0), 0.0);
    }

    #[test]
    fn pairing_requires_complete_batch_and_preserves_input_order() {
        let symbols = [mk_symbol("560010"), mk_symbol("000001")];
        let quote = |price| Quote {
            ts: Some(1),
            price: Some(price),
            open: Some(price),
            high: Some(price),
            low: Some(price),
            pre_close: Some(price),
            volume: Some(0.0),
            amount: Some(0.0),
            in_vol: None,
            out_vol: None,
        };
        let data = vec![
            QuoteData {
                quote: quote(3.2),
                snapshot: None,
            },
            QuoteData {
                quote: quote(10.5),
                snapshot: None,
            },
        ];
        let paired = Pipeline::pair_quote_data_with_symbols(&symbols, data).unwrap();
        assert_eq!(paired[0].0, symbols[0]);
        assert_eq!(paired[0].1.quote.price, Some(3.2));
        assert_eq!(paired[1].0, symbols[1]);
        assert_eq!(paired[1].1.quote.price, Some(10.5));

        let err = Pipeline::pair_quote_data_with_symbols(&symbols, vec![]).unwrap_err();
        assert!(matches!(
            err,
            PipelineError::Source(SourceError::Unavailable(_))
        ));
    }

    #[test]
    fn quote_day_matches_uses_cn_natural_day() {
        // 2026-08-28 09:30 +08:00
        let t0 = 1_787_880_600_000_i64;
        let day_start = cn_day_start(t0);

        // 同一东八区自然日的不同时刻都算当日。
        assert!(quote_day_matches(t0, t0));
        assert!(quote_day_matches(t0, t0 + 3_600_000));
        // 跨日算陈旧。
        assert!(!quote_day_matches(t0 + 86_400_000, t0));

        // 边界：东八区 00:00:00 属于当天，前 1ms 属于前一天。
        assert!(quote_day_matches(day_start, day_start));
        assert!(!quote_day_matches(day_start, day_start - 1));
    }
}
