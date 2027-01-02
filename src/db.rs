//! psql 持久化：schema 迁移 + 幂等写入 + 保留策略。
//!
//! 落库是行情管道的真理来源；`ticks` 表注释明确为“轮询样本序列，非逐笔”。
//!
//! 协议类型（prost 生成）字段是 `Option<T>`：落库时直接 bind `Option`（None 由 NOT NULL
//! 约束拒绝，spider 内部保证行情字段恒为 Some）；市场/周期字符串映射收敛在 [`crate::symbol`]。

use crate::symbol::{
    code_of, market_from_str, market_of, market_to_str, period_from_str, period_to_str, symbol,
};
use market_protocol::v1::{Kline, Period, Quote, Symbol, Tick};
use sqlx::postgres::{PgConnection, PgPoolOptions};
use sqlx::{PgPool, Row};
use std::time::Duration;

/// 默认连接池获取连接超时（毫秒）。
pub const DEFAULT_ACQUIRE_TIMEOUT_MS: u64 = 5_000;
/// 默认每连接 `statement_timeout`（毫秒）。
pub const DEFAULT_STATEMENT_TIMEOUT_MS: u64 = 10_000;

/// 数据库封装。
#[derive(Debug, Clone)]
pub struct Db {
    pool: PgPool,
}

/// 保留清理结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RetentionStats {
    pub ticks_deleted: u64,
    pub klines_deleted: u64,
}

/// 启动 seed 读取结果：当前归期 bar（seed 聚合器）与上一归期 stale bar（补发 finalized）。
#[derive(Debug, Clone, Default)]
pub struct SeedKlines {
    pub current: Vec<(Symbol, Period, Kline)>,
    pub stale: Vec<(Symbol, Period, Kline)>,
}

/// 从 `klines` 表读出的一行，保留原始字符串字段便于还原协议类型。
#[derive(Debug, Clone)]
pub struct KlineRecord {
    pub market: String,
    pub code: String,
    pub period: String,
    pub ts: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub amount: f64,
    pub turnover: Option<f64>,
    pub pre_close: Option<f64>,
}

impl KlineRecord {
    pub fn into_parts(self) -> Result<(Symbol, Period, Kline), String> {
        let symbol = symbol(market_from_str(&self.market)?, self.code);
        let period = period_from_str(&self.period)?;
        let kline = Kline {
            ts: Some(self.ts),
            period: Some(period as i32),
            open: Some(self.open),
            high: Some(self.high),
            low: Some(self.low),
            close: Some(self.close),
            volume: Some(self.volume),
            amount: Some(self.amount),
            turnover: self.turnover,
            pre_close: self.pre_close,
        };
        Ok((symbol, period, kline))
    }
}

impl Db {
    /// 创建连接池（默认 pool acquire 5000ms / 每连接 statement_timeout 10000ms）。
    pub async fn connect(dsn: &str) -> Result<Self, sqlx::Error> {
        Self::connect_with_timeouts(
            dsn,
            Duration::from_millis(DEFAULT_ACQUIRE_TIMEOUT_MS),
            Duration::from_millis(DEFAULT_STATEMENT_TIMEOUT_MS),
        )
        .await
    }

    /// 创建连接池：`acquire_timeout` 为池获取连接超时；`statement_timeout` 在每条新连接
    /// 建立时经 `after_connect` 设置，语句超时只取消语句，不破坏连接池。
    pub async fn connect_with_timeouts(
        dsn: &str,
        acquire_timeout: Duration,
        statement_timeout: Duration,
    ) -> Result<Self, sqlx::Error> {
        let statement_timeout = statement_timeout_set_sql(statement_timeout);
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .acquire_timeout(acquire_timeout)
            .after_connect(move |conn, _meta| {
                let statement_timeout = statement_timeout.clone();
                Box::pin(async move {
                    sqlx::query(&statement_timeout).execute(&mut *conn).await?;
                    Ok(())
                })
            })
            .connect(dsn)
            .await?;
        Ok(Self { pool })
    }

