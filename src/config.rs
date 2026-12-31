//! M3–M6 配置：`config.toml` + 环境变量覆盖 + M6 热更新。
//!
//! 沿用 ex_monitor 的 `toml` + 环境变量覆盖模式，不发明新格式。
//! 所有字段都有缺省值，`config.toml.example` 是完整可参考样例。
//!
//! `watchlist`/`periods` 用本地类型（`SymbolConfig`/`String`）反序列化，避免配置文件
//! 与 wire 格式耦合（prost 生成类型不实现 serde）。启动时经 [`Config::to_symbols`] /
//! [`Config::to_periods`] 映射为协议类型。
//!
//! M6 起：
//! - 新增 `[shm]`（SHM 分发配置）；旧 `[push]` 节/`SPIDER_WS_URL` 等被忽略但旧配置可加载；
//! - `legacy_retention_enabled` 默认 `false`（7 天清理唯一归 `market_data` `pg_retention`）；
//! - [`Config::reload_from_path`] 支持按 mtime 触发的安全参数热更新，结构性参数保留旧值。

use chrono::{NaiveDate, NaiveTime};
use market_protocol::v1::{Period, Symbol};
use serde::Deserialize;
use std::env;
use std::path::PathBuf;

use crate::shm::{DEFAULT_SLOT_COUNT, DEFAULT_SLOT_SIZE, MIN_SLOT_SIZE, default_root};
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

/// psql 连接配置。结构性参数（含 `dsn`/池与语句超时）：变更需重启，热更新保留旧值。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PsqlConfig {
    pub dsn: String,
    /// 连接池获取连接超时（毫秒），默认 5000。
    pub acquire_timeout_ms: u64,
    /// 每连接 `statement_timeout`（毫秒），默认 10000。
    pub statement_timeout_ms: u64,
}

impl Default for PsqlConfig {
    fn default() -> Self {
        Self {
            dsn: "postgres://postgres:postgres@localhost:5432/stock_a_spider".into(),
            acquire_timeout_ms: 5_000,
            statement_timeout_ms: 10_000,
        }
    }
}

/// 本地 SHM 分发配置（`[shm]`，M5/M6 统一帧）。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ShmConfig {
    /// 是否发布统一帧到本地 SHM；`false` 为软件级回滚开关（保留 PG 单写）。
    pub enabled: bool,
    /// SHM 根目录；缺省按平台解析（`/dev/shm/trade-cn` 或 `$TMPDIR/trade-cn`）。
    pub root: PathBuf,
    /// 每 kind 的槽数，必须为 2 的幂（默认 4096）。
    pub slot_count: u32,
    /// 每槽帧数据区字节数，最小 64（默认 2048）。
    pub slot_size: u32,
}

impl Default for ShmConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            root: default_root(),
            slot_count: DEFAULT_SLOT_COUNT,
            slot_size: DEFAULT_SLOT_SIZE,
        }
    }
}

/// 顶层配置。
///
/// 未知字段（如旧 `[push]` 节）被 serde 忽略，保证旧配置文件仍可加载。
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
    /// 收盘分支单步（finalize_day / run_retention）超时（毫秒），默认 30000。
    /// 超时/失败不 mark，下一轮重试（不永久阻塞主循环）。
    pub close_task_timeout_ms: u64,
    /// 聚合周期字符串，默认 1m/5m/1d，经 [`Config::to_periods`] 映射为协议枚举。
    pub periods: Vec<String>,
    pub psql: PsqlConfig,
    pub shm: ShmConfig,
    pub trading_hours: TradingHours,
    pub holidays: Vec<NaiveDate>,
    /// 兼容旧行为的内部 retention 开关；默认 `false`（7 天清理归 `market_data`）。
    pub legacy_retention_enabled: bool,
    /// 已弃用（仅 `legacy_retention_enabled=true` 时用于旧行为）。
    pub keep_ticks_days: u32,
    /// 已弃用（仅 `legacy_retention_enabled=true` 时用于旧行为）。
    pub keep_klines_days: u32,
    /// cycle 指标文件路径（默认 `cycle_metrics.json`，相对工作目录）；空串=禁用。
    pub metrics_path: String,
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
            close_task_timeout_ms: 30_000,
            periods: vec!["1m".into(), "5m".into(), "1d".into()],
            psql: PsqlConfig::default(),
            shm: ShmConfig::default(),
            trading_hours: TradingHours::default(),
            holidays: Vec::new(),
            legacy_retention_enabled: false,
            keep_ticks_days: 30,
            keep_klines_days: 365,
            metrics_path: "cycle_metrics.json".into(),
        }
    }
}

