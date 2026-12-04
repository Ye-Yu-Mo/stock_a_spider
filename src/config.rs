//! M3 配置：`config.toml` + 环境变量覆盖。
//!
//! 沿用 ex_monitor 的 `toml` + 环境变量覆盖模式，不发明新格式。
//! 所有字段都有缺省值，`config.toml.example` 是完整可参考样例。
//!
//! `watchlist`/`periods` 用本地类型（`SymbolConfig`/`String`）反序列化，避免配置文件
//! 与 wire 格式耦合（prost 生成类型不实现 serde）。启动时经 [`Config::to_symbols`] /
//! [`Config::to_periods`] 映射为协议类型。

use chrono::{NaiveDate, NaiveTime};
use market_protocol::v1::{Period, Symbol};
use serde::Deserialize;
use std::env;

use crate::symbol::{market_from_str, period_from_str, symbol};

/// 配置加载错误。
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("配置文件读取失败: {0}")]
    Io(#[from] std::io::Error),
    #[error("配置文件解析失败: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("环境变量解析失败: {0}")]
    Env(String),
    #[error("配置值非法: {0}")]
    Invalid(String),
}

/// watchlist 中的单个标的（本地配置类型，避免依赖 wire 类型的 serde）。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SymbolConfig {
    pub market: String,
    pub code: String,
}

/// 交易时段。默认 A 股：09:30-11:30、13:00-15:00（东八区）。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TradingHours {
    pub morning_open: NaiveTime,
    pub morning_close: NaiveTime,
    pub afternoon_open: NaiveTime,
    pub afternoon_close: NaiveTime,
}

impl Default for TradingHours {
    fn default() -> Self {
        Self {
            morning_open: NaiveTime::from_hms_opt(9, 30, 0).expect("09:30"),
            morning_close: NaiveTime::from_hms_opt(11, 30, 0).expect("11:30"),
            afternoon_open: NaiveTime::from_hms_opt(13, 0, 0).expect("13:00"),
            afternoon_close: NaiveTime::from_hms_opt(15, 0, 0).expect("15:00"),
        }
    }
}

/// psql 连接配置。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PsqlConfig {
    pub dsn: String,
}

impl Default for PsqlConfig {
    fn default() -> Self {
        Self {
            dsn: "postgres://postgres:postgres@localhost:5432/stock_a_spider".into(),
        }
    }
}

/// WS 重连退避配置。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReconnectBackoff {
    pub initial_secs: u64,
    pub max_secs: u64,
    pub factor: f64,
}

impl Default for ReconnectBackoff {
    fn default() -> Self {
        Self {
            initial_secs: 1,
            max_secs: 60,
            factor: 2.0,
        }
    }
}

/// 推送配置。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct PushConfig {
    pub ws_url: String,
    pub reconnect_backoff: ReconnectBackoff,
    /// 有界 WS 队列容量，0 会在 PushClient 中折算为 1。
    pub queue_capacity: usize,
    /// 可选 Prometheus-compatible metrics 监听地址。
    pub metrics_bind: Option<String>,
}

impl Default for PushConfig {
    fn default() -> Self {
        Self {
            ws_url: "ws://127.0.0.1:8080/ws".into(),
            reconnect_backoff: ReconnectBackoff::default(),
            queue_capacity: 1024,
            metrics_bind: None,
        }
    }
}

/// 顶层配置。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub watchlist: Vec<SymbolConfig>,
    pub tencent_base_url: String,
    pub sina_base_url: String,
    pub eastmoney_base_url: String,
    /// 轮询间隔，单位秒，默认 1。
    pub poll_interval_secs: u64,
    /// 单个行情源的尝试预算（毫秒），默认 800。
    pub source_timeout_ms: u64,
    /// 单轮 cycle 的总预算（毫秒），默认 4000；必须 ≥ 3 × `source_timeout_ms`。
    pub cycle_timeout_ms: u64,
    /// 聚合周期字符串，默认 1m/5m/1d，经 [`Config::to_periods`] 映射为协议枚举。
    pub periods: Vec<String>,
    pub psql: PsqlConfig,
    pub push: PushConfig,
    pub trading_hours: TradingHours,
    pub holidays: Vec<NaiveDate>,
    pub keep_ticks_days: u32,
    pub keep_klines_days: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            watchlist: Vec::new(),
            tencent_base_url: "https://qt.gtimg.cn".into(),
            sina_base_url: "https://hq.sinajs.cn".into(),
            eastmoney_base_url: "https://push2.eastmoney.com".into(),
            poll_interval_secs: 1,
            source_timeout_ms: 800,
            cycle_timeout_ms: 4000,
            periods: vec!["1m".into(), "5m".into(), "1d".into()],
            psql: PsqlConfig::default(),
            push: PushConfig::default(),
            trading_hours: TradingHours::default(),
            holidays: Vec::new(),
            keep_ticks_days: 30,
            keep_klines_days: 365,
        }
    }
}