    /// 创建连接到指定 schema 的连接池，供隔离集成测试使用。
    ///
    /// `search_path` 与默认 10000ms `statement_timeout` 在每条连接建立时设置，
    /// 避免连接池中的新连接回到 `public` 或失去语句超时。
    pub async fn connect_in_schema(dsn: &str, schema: &str) -> Result<Self, sqlx::Error> {
        let schema = quote_identifier(schema);
        let search_path = format!("{schema}, public");
        let statement_timeout =
            statement_timeout_set_sql(Duration::from_millis(DEFAULT_STATEMENT_TIMEOUT_MS));
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .after_connect(move |conn, _meta| {
                let schema = schema.clone();
                let search_path = search_path.clone();
                let statement_timeout = statement_timeout.clone();
                Box::pin(async move {
                    sqlx::query(&format!("CREATE SCHEMA IF NOT EXISTS {schema}"))
                        .execute(&mut *conn)
                        .await?;
                    sqlx::query("SELECT set_config('search_path', $1, false)")
                        .bind(search_path)
                        .execute(&mut *conn)
                        .await?;
                    sqlx::query(&statement_timeout).execute(&mut *conn).await?;
                    Ok(())
                })
            })
            .connect(dsn)
            .await?;
        Ok(Self { pool })
    }

    /// 返回底层连接池，便于需要事务/自定义查询的调用方。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// 执行编译期嵌入的迁移脚本；sqlx 迁移表保证重复执行无副作用。
    pub async fn migrate(&self) -> Result<(), sqlx::migrate::MigrateError> {
        static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();
        MIGRATOR.run(&self.pool).await
    }

    /// 启动时 upsert 整个 watchlist。
    pub async fn upsert_symbols(&self, symbols: &[Symbol]) -> Result<(), sqlx::Error> {
        for symbol in symbols {
            self.upsert_symbol(symbol).await?;
        }
        Ok(())
    }