impl Config {
    /// 从 `config.toml` 加载；文件不存在时用缺省值。
    /// 环境变量 `SPIDER_PSQL_DSN`、`SPIDER_PSQL_ACQUIRE_TIMEOUT_MS`、
    /// `SPIDER_PSQL_STATEMENT_TIMEOUT_MS`、`SPIDER_POLL_INTERVAL_SECS`、
    /// `SPIDER_SOURCE_TIMEOUT_MS`、`SPIDER_CYCLE_TIMEOUT_MS`、
    /// `SPIDER_CLOSE_TASK_TIMEOUT_MS`、`SPIDER_SHM_ENABLED`、`SPIDER_SHM_ROOT`、
    /// `SPIDER_SHM_SLOT_COUNT`、`SPIDER_SHM_SLOT_SIZE` 优先于配置文件。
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

    /// 热更新：重新读取并校验 `path`；失败时返回 Err 且整体保留旧值。
    ///
    /// 合法时安全运行参数（`poll_interval_secs`、`cycle_timeout_ms`、
    /// `close_task_timeout_ms`、`holidays`、`shm.enabled`、`legacy_retention_enabled`）
    /// 立即生效；结构性参数
    /// （`watchlist`/`periods`/`psql`/`source_timeout_ms`/源 URL/`trading_hours`/
    /// `shm.root`/`shm.slot_count`/`shm.slot_size`/`keep_*_days`）变更被忽略并保留旧值
    /// （记 warn「需重启」）。
    pub fn reload_from_path(&mut self, path: &str) -> Result<(), ConfigError> {
        let new = Self::load_from_path(path)?;
        let structural_changed = self.watchlist != new.watchlist
            || self.periods != new.periods
            || self.psql != new.psql
            || self.source_timeout_ms != new.source_timeout_ms
            || self.tencent_base_url != new.tencent_base_url
            || self.sina_base_url != new.sina_base_url
            || self.eastmoney_base_url != new.eastmoney_base_url
            || self.trading_hours != new.trading_hours
            || self.shm.root != new.shm.root
            || self.shm.slot_count != new.shm.slot_count
            || self.shm.slot_size != new.shm.slot_size
            || self.keep_ticks_days != new.keep_ticks_days
            || self.keep_klines_days != new.keep_klines_days;
        if structural_changed {
            tracing::warn!("配置结构性参数变更需重启，已保留旧值");
        }
        if self.keep_ticks_days != new.keep_ticks_days
            || self.keep_klines_days != new.keep_klines_days
        {
            tracing::warn!("keep_ticks_days/keep_klines_days 已弃用（7 天清理归 market_data）");
        }
        self.poll_interval_secs = new.poll_interval_secs;
        self.cycle_timeout_ms = new.cycle_timeout_ms;
        self.close_task_timeout_ms = new.close_task_timeout_ms;
        self.holidays = new.holidays;
        self.shm.enabled = new.shm.enabled;
        self.legacy_retention_enabled = new.legacy_retention_enabled;
        self.metrics_path = new.metrics_path;
        Ok(())
    }

