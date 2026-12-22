//! M8 Part A red tests：`metrics_path` 配置（D25 热更新 + 环境变量）。
//!
//! 契约来源：canonical `TODO-M8.md` §2 A-T1 第 4 条：
//! - 默认 `"cycle_metrics.json"`（相对工作目录）；
//! - TOML `metrics_path = "..."`；环境变量 `SPIDER_METRICS_PATH` 优先；
//! - 空字符串合法（禁用指标文件写，不报错）；
//! - 热更新安全参数：合法时生效、失败整体保留旧值，不属于结构性参数。

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use stock_a_spider::config::{Config, ConfigError};

/// 环境变量是进程级共享状态：本文件所有测试用同一把锁串行，并在结束时恢复。
static ENV_LOCK: Mutex<()> = Mutex::new(());
const ENV_KEY: &str = "SPIDER_METRICS_PATH";

fn env_lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct EnvGuard {
    saved: Option<OsString>,
}

impl EnvGuard {
    fn clear() -> Self {
        let saved = env::var_os(ENV_KEY);
        // SAFETY: 本文件所有测试都持有 ENV_LOCK，且集成测试各自是独立进程。
        unsafe { env::remove_var(ENV_KEY) };
        Self { saved }
    }

    fn set(&self, value: &str) {
        // SAFETY: 同 EnvGuard::clear：调用方持有 ENV_LOCK。
        unsafe { env::set_var(ENV_KEY, value) };
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        // SAFETY: 同 EnvGuard::clear：调用方持有 ENV_LOCK。
        unsafe {
            match &self.saved {
                Some(value) => env::set_var(ENV_KEY, value),
                None => env::remove_var(ENV_KEY),
            }
        }
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!(
        "spider_m8_metrics_cfg_{name}_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp config dir");
    dir
}

fn write_config(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("config.toml");
    fs::write(&path, body).expect("write config");
    path
}

const BASE_TOML: &str = r#"
watchlist = [{ market = "A", code = "560010" }]
source_timeout_ms = 800
periods = ["1m"]
"#;

#[test]
fn metrics_path_defaults_to_cycle_metrics_json() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();

    let cfg = Config::default();
    assert_eq!(cfg.metrics_path, "cycle_metrics.json");
    cfg.validate().expect("default config validates");

    // 配置文件不存在时同样采用默认值。
    let dir = temp_dir("default_missing");
    let path = dir.join("does-not-exist.toml");
    let loaded = Config::load_from_path(path.to_str().unwrap()).expect("missing config defaults");
    assert_eq!(loaded.metrics_path, "cycle_metrics.json");

    // 配置存在但未写 metrics_path 时也采用默认值。
    let path = write_config(&dir, BASE_TOML);
    let loaded = Config::load_from_path(path.to_str().unwrap()).expect("base config loads");
    assert_eq!(loaded.metrics_path, "cycle_metrics.json");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn toml_metrics_path_parses_and_empty_string_is_legal() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("toml_parse");

    let path = write_config(
        &dir,
        &format!("{BASE_TOML}\nmetrics_path = \"custom/cycle_metrics.json\"\n"),
    );
    let cfg = Config::load_from_path(path.to_str().unwrap()).expect("custom metrics_path");
    assert_eq!(cfg.metrics_path, "custom/cycle_metrics.json");

