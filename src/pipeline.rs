//! 主数据管道：拉取 → 统一帧发布到 SHM → 落库（ticks/quotes/klines）+ kline 聚合。
//!
//! M6 顺序保证（`docs/a-online-frame-contract.md` §5）：
//! - 正常标的：算 candidate aggregator/tick/klines → **先发布 SHM 帧** → 提交内存状态
//!   （serial/volume/aggregator 前进，避免 PG 失败后重复序号）→ 写 PG 事务；
//! - PG 失败记 `db_failed` 并继续其它标的/下一 cycle，不丢弃已发布帧、不补造缺行；
//! - source 失败整轮返回 Err（无帧无 PG）；stale 标的不发帧不写 PG（`stale++`）；
//! - `finalized=true` 的 bar 只发一次（发布器内存集合追踪），`finalize_day` 失败重试只补 PG。

use crate::config::{Config, ConfigError};
use crate::db::{Db, RetentionStats};
use crate::frame::Kind;
use crate::kline::{KlineAggregator, cn_day_start, valid_price};
use crate::publisher::{PublishResult, Publisher};
use crate::source::{FallbackChain, QuoteData, SourceError};
use market_protocol::v1::{Period, Symbol, Tick};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// 管道错误。
#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error("行情源错误: {0}")]
    Source(#[from] SourceError),
    #[error("数据库错误: {0}")]
    Db(#[from] sqlx::Error),
}

/// Close 分支单步执行结果（M19）：超时 drop future，不标记成功，下一轮重试。
#[derive(Debug, PartialEq, Eq)]
pub enum CloseStep<T> {
    Done(T),
    TimedOut,
    Failed(String),
}

/// 给 Close 分支的单个 future 套 `timeout`：`Ok(v)`→`Done(v)`、`Err(e)`→`Failed(e.to_string())`、
/// 超时→`TimedOut`（future 被 drop）。
pub async fn run_close_step<T, F>(timeout: std::time::Duration, fut: F) -> CloseStep<T>
where
    F: std::future::Future<Output = Result<T, PipelineError>>,
{
    match tokio::time::timeout(timeout, fut).await {
        Ok(Ok(value)) => CloseStep::Done(value),
        Ok(Err(err)) => CloseStep::Failed(err.to_string()),
        Err(_) => CloseStep::TimedOut,
    }
}

/// 单轮 cycle 统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CycleStats {
    pub quotes: usize,
    pub ticks: usize,
    pub klines: usize,
    pub snapshots: usize,
    /// 本轮因 quote 日期不是当日（东八区自然日）或价格无效（缺失/非有限/≤0）而跳过的标的数。
    pub stale: usize,
    /// 本轮成功写入 SHM 的 Quote/Tick/Bar 帧数。
    pub frames_quote: usize,
    pub frames_tick: usize,
    pub frames_bar: usize,
    /// 本轮 SHM 写入/编码失败或超长丢弃数（fail-open）。
    pub shm_errors: usize,
    /// 本轮 PG 事务失败数（fail-open，不阻塞帧与下一 cycle）。
    pub db_failed: usize,
    /// 本轮走 `symbol_id=0` fallback 的帧数。
    pub fallback_symbols: usize,
    /// true=协作停止（deadline 到期，标的边界，0 gap）。
    pub timeout_stopped: bool,
    /// 协作停止时未处理的标的数；未停止为 0。
    pub symbols_skipped: usize,
}

/// 一轮 cycle 所处阶段（可取消安全：保存于 `Pipeline` 自身字段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CyclePhase {
    #[default]
    Idle,
    Fetch,
    Persist,
}

/// 一轮进度快照（`Pipeline::progress()`）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CycleProgress {
    pub phase: CyclePhase,
    pub started_ms: i64,
    pub symbols_total: usize,
    /// SHM 帧已发布 + 内存 serial/volume/aggregator 已提交的标的数（步骤 2 完成）。
    pub symbols_committed: usize,
    /// PG 事务已尝试（成功或 db_failed fail-open）的标的数（步骤 3 完成）。
    pub symbols_done: usize,
    /// persist 阶段在途标的 code（如 `"600000"`）；其它阶段 None。
    pub in_flight_symbol: Option<String>,
}