    /// upsert 单个标的。
    pub async fn upsert_symbol(&self, symbol: &Symbol) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO symbols (market, code) VALUES ($1, $2) \
             ON CONFLICT (market, code) DO UPDATE SET updated_at = now()",
        )
        .bind(market_to_str(market_of(symbol)))
        .bind(code_of(symbol))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 幂等写入 tick：同一样本重复落库行数不变。
    pub async fn insert_tick(&self, symbol: &Symbol, tick: &Tick) -> Result<(), sqlx::Error> {
        let mut conn = self.pool.acquire().await?;
        insert_tick_with_conn(&mut conn, symbol, tick).await
    }

    /// 最新快照覆盖写入：`quotes` 每标的单行。
    pub async fn upsert_quote(&self, symbol: &Symbol, quote: &Quote) -> Result<(), sqlx::Error> {
        let mut conn = self.pool.acquire().await?;
        upsert_quote_with_conn(&mut conn, symbol, quote).await
    }

    /// 幂等写 kline：重复 finalize 覆盖同一 bar。
    pub async fn upsert_kline(&self, symbol: &Symbol, kline: &Kline) -> Result<(), sqlx::Error> {
        let mut conn = self.pool.acquire().await?;
        upsert_kline_with_conn(&mut conn, symbol, kline).await
    }

    /// 原子持久化单个标的一轮行情及其 K 线状态。
    pub async fn persist_cycle(
        &self,
        symbol: &Symbol,
        tick: &Tick,
        quote: &Quote,
        finalized_klines: &[Kline],
        active_klines: &[Kline],
    ) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        insert_tick_with_conn(&mut tx, symbol, tick).await?;
        upsert_quote_with_conn(&mut tx, symbol, quote).await?;
        for kline in finalized_klines {
            upsert_kline_with_conn(&mut tx, symbol, kline).await?;
        }
        for kline in active_klines {
            upsert_kline_with_conn(&mut tx, symbol, kline).await?;
        }
        tx.commit().await
    }

    /// 最新一条 quote（重启时恢复 tick 累计量差分基线）。
    pub async fn latest_quote(&self, symbol: &Symbol) -> Result<Option<Quote>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT ts, price, open, high, low, pre_close, volume, amount, in_vol, out_vol \
             FROM quotes WHERE market = $1 AND code = $2",
        )
        .bind(market_to_str(market_of(symbol)))
        .bind(code_of(symbol))
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else {
            return Ok(None);
        };

        Ok(Some(Quote {
            ts: Some(row.get("ts")),
            price: Some(row.get("price")),
            open: Some(row.get("open")),
            high: Some(row.get("high")),
            low: Some(row.get("low")),
            pre_close: Some(row.get("pre_close")),
            volume: Some(row.get("volume")),
            amount: Some(row.get("amount")),
            in_vol: row.get("in_vol"),
            out_vol: row.get("out_vol"),
        }))
    }

    /// 当日 `max(serial)`，用于重启后续接；没有记录返回 0。
    pub async fn max_serial(&self, symbol: &Symbol, day_start: i64) -> Result<i64, sqlx::Error> {
        let max: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(serial), 0) FROM ticks \
             WHERE market = $1 AND code = $2 AND ts >= $3 AND ts < $3 + 86400000",
        )
        .bind(market_to_str(market_of(symbol)))
        .bind(code_of(symbol))
        .bind(day_start)
        .fetch_one(&self.pool)
        .await?;
        Ok(max)
    }

    /// 取某标的某周期最新一条 kline（可能已是收盘 bar，调用方自行判断是否当前 bar）。
    pub async fn latest_kline(
        &self,
        symbol: &Symbol,
        period: Period,
    ) -> Result<Option<KlineRecord>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT market, code, period, ts, open, high, low, close, volume, amount, turnover, pre_close \
             FROM klines \
             WHERE market = $1 AND code = $2 AND period = $3 \
             ORDER BY ts DESC LIMIT 1",
        )
        .bind(market_to_str(market_of(symbol)))
        .bind(code_of(symbol))
        .bind(period_to_str(period))
        .fetch_optional(&self.pool)
        .await?;

        let Some(row) = row else {
            return Ok(None);
        };

        Ok(Some(KlineRecord {
            market: row.get("market"),
            code: row.get("code"),
            period: row.get("period"),
            ts: row.get("ts"),
            open: row.get("open"),
            high: row.get("high"),
            low: row.get("low"),
            close: row.get("close"),
            volume: row.get("volume"),
            amount: row.get("amount"),
            turnover: row.get("turnover"),
            pre_close: row.get("pre_close"),
        }))
    }

    /// 启动时读取各标的/各周期的“当前未收 bar”用于 seed。
    pub async fn load_current_klines(
        &self,
        symbols: &[Symbol],
        periods: &[Period],
        now: i64,
    ) -> Result<Vec<(Symbol, Period, Kline)>, sqlx::Error> {
        Ok(self.load_seed_klines(symbols, periods, now).await?.current)
    }

    /// 启动 seed 查询（只读，每 (symbol, period) 只查一次 `latest_kline`）：
    /// - `record.ts == bar_start_for(period, now)` → `current`；
    /// - `record.ts < bar_start_for(period, now)` → `stale`（上一归期未收口 bar）；
    /// - `record.ts > bar_start_for(period, now)` → 两个列表都不进（时钟回拨/未来行防御）。
    pub async fn load_seed_klines(
        &self,
        symbols: &[Symbol],
        periods: &[Period],
        now: i64,
    ) -> Result<SeedKlines, sqlx::Error> {
        let mut out = SeedKlines::default();
        for symbol in symbols {
            for period in periods {
                let Some(record) = self.latest_kline(symbol, *period).await? else {
                    continue;
                };
                let expected = crate::kline::bar_start_for(*period, now);
                let is_current = record.ts == expected;
                let is_stale = record.ts < expected;
                if !is_current && !is_stale {
                    continue;
                }
                if let Ok(parts) = record.into_parts() {
                    if is_current {
                        out.current.push(parts);
                    } else {
                        out.stale.push(parts);
                    }
                }
            }
        }
        Ok(out)
    }

    /// 保留策略：删除窗口外的 ticks/klines。`now_ms` 供测试注入。
    pub async fn retention(
        &self,
        keep_ticks_days: u32,
        keep_klines_days: u32,
        now_ms: i64,
    ) -> Result<RetentionStats, sqlx::Error> {
        let tick_cutoff = now_ms - i64::from(keep_ticks_days) * 86_400_000;
        let kline_cutoff = now_ms - i64::from(keep_klines_days) * 86_400_000;

        let ticks_deleted = sqlx::query("DELETE FROM ticks WHERE ts < $1")
            .bind(tick_cutoff)
            .execute(&self.pool)
            .await?
            .rows_affected();
        let klines_deleted = sqlx::query("DELETE FROM klines WHERE ts < $1")
            .bind(kline_cutoff)
            .execute(&self.pool)
            .await?
            .rows_affected();

        Ok(RetentionStats {
            ticks_deleted,
            klines_deleted,
        })
    }
}

