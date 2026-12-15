//! M6 配置兼容 / `[shm]` / 热更新测试（red）。
//!
//! 契约（TODO-M6 T1 / T3）：
//! - 新增 `[shm]`：`enabled`（默认 true）、`root`（默认按平台解析，等同
//!   `stock_a_spider::shm::default_root()`）、`slot_count`（默认 4096，2 的幂）、
//!   `slot_size`（默认 2048，最小 64）；非法配置拒绝启动（`ConfigError::Invalid`）。
//! - 环境变量覆盖 `SPIDER_SHM_ENABLED` / `SPIDER_SHM_ROOT` / `SPIDER_SHM_SLOT_COUNT` /
//!   `SPIDER_SHM_SLOT_SIZE`；解析失败为 `ConfigError::Env`。
//! - 新增 `legacy_retention_enabled`（默认 false）；`keep_ticks_days`/`keep_klines_days`
//!   保留解析（弃用）。
//! - 旧 `[push]` 配置节 / `SPIDER_WS_URL` 等不再生效但旧配置必须可加载。
//! - 热更新 `Config::reload_from_path(&mut self, path) -> Result<(), ConfigError>`：
//!   合法时安全运行参数（`poll_interval_secs`、`cycle_timeout_ms`、`holidays`、
//!   `shm.enabled`、`legacy_retention_enabled`）生效；结构性参数
//!   （`watchlist`/`periods`/`psql`/`shm.root`/`shm.slot_count`/`shm.slot_size`/源 URL）
//!   变更被忽略并保留旧值；解析或校验失败返回 Err 且整体保留旧值。

#![allow(clippy::too_many_arguments)]

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use stock_a_spider::config::{Config, ConfigError, ShmConfig, SymbolConfig};

/// 环境变量是进程级共享状态：本文件所有测试用同一把锁串行，并在结束时恢复。
static ENV_LOCK: Mutex<()> = Mutex::new(());

const ENV_KEYS: &[&str] = &[
    "SPIDER_CONFIG",
    "SPIDER_PSQL_DSN",
    "SPIDER_WS_URL",
    "SPIDER_POLL_INTERVAL_SECS",
    "SPIDER_SOURCE_TIMEOUT_MS",
    "SPIDER_CYCLE_TIMEOUT_MS",
    "SPIDER_PUSH_QUEUE_CAPACITY",
    "SPIDER_PUSH_METRICS_BIND",
    "SPIDER_SHM_ENABLED",
    "SPIDER_SHM_ROOT",
    "SPIDER_SHM_SLOT_COUNT",
    "SPIDER_SHM_SLOT_SIZE",
];

fn env_lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// 进入测试时清空相关 SPIDER_* 环境变量，Drop 时恢复原值。
struct EnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl EnvGuard {
    fn clear() -> Self {
        let saved = ENV_KEYS
            .iter()
            .map(|key| (*key, env::var_os(key)))
            .collect();
        for key in ENV_KEYS {
            // SAFETY: 本文件所有测试都持有 ENV_LOCK，且集成测试各自是独立进程。
            unsafe { env::remove_var(key) };
        }
        Self { saved }
    }

    fn set(&self, key: &'static str, value: &str) {
        assert!(ENV_KEYS.contains(&key), "unexpected env key {key}");
        // SAFETY: 同 EnvGuard::clear：调用方持有 ENV_LOCK。
        unsafe { env::set_var(key, value) };
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in &self.saved {
            // SAFETY: 同 EnvGuard::clear：调用方持有 ENV_LOCK。
            match value {
                Some(value) => unsafe { env::set_var(key, value) },
                None => unsafe { env::remove_var(key) },
            }
        }
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("spider_cfg_m6_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp config dir");
    dir
}

fn write_config(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("config.toml");
    fs::write(&path, body).expect("write config");
    path
}

fn base_toml(
    poll_interval_secs: u64,
    cycle_timeout_ms: u64,
    holidays: &str,
    legacy_retention_enabled: bool,
    shm_enabled: bool,
    shm_root: &str,
    slot_count: u32,
    slot_size: u32,
) -> String {
    format!(
        r#"
watchlist = [
  {{ market = "A", code = "560010" }},
]

source_timeout_ms = 800
poll_interval_secs = {poll_interval_secs}
cycle_timeout_ms = {cycle_timeout_ms}
periods = ["1m"]
holidays = {holidays}
legacy_retention_enabled = {legacy_retention_enabled}
keep_ticks_days = 30
keep_klines_days = 365

tencent_base_url = "https://qt.gtimg.cn"
sina_base_url = "https://hq.sinajs.cn"
eastmoney_base_url = "https://push2.eastmoney.com"

[psql]
dsn = "postgres://u:p@localhost/db_a"

[shm]
enabled = {shm_enabled}
root = "{shm_root}"
slot_count = {slot_count}
slot_size = {slot_size}
"#
    )
}

#[test]
fn defaults_include_shm_and_legacy_retention_disabled() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();