impl CycleProgress {
    /// 由进度快照计算超时报告。
    pub fn timeout_report(
        &self,
        cycle_timeout_ms: u64,
        elapsed_ms: u64,
        cooperative: bool,
    ) -> TimeoutReport {
        let symbols_dropped = self.symbols_total.saturating_sub(self.symbols_done);
        let pg_rows_dropped = self.symbols_committed.saturating_sub(self.symbols_done);
        TimeoutReport {
            phase: self.phase,
            cooperative,
            cycle_timeout_ms,
            elapsed_ms,
            symbols_total: self.symbols_total,
            symbols_committed: self.symbols_committed,
            symbols_done: self.symbols_done,
            symbols_dropped,
            pg_rows_dropped,
            expected_serial_gaps: pg_rows_dropped,
            inflight_symbol: self.in_flight_symbol.clone(),
        }
    }
}

/// cycle 超时报告（硬取消或协作停止）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimeoutReport {
    pub phase: CyclePhase,
    /// true=协作停止（标的边界）；false=硬取消（future 被 drop）。
    pub cooperative: bool,
    pub cycle_timeout_ms: u64,
    pub elapsed_ms: u64,
    pub symbols_total: usize,
    pub symbols_committed: usize,
    pub symbols_done: usize,
    /// symbols_total - symbols_done。
    pub symbols_dropped: usize,
    /// symbols_committed - symbols_done（预期 0 或 1）。
    pub pg_rows_dropped: usize,
    /// == pg_rows_dropped；仅 PG 缺行，不补造。
    pub expected_serial_gaps: usize,
    pub inflight_symbol: Option<String>,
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
    publisher: Publisher,
    serials: SerialCounter,
    volumes: VolumeTracker,
    legacy_retention_enabled: bool,
    keep_ticks_days: u32,
    keep_klines_days: u32,
    progress: CycleProgress,
}

impl Pipeline {
    /// 新建管道；解析 watchlist/periods 为协议类型，需在首个 cycle 前调用 [`Pipeline::seed`]。
    pub fn new(
        chain: Arc<FallbackChain>,
        db: Db,
        config: Config,
        publisher: Publisher,
    ) -> Result<Self, ConfigError> {
        let symbols = config.to_symbols()?;
        let periods = config.to_periods()?;
        let aggregator = KlineAggregator::new(periods.clone());
        let legacy_retention_enabled = config.legacy_retention_enabled;
        let keep_ticks_days = config.keep_ticks_days;
        let keep_klines_days = config.keep_klines_days;
        Ok(Self {
            chain,
            db,
            symbols,
            periods,
            aggregator,
            publisher,
            serials: SerialCounter::default(),
            volumes: VolumeTracker::default(),
            legacy_retention_enabled,
            keep_ticks_days,
            keep_klines_days,
            progress: CycleProgress::default(),
        })
    }

    /// 当前/最近一轮 cycle 的进度快照；任意时刻可读（取消安全）。
    pub fn progress(&self) -> CycleProgress {
        self.progress.clone()
    }