async fn insert_tick_with_conn(
    conn: &mut PgConnection,
    symbol: &Symbol,
    tick: &Tick,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO ticks (market, code, ts, serial, price, volume) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (market, code, ts, serial) DO NOTHING",
    )
    .bind(market_to_str(market_of(symbol)))
    .bind(code_of(symbol))
    .bind(tick.ts)
    .bind(tick.serial)
    .bind(tick.price)
    .bind(tick.volume)
    .execute(conn)
    .await?;
    Ok(())
}

async fn upsert_quote_with_conn(
    conn: &mut PgConnection,
    symbol: &Symbol,
    quote: &Quote,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO quotes \
           (market, code, ts, price, open, high, low, pre_close, volume, amount, in_vol, out_vol) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
         ON CONFLICT (market, code) DO UPDATE SET \
           ts = EXCLUDED.ts, \
           price = EXCLUDED.price, \
           open = EXCLUDED.open, \
           high = EXCLUDED.high, \
           low = EXCLUDED.low, \
           pre_close = EXCLUDED.pre_close, \
           volume = EXCLUDED.volume, \
           amount = EXCLUDED.amount, \
           in_vol = EXCLUDED.in_vol, \
           out_vol = EXCLUDED.out_vol, \
           updated_at = now()",
    )
    .bind(market_to_str(market_of(symbol)))
    .bind(code_of(symbol))
    .bind(quote.ts)
    .bind(quote.price)
    .bind(quote.open)
    .bind(quote.high)
    .bind(quote.low)
    .bind(quote.pre_close)
    .bind(quote.volume)
    .bind(quote.amount)
    .bind(quote.in_vol)
    .bind(quote.out_vol)
    .execute(conn)
    .await?;
    Ok(())
}

async fn upsert_kline_with_conn(
    conn: &mut PgConnection,
    symbol: &Symbol,
    kline: &Kline,
) -> Result<(), sqlx::Error> {
    let period = kline
        .period
        .and_then(|v| Period::try_from(v).ok())
        .unwrap_or(Period::Unspecified);
    sqlx::query(
        "INSERT INTO klines \
           (market, code, period, ts, open, high, low, close, volume, amount, turnover, pre_close) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
         ON CONFLICT (market, code, period, ts) DO UPDATE SET \
           open = EXCLUDED.open, \
           high = EXCLUDED.high, \
           low = EXCLUDED.low, \
           close = EXCLUDED.close, \
           volume = EXCLUDED.volume, \
           amount = EXCLUDED.amount, \
           turnover = EXCLUDED.turnover, \
           pre_close = EXCLUDED.pre_close",
    )
    .bind(market_to_str(market_of(symbol)))
    .bind(code_of(symbol))
    .bind(period_to_str(period))
    .bind(kline.ts)
    .bind(kline.open)
    .bind(kline.high)
    .bind(kline.low)
    .bind(kline.close)
    .bind(kline.volume)
    .bind(kline.amount)
    .bind(kline.turnover)
    .bind(kline.pre_close)
    .execute(conn)
    .await?;
    Ok(())
}

fn quote_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

/// 生成设置连接级 `statement_timeout` 的 SQL；毫秒数取 `u64`/`u128` 数值，直接内插无注入。
fn statement_timeout_set_sql(timeout: Duration) -> String {
    format!("SET statement_timeout = '{}ms'", timeout.as_millis())
}