impl Config {
    /// 从 `config.toml` 加载；文件不存在时用缺省值。
    /// 环境变量 `SPIDER_PSQL_DSN`、`SPIDER_WS_URL`、`SPIDER_POLL_INTERVAL_SECS`、
    /// `SPIDER_SOURCE_TIMEOUT_MS`、`SPIDER_CYCLE_TIMEOUT_MS`、
    /// `SPIDER_PUSH_QUEUE_CAPACITY`、`SPIDER_PUSH_METRICS_BIND` 优先于配置文件。
    pub fn load() -> Result<Self, ConfigError> {
        let path = env::var("SPIDER_CONFIG").unwrap_or_else(|_| "config.toml".into());
        Self::load_from_path(&path)
    }

    /// 从指定路径加载，主要供测试注入。
    pub fn load_from_path(path: &str) -> Result<Self, ConfigError> {
        let mut config = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(err) => return Err(err.into()),
        };
        config.apply_env()?;
        config.validate()?;
        Ok(config)
    }

    /// 启动校验：源预算必须为正，且 cycle 预算至少覆盖三源各尝试一次。
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.source_timeout_ms == 0 {
            return Err(ConfigError::Invalid("source_timeout_ms 必须大于 0".into()));
        }
        if self.cycle_timeout_ms < self.source_timeout_ms.saturating_mul(3) {
            return Err(ConfigError::Invalid(format!(
                "cycle_timeout_ms 必须 ≥ 3 × source_timeout_ms（当前 {} < 3 × {}），\
                 保证三个源都能尝试一次",
                self.cycle_timeout_ms, self.source_timeout_ms
            )));
        }
        Ok(())
    }

    /// 把本地 watchlist 映射为协议 `Symbol`；非法 market 报错。
    pub fn to_symbols(&self) -> Result<Vec<Symbol>, ConfigError> {
        self.watchlist
            .iter()
            .map(|s| {
                let market = market_from_str(&s.market).map_err(ConfigError::Invalid)?;
                Ok(symbol(market, s.code.clone()))
            })
            .collect()
    }

    /// 把周期字符串映射为协议 `Period`；非法值报错。
    pub fn to_periods(&self) -> Result<Vec<Period>, ConfigError> {
        self.periods
            .iter()
            .map(|p| period_from_str(p).map_err(ConfigError::Invalid))
            .collect()
    }

    fn apply_env(&mut self) -> Result<(), ConfigError> {
        if let Ok(v) = env::var("SPIDER_PSQL_DSN") {
            self.psql.dsn = v;
        }
        if let Ok(v) = env::var("SPIDER_WS_URL") {
            self.push.ws_url = v;
        }
        if let Ok(v) = env::var("SPIDER_POLL_INTERVAL_SECS") {
            self.poll_interval_secs = v
                .parse()
                .map_err(|e| ConfigError::Env(format!("SPIDER_POLL_INTERVAL_SECS 非法: {e}")))?;
        }
        if let Ok(v) = env::var("SPIDER_SOURCE_TIMEOUT_MS") {
            self.source_timeout_ms = v
                .parse()
                .map_err(|e| ConfigError::Env(format!("SPIDER_SOURCE_TIMEOUT_MS 非法: {e}")))?;
        }
        if let Ok(v) = env::var("SPIDER_CYCLE_TIMEOUT_MS") {
            self.cycle_timeout_ms = v
                .parse()
                .map_err(|e| ConfigError::Env(format!("SPIDER_CYCLE_TIMEOUT_MS 非法: {e}")))?;
        }
        if let Ok(v) = env::var("SPIDER_PUSH_QUEUE_CAPACITY") {
            self.push.queue_capacity = v
                .parse()
                .map_err(|e| ConfigError::Env(format!("SPIDER_PUSH_QUEUE_CAPACITY 非法: {e}")))?;
        }
        if let Ok(v) = env::var("SPIDER_PUSH_METRICS_BIND") {
            if v.trim().is_empty() {
                return Err(ConfigError::Env("SPIDER_PUSH_METRICS_BIND 不能为空".into()));
            }
            self.push.metrics_bind = Some(v);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn defaults_are_sane() {
        let cfg = Config::default();
        assert_eq!(cfg.poll_interval_secs, 1);
        assert_eq!(cfg.source_timeout_ms, 800);
        assert_eq!(cfg.cycle_timeout_ms, 4000);
        assert_eq!(
            cfg.periods,
            vec!["1m".to_string(), "5m".to_string(), "1d".to_string()]
        );
        assert_eq!(cfg.keep_ticks_days, 30);
        assert_eq!(cfg.keep_klines_days, 365);
        assert_eq!(cfg.push.queue_capacity, 1024);
        assert_eq!(cfg.push.metrics_bind, None);
        assert!(cfg.holidays.is_empty());
        assert!(cfg.watchlist.is_empty());
    }

    #[test]
    fn parses_toml_with_periods_and_holidays() {
        let dir = std::env::temp_dir().join(format!("spider_cfg_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        fs::write(
            &path,
            r#"
watchlist = [
  { market = "A", code = "560010" },
]

poll_interval_secs = 2
periods = ["1m", "5m"]
holidays = ["2026-10-01"]

[psql]
dsn = "postgres://u:p@localhost/db"

[push]
ws_url = "ws://127.0.0.1:9000/ws"
queue_capacity = 16
metrics_bind = "127.0.0.1:9090"
reconnect_backoff = { initial_secs = 2, max_secs = 30, factor = 3.0 }

[trading_hours]
morning_open = "09:00:00"
morning_close = "11:30:00"
afternoon_open = "13:00:00"
afternoon_close = "15:00:00"
"#,
        )
        .unwrap();

        let cfg = Config::load_from_path(path.to_str().unwrap()).unwrap();

        assert_eq!(
            cfg.watchlist,
            vec![SymbolConfig {
                market: "A".into(),
                code: "560010".into()
            }]
        );
        assert_eq!(
            cfg.to_symbols().unwrap(),
            vec![symbol(market_protocol::v1::Market::A, "560010")]
        );
        assert_eq!(cfg.poll_interval_secs, 2);
        assert_eq!(cfg.periods, vec!["1m".to_string(), "5m".to_string()]);
        assert_eq!(cfg.to_periods().unwrap(), vec![Period::M1, Period::M5]);
        assert_eq!(cfg.psql.dsn, "postgres://u:p@localhost/db");
        assert_eq!(cfg.push.ws_url, "ws://127.0.0.1:9000/ws");
        assert_eq!(cfg.push.queue_capacity, 16);
        assert_eq!(cfg.push.metrics_bind.as_deref(), Some("127.0.0.1:9090"));
        assert_eq!(cfg.push.reconnect_backoff.initial_secs, 2);
        assert_eq!(
            cfg.holidays,
            vec![NaiveDate::from_ymd_opt(2026, 10, 1).unwrap()]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    fn write_config(name: &str, body: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("spider_cfg_{name}_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn parses_source_and_cycle_timeouts() {
        let path = write_config(
            "timeouts_ok",
            "source_timeout_ms = 500\ncycle_timeout_ms = 2000\n",
        );
        let cfg = Config::load_from_path(path.to_str().unwrap()).unwrap();
        assert_eq!(cfg.source_timeout_ms, 500);
        assert_eq!(cfg.cycle_timeout_ms, 2000);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn rejects_zero_source_timeout() {
        let path = write_config(
            "timeouts_zero",
            "source_timeout_ms = 0\ncycle_timeout_ms = 4000\n",
        );
        let err = Config::load_from_path(path.to_str().unwrap()).unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn rejects_cycle_shorter_than_three_sources() {
        let path = write_config(
            "timeouts_short",
            "source_timeout_ms = 800\ncycle_timeout_ms = 2000\n",
        );
        let err = Config::load_from_path(path.to_str().unwrap()).unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
