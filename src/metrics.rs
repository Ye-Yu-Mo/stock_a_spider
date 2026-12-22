//! M8 Part A：cycle 超时/运行指标（进程累计 + 原子写 JSON 文件）。
//!
//! 验收脚本读取 `cycle_metrics.json`（`metrics_path`，空串禁用）：schema=1，
//! 进程累计计数 + 最近一次超时详情（`last_timeout`）。写失败由调用方 fail-open
//! （只 warn，不中止主循环）。

use crate::pipeline::{CyclePhase, TimeoutReport};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::Path;

/// 指标文件 schema 版本。
pub const METRICS_SCHEMA: u32 = 1;

/// 最近一次 cycle 超时的结构化快照（写入 `last_timeout`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimeoutMetrics {
    pub ts_ms: i64,
    /// `"fetch"` | `"persist"` | `"idle"`。
    pub phase: String,
    pub cooperative: bool,
    pub cycle_timeout_ms: u64,
    pub elapsed_ms: u64,
    pub symbols_total: usize,
    pub symbols_committed: usize,
    pub symbols_done: usize,
    pub symbols_dropped: usize,
    pub pg_rows_dropped: usize,
    pub expected_serial_gaps: usize,
    pub inflight_symbol: Option<String>,
}

impl TimeoutMetrics {
    pub fn from_report(ts_ms: i64, report: &TimeoutReport) -> Self {
        Self {
            ts_ms,
            phase: Self::phase_str(report.phase).to_string(),
            cooperative: report.cooperative,
            cycle_timeout_ms: report.cycle_timeout_ms,
            elapsed_ms: report.elapsed_ms,
            symbols_total: report.symbols_total,
            symbols_committed: report.symbols_committed,
            symbols_done: report.symbols_done,
            symbols_dropped: report.symbols_dropped,
            pg_rows_dropped: report.pg_rows_dropped,
            expected_serial_gaps: report.expected_serial_gaps,
            inflight_symbol: report.inflight_symbol.clone(),
        }
    }

    /// `CyclePhase` → `"fetch"` | `"persist"` | `"idle"`。
    pub fn phase_str(phase: CyclePhase) -> &'static str {
        match phase {
            CyclePhase::Fetch => "fetch",
            CyclePhase::Persist => "persist",
            CyclePhase::Idle => "idle",
        }
    }
}

/// 进程累计 cycle 指标（每轮结束原子写 `metrics_path`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CycleMetrics {
    pub schema: u32,
    pub started_at_ms: i64,
    pub updated_at_ms: i64,
    pub cycles_total: u64,
    pub cycles_ok: u64,
    pub cycles_failed: u64,
    pub cycles_timeout: u64,
    pub timeouts_fetch: u64,
    pub timeouts_persist: u64,
    pub cooperative_stops: u64,
    pub hard_cancels: u64,
    pub expected_serial_gaps: u64,
    pub last_timeout: Option<TimeoutMetrics>,
}

impl CycleMetrics {
    pub fn new(started_at_ms: i64) -> Self {
        Self {
            schema: METRICS_SCHEMA,
            started_at_ms,
            updated_at_ms: 0,
            cycles_total: 0,
            cycles_ok: 0,
            cycles_failed: 0,
            cycles_timeout: 0,
            timeouts_fetch: 0,
            timeouts_persist: 0,
            cooperative_stops: 0,
            hard_cancels: 0,
            expected_serial_gaps: 0,
            last_timeout: None,
        }
    }

    pub fn record_cycle_ok(&mut self, now_ms: i64) {
        self.cycles_total += 1;
        self.cycles_ok += 1;
        self.updated_at_ms = now_ms;
    }

    pub fn record_cycle_failed(&mut self, now_ms: i64) {
        self.cycles_total += 1;
        self.cycles_failed += 1;
        self.updated_at_ms = now_ms;
    }

    pub fn record_timeout(&mut self, ts_ms: i64, report: &TimeoutReport) {
        self.cycles_total += 1;
        self.cycles_timeout += 1;
        match report.phase {
            CyclePhase::Fetch => self.timeouts_fetch += 1,
            CyclePhase::Persist => self.timeouts_persist += 1,
            CyclePhase::Idle => {}
        }
        if report.cooperative {
            self.cooperative_stops += 1;
        } else {
            self.hard_cancels += 1;
        }
        self.expected_serial_gaps += report.expected_serial_gaps as u64;
        self.last_timeout = Some(TimeoutMetrics::from_report(ts_ms, report));
        self.updated_at_ms = ts_ms;
    }

    /// 原子写：同目录写 `<path>.tmp` 再 rename；父目录不存在时 `create_dir_all`。
    pub fn write_atomic(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut tmp: OsString = path.as_os_str().to_os_string();
        tmp.push(".tmp");
        let tmp_path = std::path::PathBuf::from(tmp);
        std::fs::write(&tmp_path, json)?;
        std::fs::rename(&tmp_path, path)?;
        Ok(())
    }
}