    let cfg = Config::default();
    assert!(cfg.shm.enabled);
    assert_eq!(cfg.shm.root, stock_a_spider::shm::default_root());
    assert_eq!(cfg.shm.slot_count, 4096);
    assert_eq!(cfg.shm.slot_size, 2048);
    assert!(!cfg.legacy_retention_enabled);
    // 弃用字段仍保留默认解析。
    assert_eq!(cfg.keep_ticks_days, 30);
    assert_eq!(cfg.keep_klines_days, 365);

    // config 文件不存在时同样采用默认值并通过校验。
    let dir = temp_dir("defaults_missing");
    let path = dir.join("does-not-exist.toml");
    let loaded =
        Config::load_from_path(path.to_str().unwrap()).expect("missing config uses defaults");
    assert!(loaded.shm.enabled);
    assert_eq!(loaded.shm.root, stock_a_spider::shm::default_root());
    assert_eq!(loaded.shm.slot_count, 4096);
    assert_eq!(loaded.shm.slot_size, 2048);
    assert!(!loaded.legacy_retention_enabled);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn toml_shm_section_and_deprecated_keep_days_parse() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("toml_shm");
    let path = write_config(
        &dir,
        r#"
watchlist = [{ market = "A", code = "000001" }]
periods = ["5m"]
legacy_retention_enabled = true
keep_ticks_days = 7
keep_klines_days = 30

[shm]
enabled = false
root = "/tmp/trade-cn-test"
slot_count = 8
slot_size = 256
"#,
    );