    /// 应用热更新后的安全运行参数（`shm.enabled`、`legacy_retention_enabled`、`keep_*_days`）。
    pub fn apply_runtime_config(&mut self, config: &Config) {
        self.legacy_retention_enabled = config.legacy_retention_enabled;
        self.keep_ticks_days = config.keep_ticks_days;
        self.keep_klines_days = config.keep_klines_days;
        if let Err(err) = self.publisher.set_enabled(config.shm.enabled) {
            tracing::warn!(error = %err, "热更新 shm.enabled 失败，保留旧状态");
        }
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
                // 仅同 CN 自然日的最新 quote 才可作为今日量基线；跨日旧量不得当今日基线。
                if let Some(quote_ts) = quote.ts
                    && quote_day_matches(now, quote_ts)
                {
                    self.volumes.restore(symbol, day, volume);
                }
            }
        }

        let seed = self
            .db
            .load_seed_klines(&symbols, &self.periods, now)
            .await?;
        let mut seeded: HashSet<(Symbol, Period)> = HashSet::with_capacity(seed.current.len());
        for (symbol, period, kline) in seed.current {
            seeded.insert((symbol.clone(), period));
            self.aggregator.seed(symbol, period, kline);
        }
        // 上一归期 stale bar：仅当该 (symbol, period) 无 current bar 被 seed 时补发一次
        // `finalized=true`（rollover guard：PG 当前窗口行存在 ⇒ 上一归期已在 rollover 收口）。
        // 只发 SHM 帧，不写 PG、不 seed 聚合器（值取 PG 行；同 epoch 由 publisher 去重）。
        for (symbol, period, kline) in seed.stale {
            if seeded.contains(&(symbol.clone(), period)) {
                continue;
            }
            self.publisher.publish_bar(&symbol, &kline, true, now);
        }
        Ok(())
    }

    /// 收盘落库：先发布 finalized bar 帧（只一次），再把最终值写入 `klines`。
    /// PG 失败可重试；重试只补 PG，不重发 `finalized=true` 帧。
    pub async fn finalize_day(&mut self, day_start: i64) -> Result<usize, PipelineError> {
        let mut candidate = self.aggregator.clone();
        let finalized = candidate.finalize_day_with_symbols(day_start);
        let ts_recv_ms = chrono::Utc::now().timestamp_millis();
        for (symbol, kline) in &finalized {
            self.publisher.publish_bar(symbol, kline, true, ts_recv_ms);
        }
        for (symbol, kline) in &finalized {
            self.db.upsert_kline(symbol, kline).await?;
        }
        self.aggregator = candidate;
        Ok(finalized.len())
    }

    /// 内部 retention：默认停用（`legacy_retention_enabled=false` 时返回 `Ok(None)`）；
    /// 启用时保留旧行为清理窗口外 ticks/klines。
    pub async fn run_retention(
        &self,
        now_ms: i64,
    ) -> Result<Option<RetentionStats>, PipelineError> {
        if !self.legacy_retention_enabled {
            return Ok(None);
        }
        let stats = self
            .db
            .retention(self.keep_ticks_days, self.keep_klines_days, now_ms)
            .await?;
        Ok(Some(stats))
    }

    /// 执行一轮完整 cycle。`now_ms` 用于判断来源行情是否为当日（东八区自然日），
    /// 并作为本轮 SHM 帧的 `ts_recv_ms`。等价于 `run_cycle_until(now_ms, None)`。
    pub async fn run_cycle(&mut self, now_ms: i64) -> Result<CycleStats, PipelineError> {
        self.run_cycle_until(now_ms, None).await
    }

    /// 带协作停止的 cycle：`deadline=Some(d)` 时，每个标的开始前（发布任何帧之前）
    /// 若 `now >= d`，停止循环并返回 `Ok(stats)`（`timeout_stopped=true`，
    /// `symbols_skipped`=剩余标的数）；phase 保持 `Persist`、`in_flight=None`，
    /// 本标的及之后标的无帧/无 serial 前进/无 PG（0 gap）。
    pub async fn run_cycle_until(
        &mut self,
        now_ms: i64,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<CycleStats, PipelineError> {
        let symbols = self.symbols.clone();
        if symbols.is_empty() {
            self.progress = CycleProgress::default();
            return Ok(CycleStats::default());
        }

        self.progress = CycleProgress {
            phase: CyclePhase::Fetch,
            started_ms: now_ms,
            symbols_total: symbols.len(),
            symbols_committed: 0,
            symbols_done: 0,
            in_flight_symbol: None,
        };

        let data = match self.chain.fetch_quote_data(&symbols).await {
            Ok(data) => data,
            Err(err) => {
                self.progress.phase = CyclePhase::Idle;
                self.progress.in_flight_symbol = None;
                return Err(err.into());
            }
        };
        let paired = match Self::pair_quote_data_with_symbols(&symbols, data) {
            Ok(paired) => paired,
            Err(err) => {
                self.progress.phase = CyclePhase::Idle;
                self.progress.in_flight_symbol = None;
                return Err(err);
            }
        };

        self.progress.phase = CyclePhase::Persist;
        self.progress.in_flight_symbol = None;

        let mut stats = CycleStats::default();
        let total = paired.len();
        for (index, (symbol, data)) in paired.into_iter().enumerate() {
            if let Some(deadline) = deadline
                && tokio::time::Instant::now() >= deadline
            {
                stats.timeout_stopped = true;
                stats.symbols_skipped = total.saturating_sub(index);
                return Ok(stats);
            }
            let QuoteData { quote, snapshot } = data;
            let quote_ts = quote.ts.expect("quote ts present");
            if !quote_day_matches(now_ms, quote_ts) || !valid_price(quote.price) {
                // 陈旧行情（节假日/源延迟）或无效价（缺失/非有限/≤0）：整条不写帧也不写 PG，
                // 避免覆盖已收盘日线或污染 active bar / SHM last=0。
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
            let mut active_klines = candidate_aggregator.active_klines_for_symbol(&symbol);
            active_klines.sort_by_key(|kline| (kline.ts.unwrap_or(0), kline.period.unwrap_or(0)));

            // 在途标的：发布 SHM 帧之前标记，供硬取消定位。
            self.progress.in_flight_symbol = Some(crate::symbol::code_of(&symbol).to_string());

            // 1) 先发布 SHM 帧（fail-open：失败只计数，不中止 cycle）。
            let quote_result =
                self.publisher
                    .publish_quote(&symbol, &quote, snapshot.as_ref(), now_ms);
            record_publish(&mut stats, Kind::Quote, quote_result);
            let tick_result = self.publisher.publish_tick(&symbol, &tick, now_ms);
            record_publish(&mut stats, Kind::Tick, tick_result);
            for kline in &klines {
                let result = self.publisher.publish_bar(&symbol, kline, true, now_ms);
                record_publish(&mut stats, Kind::Bar, result);
            }
            for kline in &active_klines {
                let result = self.publisher.publish_bar(&symbol, kline, false, now_ms);
                record_publish(&mut stats, Kind::Bar, result);
            }

            // 2) 帧发布后提交内存状态（serial/volume/aggregator 前进，避免重复序号）。
            self.aggregator = candidate_aggregator;
            self.serials.commit(&symbol, day, serial);
            self.volumes.commit(&symbol, day, cumulative);
            self.progress.symbols_committed += 1;

            // 3) 再写 PG 事务；失败记 db_failed 并继续其它标的/下一 cycle，不补造缺行。
            if let Err(err) = self
                .db
                .persist_cycle(&symbol, &tick, &quote, &klines, &active_klines)
                .await
            {
                stats.db_failed += 1;
                tracing::warn!(
                    symbol = %crate::symbol::code_of(&symbol),
                    error = %err,
                    "PG 写入失败（帧已发布，不阻塞后续）"
                );
            }
            self.progress.symbols_done += 1;
            self.progress.in_flight_symbol = None;

            stats.quotes += 1;
            stats.ticks += 1;
            stats.klines += klines.len();
            stats.snapshots += usize::from(snapshot.is_some());
        }

        self.progress.phase = CyclePhase::Idle;
        self.progress.in_flight_symbol = None;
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

fn record_publish(stats: &mut CycleStats, kind: Kind, result: PublishResult) {
    if result.error {
        stats.shm_errors += 1;
        return;
    }
    if !result.written {
        return;
    }
    match kind {
        Kind::Quote => stats.frames_quote += 1,
        Kind::Tick => stats.frames_tick += 1,
        Kind::Bar => stats.frames_bar += 1,
    }
    if result.fallback {
        stats.fallback_symbols += 1;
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