    /// 启动校验：源预算必须为正，且 cycle 预算至少覆盖三源各尝试一次；
    /// 各项超时（`close_task_timeout_ms`/`psql.acquire_timeout_ms`/
    /// `psql.statement_timeout_ms`）必须 > 0；
    /// `[shm]` 几何必须合法（slot_count 为 2 的幂且非 0、slot_size ≥ 64）。
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.source_timeout_ms == 0 {
            return Err(ConfigError::Invalid("source_timeout_ms 必须大于 0".into()));
        }
        if self.close_task_timeout_ms == 0 {
            return Err(ConfigError::Invalid(
                "close_task_timeout_ms 必须大于 0".into(),
            ));
        }
        if self.psql.acquire_timeout_ms == 0 {
            return Err(ConfigError::Invalid(
                "psql.acquire_timeout_ms 必须大于 0".into(),
            ));
        }
        if self.psql.statement_timeout_ms == 0 {
            return Err(ConfigError::Invalid(
                "psql.statement_timeout_ms 必须大于 0".into(),
            ));
        }
        if self.cycle_timeout_ms < self.source_timeout_ms.saturating_mul(3) {
            return Err(ConfigError::Invalid(format!(
                "cycle_timeout_ms 必须 ≥ 3 × source_timeout_ms（当前 {} < 3 × {}），\
                 保证三个源都能尝试一次",
                self.cycle_timeout_ms, self.source_timeout_ms
            )));
        }
        if self.shm.slot_count == 0 || !self.shm.slot_count.is_power_of_two() {
            return Err(ConfigError::Invalid(format!(
                "shm.slot_count 必须为 2 的幂（当前 {}）",
                self.shm.slot_count
            )));
        }
        if self.shm.slot_size < MIN_SLOT_SIZE {
            return Err(ConfigError::Invalid(format!(
                "shm.slot_size 必须 ≥ {MIN_SLOT_SIZE}（当前 {}）",
                self.shm.slot_size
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
        if let Ok(v) = env::var("SPIDER_PSQL_ACQUIRE_TIMEOUT_MS") {
            self.psql.acquire_timeout_ms = v.parse().map_err(|e| {
                ConfigError::Env(format!("SPIDER_PSQL_ACQUIRE_TIMEOUT_MS 非法: {e}"))
            })?;
        }
        if let Ok(v) = env::var("SPIDER_PSQL_STATEMENT_TIMEOUT_MS") {
            self.psql.statement_timeout_ms = v.parse().map_err(|e| {
                ConfigError::Env(format!("SPIDER_PSQL_STATEMENT_TIMEOUT_MS 非法: {e}"))
            })?;
        }
        if let Ok(v) = env::var("SPIDER_CLOSE_TASK_TIMEOUT_MS") {
            self.close_task_timeout_ms = v
                .parse()
                .map_err(|e| ConfigError::Env(format!("SPIDER_CLOSE_TASK_TIMEOUT_MS 非法: {e}")))?;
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
        if let Ok(v) = env::var("SPIDER_SHM_ENABLED") {
            self.shm.enabled = v
                .parse()
                .map_err(|e| ConfigError::Env(format!("SPIDER_SHM_ENABLED 非法: {e}")))?;
        }
        if let Ok(v) = env::var("SPIDER_SHM_ROOT") {
            self.shm.root = PathBuf::from(v);
        }
        if let Ok(v) = env::var("SPIDER_SHM_SLOT_COUNT") {
            self.shm.slot_count = v
                .parse()
                .map_err(|e| ConfigError::Env(format!("SPIDER_SHM_SLOT_COUNT 非法: {e}")))?;
        }
        if let Ok(v) = env::var("SPIDER_SHM_SLOT_SIZE") {
            self.shm.slot_size = v
                .parse()
                .map_err(|e| ConfigError::Env(format!("SPIDER_SHM_SLOT_SIZE 非法: {e}")))?;
        }
        if let Ok(v) = env::var("SPIDER_METRICS_PATH") {
            self.metrics_path = v;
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
        assert!(cfg.shm.enabled);
        assert_eq!(cfg.shm.slot_count, 4096);
        assert_eq!(cfg.shm.slot_size, 2048);
        assert!(!cfg.legacy_retention_enabled);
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

[shm]
enabled = false
root = "/tmp/trade-cn-cfg-test"
slot_count = 8
slot_size = 256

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
        assert!(!cfg.shm.enabled);
        assert_eq!(cfg.shm.root, PathBuf::from("/tmp/trade-cn-cfg-test"));
        assert_eq!(cfg.shm.slot_count, 8);
        assert_eq!(cfg.shm.slot_size, 256);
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

    #[test]
    fn rejects_invalid_shm_geometry() {
        let path = write_config(
            "shm_bad",
            "source_timeout_ms = 800\ncycle_timeout_ms = 4000\n\n[shm]\nslot_count = 3\n",
        );
        let err = Config::load_from_path(path.to_str().unwrap()).unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