    let cfg = Config::load_from_path(path.to_str().unwrap()).expect("valid config");
    assert!(!cfg.shm.enabled);
    assert_eq!(cfg.shm.root, PathBuf::from("/tmp/trade-cn-test"));
    assert_eq!(cfg.shm.slot_count, 8);
    assert_eq!(cfg.shm.slot_size, 256);
    assert!(cfg.legacy_retention_enabled);
    assert_eq!(cfg.keep_ticks_days, 7);
    assert_eq!(cfg.keep_klines_days, 30);
    assert_eq!(
        cfg.watchlist,
        vec![SymbolConfig {
            market: "A".into(),
            code: "000001".into()
        }]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn partial_shm_section_uses_defaults_for_missing_fields() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("partial_shm");
    let root = dir.join("shm-root");
    let path = write_config(
        &dir,
        &format!(
            r#"
[shm]
root = "{}"
"#,
            root.to_str().unwrap()
        ),
    );

    let cfg = Config::load_from_path(path.to_str().unwrap()).expect("partial [shm] valid");
    assert!(cfg.shm.enabled, "enabled defaults to true");
    assert_eq!(cfg.shm.root, root);
    assert_eq!(cfg.shm.slot_count, 4096);
    assert_eq!(cfg.shm.slot_size, 2048);
    assert!(!cfg.legacy_retention_enabled);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn invalid_shm_config_rejected_at_load() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("invalid_shm");

    let cases = [
        (
            "slot_count = 3\nslot_size = 2048",
            "slot_count not power of two",
        ),
        ("slot_count = 0\nslot_size = 2048", "slot_count zero"),
        ("slot_count = 16\nslot_size = 32", "slot_size below minimum"),
        ("slot_count = 16\nslot_size = 0", "slot_size zero"),
    ];
    for (shm_fields, label) in cases {
        let path = write_config(
            &dir,
            &format!("source_timeout_ms = 800\ncycle_timeout_ms = 4000\n\n[shm]\n{shm_fields}\n"),
        );
        let err = Config::load_from_path(path.to_str().unwrap()).expect_err(label);
        assert!(
            matches!(err, ConfigError::Invalid(_)),
            "{label}: expected ConfigError::Invalid, got {err:?}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_config_with_push_section_loads_and_ignores_unknown_fields() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("legacy_push");
    let path = write_config(
        &dir,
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
    );

    let cfg = Config::load_from_path(path.to_str().unwrap())
        .expect("legacy config with [push] must still load");
    assert_eq!(
        cfg.watchlist,
        vec![SymbolConfig {
            market: "A".into(),
            code: "560010".into()
        }]
    );
    assert_eq!(cfg.poll_interval_secs, 2);
    assert_eq!(cfg.periods, vec!["1m".to_string(), "5m".to_string()]);
    assert_eq!(cfg.psql.dsn, "postgres://u:p@localhost/db");
    // 旧配置没有 [shm]：采用默认值。
    assert!(cfg.shm.enabled);
    assert_eq!(cfg.shm.slot_count, 4096);
    assert_eq!(cfg.shm.slot_size, 2048);
    assert!(!cfg.legacy_retention_enabled);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn env_overrides_shm_and_old_ws_env_is_ignored() {
    let _lock = env_lock();
    let env = EnvGuard::clear();
    let dir = temp_dir("env_override");
    let path = write_config(
        &dir,
        r#"
source_timeout_ms = 800
cycle_timeout_ms = 4000

[shm]
enabled = true
root = "/tmp/from-file"
slot_count = 16
slot_size = 1024
"#,
    );

    let root = dir.join("shm-env-root");
    env.set("SPIDER_SHM_ENABLED", "false");
    env.set("SPIDER_SHM_ROOT", root.to_str().unwrap());
    env.set("SPIDER_SHM_SLOT_COUNT", "32");
    env.set("SPIDER_SHM_SLOT_SIZE", "512");
    // 旧推送相关环境变量不再解析/生效（即使值非法也不应导致启动失败）。
    env.set("SPIDER_WS_URL", "ws://127.0.0.1:9999/ws");
    env.set("SPIDER_PUSH_QUEUE_CAPACITY", "not-a-number");
    env.set("SPIDER_PUSH_METRICS_BIND", "");

    let cfg = Config::load_from_path(path.to_str().unwrap()).expect("env overrides valid");
    assert!(!cfg.shm.enabled);
    assert_eq!(cfg.shm.root, root);
    assert_eq!(cfg.shm.slot_count, 32);
    assert_eq!(cfg.shm.slot_size, 512);

    // 非法环境变量值拒绝启动。
    env.set("SPIDER_SHM_ENABLED", "maybe");
    let err = Config::load_from_path(path.to_str().unwrap()).expect_err("bad bool env");
    assert!(
        matches!(err, ConfigError::Env(_)),
        "expected ConfigError::Env, got {err:?}"
    );
    env.set("SPIDER_SHM_ENABLED", "true");

    env.set("SPIDER_SHM_SLOT_COUNT", "not-a-number");
    let err = Config::load_from_path(path.to_str().unwrap()).expect_err("bad count env");
    assert!(
        matches!(err, ConfigError::Env(_)),
        "expected ConfigError::Env, got {err:?}"
    );
    env.set("SPIDER_SHM_SLOT_COUNT", "3");
    let err = Config::load_from_path(path.to_str().unwrap()).expect_err("non power of two env");
    assert!(
        matches!(err, ConfigError::Env(_) | ConfigError::Invalid(_)),
        "expected invalid shm env, got {err:?}"
    );

    env.set("SPIDER_SHM_SLOT_COUNT", "32");
    env.set("SPIDER_SHM_SLOT_SIZE", "not-a-number");
    let err = Config::load_from_path(path.to_str().unwrap()).expect_err("bad size env");
    assert!(
        matches!(err, ConfigError::Env(_)),
        "expected ConfigError::Env for malformed size, got {err:?}"
    );
    env.set("SPIDER_SHM_SLOT_SIZE", "32");
    let err = Config::load_from_path(path.to_str().unwrap()).expect_err("size below minimum env");
    assert!(
        matches!(err, ConfigError::Env(_) | ConfigError::Invalid(_)),
        "expected invalid shm size env, got {err:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn example_config_has_shm_without_push_or_metrics() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();

    let text = include_str!("../config.toml.example");
    let parsed: toml::Value = toml::from_str(text).expect("config.toml.example must be valid TOML");
    assert!(parsed.get("shm").is_some(), "example must have [shm]");
    assert!(parsed.get("push").is_none(), "example must drop [push]");
    assert!(
        !text.contains("metrics_bind"),
        "example must drop legacy metrics_bind"
    );
    assert!(
        text.contains("legacy_retention_enabled"),
        "example must document legacy_retention_enabled"
    );

    let example_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.toml.example");
    let cfg = Config::load_from_path(example_path.to_str().unwrap())
        .expect("config.toml.example must load");
    assert!(cfg.shm.enabled);
    assert_eq!(cfg.shm.slot_count, 4096);
    assert_eq!(cfg.shm.slot_size, 2048);
}

#[test]
fn hot_reload_applies_safe_params_and_keeps_structural() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("reload_safe");
    let root_a = dir.join("shm-a");
    let root_b = dir.join("shm-b");
    let path = write_config(
        &dir,
        &base_toml(
            1,
            4000,
            "[]",
            false,
            true,
            root_a.to_str().unwrap(),
            16,
            1024,
        ),
    );
    let path_str = path.to_str().unwrap().to_string();

    let mut cfg = Config::load_from_path(&path_str).expect("initial config");
    assert_eq!(cfg.poll_interval_secs, 1);
    assert_eq!(cfg.cycle_timeout_ms, 4000);
    assert!(cfg.holidays.is_empty());
    assert!(cfg.shm.enabled);
    assert!(!cfg.legacy_retention_enabled);
    assert_eq!(cfg.shm.root, root_a);

    // 修改全部安全参数，同时尝试修改结构性参数（应被忽略保留旧值）。
    std::thread::sleep(Duration::from_millis(20));
    let updated = format!(
        r#"
watchlist = [{{ market = "A", code = "000001" }}]
source_timeout_ms = 900
poll_interval_secs = 2
cycle_timeout_ms = 5000
periods = ["5m"]
holidays = ["2026-10-01"]
legacy_retention_enabled = true
keep_ticks_days = 30
keep_klines_days = 365
tencent_base_url = "https://other-t.example"
sina_base_url = "https://other-s.example"
eastmoney_base_url = "https://other-e.example"

[psql]
dsn = "postgres://u:p@localhost/db_b"

[shm]
enabled = false
root = "{}"
slot_count = 32
slot_size = 2048
"#,
        root_b.to_str().unwrap()
    );
    fs::write(&path, updated).expect("rewrite config");

    cfg.reload_from_path(&path_str).expect("valid hot reload");

    // 安全运行参数生效。
    assert_eq!(cfg.poll_interval_secs, 2);
    assert_eq!(cfg.cycle_timeout_ms, 5000);
    assert_eq!(
        cfg.holidays,
        vec![chrono::NaiveDate::from_ymd_opt(2026, 10, 1).unwrap()]
    );
    assert!(!cfg.shm.enabled);
    assert!(cfg.legacy_retention_enabled);

    // 结构性参数保留旧值。
    assert_eq!(cfg.source_timeout_ms, 800);
    assert_eq!(
        cfg.watchlist,
        vec![SymbolConfig {
            market: "A".into(),
            code: "560010".into()
        }]
    );
    assert_eq!(cfg.periods, vec!["1m".to_string()]);
    assert_eq!(cfg.psql.dsn, "postgres://u:p@localhost/db_a");
    assert_eq!(cfg.tencent_base_url, "https://qt.gtimg.cn");
    assert_eq!(cfg.sina_base_url, "https://hq.sinajs.cn");
    assert_eq!(cfg.eastmoney_base_url, "https://push2.eastmoney.com");
    assert_eq!(cfg.shm.root, root_a);
    assert_eq!(cfg.shm.slot_count, 16);
    assert_eq!(cfg.shm.slot_size, 1024);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hot_reload_invalid_keeps_old_values() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("reload_invalid");
    let root_a = dir.join("shm-a");
    let path = write_config(
        &dir,
        &base_toml(
            1,
            4000,
            "[]",
            false,
            true,
            root_a.to_str().unwrap(),
            16,
            1024,
        ),
    );
    let path_str = path.to_str().unwrap().to_string();

    let mut cfg = Config::load_from_path(&path_str).expect("initial config");

    // 1) TOML 语法错误。
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&path, "[shm\nbroken = ").expect("write broken toml");
    let err = cfg.reload_from_path(&path_str).expect_err("broken toml");
    assert!(matches!(err, ConfigError::Toml(_)), "got {err:?}");
    assert_eq!(cfg.poll_interval_secs, 1);
    assert!(cfg.shm.enabled);
    assert!(!cfg.legacy_retention_enabled);

    // 2) 语法合法但校验失败（cycle_timeout < 3 × source_timeout），安全参数也不得部分生效。
    std::thread::sleep(Duration::from_millis(20));
    fs::write(
        &path,
        base_toml(
            9,
            100,
            "[]",
            true,
            false,
            root_a.to_str().unwrap(),
            16,
            1024,
        ),
    )
    .expect("write invalid cycle timeout");
    let err = cfg
        .reload_from_path(&path_str)
        .expect_err("invalid timeout");
    assert!(matches!(err, ConfigError::Invalid(_)), "got {err:?}");
    assert_eq!(cfg.poll_interval_secs, 1);
    assert_eq!(cfg.cycle_timeout_ms, 4000);
    assert!(cfg.shm.enabled);
    assert!(!cfg.legacy_retention_enabled);

    // 3) [shm] 非法几何，同样整体保留旧值。
    std::thread::sleep(Duration::from_millis(20));
    fs::write(
        &path,
        base_toml(9, 5000, "[]", true, true, root_a.to_str().unwrap(), 3, 1024),
    )
    .expect("write invalid shm geometry");
    let err = cfg
        .reload_from_path(&path_str)
        .expect_err("invalid shm geometry");
    assert!(matches!(err, ConfigError::Invalid(_)), "got {err:?}");
    assert_eq!(cfg.poll_interval_secs, 1);
    assert_eq!(cfg.cycle_timeout_ms, 4000);
    assert!(cfg.shm.enabled);
    assert!(!cfg.legacy_retention_enabled);

    // 4) 修复后可以再次热更新成功。
    std::thread::sleep(Duration::from_millis(20));
    fs::write(
        &path,
        base_toml(
            7,
            4000,
            "[]",
            true,
            false,
            root_a.to_str().unwrap(),
            16,
            1024,
        ),
    )
    .expect("write fixed config");
    cfg.reload_from_path(&path_str).expect("fixed reload");
    assert_eq!(cfg.poll_interval_secs, 7);
    assert!(!cfg.shm.enabled);
    assert!(cfg.legacy_retention_enabled);

    // 辅助类型仍然可用（保证 ShmConfig 为公开可构造字段）。
    let _: ShmConfig = cfg.shm.clone();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_push_and_metrics_paths_removed_and_release_docs_updated() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));

    // 旧 WS 推送 / metrics 源码与测试已移除，lib 不再导出对应模块。
    assert!(
        !root.join("src/push.rs").exists(),
        "src/push.rs must be removed"
    );
    assert!(
        !root.join("src/metrics.rs").exists(),
        "src/metrics.rs must be removed"
    );
    assert!(
        !root.join("tests/push_integration.rs").exists(),
        "tests/push_integration.rs must be removed"
    );
    assert!(
        !root.join("tests/metrics_integration.rs").exists(),
        "tests/metrics_integration.rs must be removed"
    );
    let lib_rs = fs::read_to_string(root.join("src/lib.rs")).expect("read src/lib.rs");
    assert!(!lib_rs.contains("pub mod push"), "lib must not export push");
    assert!(
        !lib_rs.contains("pub mod metrics"),
        "lib must not export metrics"
    );
    let main_rs = fs::read_to_string(root.join("src/main.rs")).expect("read src/main.rs");
    assert!(
        main_rs.contains("Publisher::new"),
        "main must construct the SHM publisher at startup"
    );
    assert!(
        !main_rs.contains("PushClient") && !main_rs.contains("MetricsServer"),
        "main must not reference legacy WS push / metrics path"
    );

    // 版本 0.7.0；仅推送用依赖已清理。
    let cargo_text = fs::read_to_string(root.join("Cargo.toml")).expect("read Cargo.toml");
    let cargo: toml::Value = toml::from_str(&cargo_text).expect("Cargo.toml is valid TOML");
    assert_eq!(
        cargo["package"]["version"].as_str(),
        Some("0.7.0"),
        "M6 release version must be 0.7.0"
    );
    let deps = cargo["dependencies"]
        .as_table()
        .expect("Cargo.toml has [dependencies]");
    assert!(
        !deps.contains_key("tokio-tungstenite"),
        "tokio-tungstenite must be removed after dropping WS push"
    );
    assert!(
        !deps.contains_key("futures-util"),
        "futures-util must be removed when unused after dropping WS push"
    );

    // README / CHANGELOG / track-c 文档同步 M6 发布信息与配置/回滚项。
    let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
    assert!(readme.contains("0.7.0"), "README must state version 0.7.0");
    assert!(
        readme.contains("SHM"),
        "README must describe SHM publishing"
    );
    assert!(
        readme.contains("legacy_retention_enabled"),
        "README must document legacy_retention_enabled"
    );
    assert!(
        readme.contains("market_data"),
        "README must name market_data as the 7d retention owner"
    );
    assert!(
        !readme.contains("ws://127.0.0.1:8080/ws"),
        "README must drop the legacy WS push endpoint"
    );

    let changelog = fs::read_to_string(root.join("CHANGELOG.md")).expect("read CHANGELOG.md");
    assert!(
        changelog.contains("[0.7.0]"),
        "CHANGELOG must have a 0.7.0 entry"
    );

    let track_c =
        fs::read_to_string(root.join("docs/a-online-track-c.md")).expect("read track-c doc");
    assert!(
        track_c.contains("legacy_retention_enabled"),
        "track-c doc must document legacy_retention_enabled"
    );
    assert!(
        track_c.contains("shm.enabled"),
        "track-c doc must document the shm.enabled rollback switch"
    );
}