    // 空字符串 = 禁用指标文件写（合法，不报错）。
    let path = write_config(&dir, &format!("{BASE_TOML}\nmetrics_path = \"\"\n"));
    let cfg = Config::load_from_path(path.to_str().unwrap()).expect("empty metrics_path is legal");
    assert_eq!(cfg.metrics_path, "");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn env_spider_metrics_path_overrides_file_and_empty_is_legal() {
    let _lock = env_lock();
    let env = EnvGuard::clear();
    let dir = temp_dir("env_override");
    let path = write_config(
        &dir,
        &format!("{BASE_TOML}\nmetrics_path = \"from-file.json\"\n"),
    );

    env.set("from-env.json");
    let cfg = Config::load_from_path(path.to_str().unwrap()).expect("env override");
    assert_eq!(cfg.metrics_path, "from-env.json");

    // 空串环境变量同样合法（禁用指标文件写）。
    env.set("");
    let cfg = Config::load_from_path(path.to_str().unwrap()).expect("empty env metrics_path");
    assert_eq!(cfg.metrics_path, "");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hot_reload_applies_metrics_path_and_keeps_other_safe_params() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("reload_safe");
    let path = write_config(&dir, &format!("{BASE_TOML}\nmetrics_path = \"a.json\"\n"));
    let path_str = path.to_str().unwrap().to_string();

    let mut cfg = Config::load_from_path(&path_str).expect("initial config");
    assert_eq!(cfg.metrics_path, "a.json");
    assert_eq!(cfg.poll_interval_secs, 1);
    assert_eq!(cfg.cycle_timeout_ms, 4000);

    std::thread::sleep(Duration::from_millis(20));
    fs::write(
        &path,
        format!(
            "{BASE_TOML}\npoll_interval_secs = 3\ncycle_timeout_ms = 5000\n\
             metrics_path = \"b.json\"\n"
        ),
    )
    .expect("rewrite config");
    cfg.reload_from_path(&path_str)
        .expect("metrics_path is a safe hot-reload param");
    assert_eq!(cfg.metrics_path, "b.json");
    assert_eq!(cfg.poll_interval_secs, 3);
    assert_eq!(cfg.cycle_timeout_ms, 5000);

    // 热更新为 ""（禁用）同样合法。
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&path, format!("{BASE_TOML}\nmetrics_path = \"\"\n")).expect("disable metrics path");
    cfg.reload_from_path(&path_str)
        .expect("empty metrics_path hot reload");
    assert_eq!(cfg.metrics_path, "");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hot_reload_invalid_keeps_old_metrics_path() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();
    let dir = temp_dir("reload_invalid");
    let path = write_config(
        &dir,
        &format!("{BASE_TOML}\nmetrics_path = \"keep.json\"\n"),
    );
    let path_str = path.to_str().unwrap().to_string();

    let mut cfg = Config::load_from_path(&path_str).expect("initial config");
    assert_eq!(cfg.metrics_path, "keep.json");

    // 1) TOML 语法错误。
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&path, "metrics_path = [broken").expect("write broken toml");
    let err = cfg.reload_from_path(&path_str).expect_err("broken toml");
    assert!(matches!(err, ConfigError::Toml(_)), "got {err:?}");
    assert_eq!(cfg.metrics_path, "keep.json");

    // 2) 语法合法但校验失败（cycle_timeout < 3 × source_timeout）：整体保留旧值。
    std::thread::sleep(Duration::from_millis(20));
    fs::write(
        &path,
        "source_timeout_ms = 800\ncycle_timeout_ms = 100\nmetrics_path = \"new.json\"\n",
    )
    .expect("write invalid timeout");
    let err = cfg
        .reload_from_path(&path_str)
        .expect_err("invalid cycle timeout");
    assert!(matches!(err, ConfigError::Invalid(_)), "got {err:?}");
    assert_eq!(cfg.metrics_path, "keep.json");

    // 3) 类型非法（metrics_path 非字符串）→ 解析失败，保留旧值。
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&path, "metrics_path = 123\n").expect("write non-string metrics_path");
    let err = cfg
        .reload_from_path(&path_str)
        .expect_err("non-string metrics_path");
    assert!(matches!(err, ConfigError::Toml(_)), "got {err:?}");
    assert_eq!(cfg.metrics_path, "keep.json");

    // 4) 修复后热更新成功。
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&path, "metrics_path = \"fixed.json\"\n").expect("write fixed config");
    cfg.reload_from_path(&path_str).expect("fixed reload");
    assert_eq!(cfg.metrics_path, "fixed.json");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn example_config_documents_metrics_path_and_env() {
    let _lock = env_lock();
    let _env = EnvGuard::clear();

    let text = include_str!("../config.toml.example");
    assert!(
        text.contains("metrics_path"),
        "config.toml.example must document metrics_path"
    );
    assert!(
        text.contains("SPIDER_METRICS_PATH"),
        "config.toml.example must document SPIDER_METRICS_PATH"
    );

    let example_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.toml.example");
    let cfg = Config::load_from_path(example_path.to_str().unwrap())
        .expect("config.toml.example must load");
    assert_eq!(cfg.metrics_path, "cycle_metrics.json");
}
