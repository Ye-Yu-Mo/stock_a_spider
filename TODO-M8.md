---
sha: fbe03590a36b938a21c3737347a76944324ca959
status: accepted
tdd: true
phase: P3
---

# TODO-M8: cycle_timeout 指标化/调优 + SHM-serial/PG 顺序语义 + serial gap 验收口径

> 对应 PLAN：`PLAN.md` § M8（v0.7，2026-12-16 立项；v0.8 展开）　状态：**Part A 已展开、可开工；Part B 待第二批**
> 依据：2026-12-16 Track C 首日验收（`docs/a-online-activation.md` §S2；ops `op-mxpt0che-7bcb92`/`op-mxpt9g31-c20057`/`op-mxq65prk`）；
> 事实：`cycle 超时` 278 次（01:33:05–06:53:06 UTC）；`PG 写入失败`=0 / `db_failed`=0；SHM quote/tick write_count 765,065
> vs PG ticks 765,034（差 31 = serial_gaps 31，单 code 缺 1 serial，分散全天）；klines 覆盖 200 codes，OHLC bad=0。
> 机制：正常 cycle ≈2.5s（+1s sleep）vs `cycle_timeout_ms=4000`；fetch 阶段超时（≈247 次）→ 整轮无帧无 PG；
> persist 阶段硬取消（≈31 次，`tokio::time::timeout` 丢弃在途 `persist_cycle().await`）→ 在途标的 SHM 帧已发、
> 内存 serial 已提交、PG 事务被取消 → 1 个 serial gap。
> 执行者：test（red）→ todo（green）→ test（verify）　验收：plan；开工前由 plan 展开任务细节与签核。

## 0. 边界

- **做什么**：按 PLAN § M8 五项目标（超时可观测、预算/事务耗时调优、超时取消时 serial/SHM/PG 语义、验收口径固化、可选 recorder 分片评估）。
- **不做什么**：不改 broker/THS/EC/真钱；不改 PG schema；不扩 watchlist；不引入新外部拉取点/新入站端口；不直接部署（ops 流程）。
- **禁止改动**：其它仓（`infra/market_data` 等另行协调）、`migrations/**` 已有表结构、已签核帧字段号/语义（除取消语义澄清）。
- **注意**：D25 运行参数配置化+热更新；改 cycle/source 预算等资金/运行参数按用户批准与审计执行；不得硬编码阈值。

### 影响文件

- **影响文件**:
  - `src/main.rs`
  - `src/pipeline.rs`
  - `src/config.rs`
  - `src/lib.rs`
  - `src/metrics.rs`
  - `src/db.rs`
  - `src/publisher.rs`
  - `tests/cycle_timeout.rs`
  - `tests/cycle_metrics.rs`
  - `tests/config_reload.rs`
  - `tests/pipeline_integration.rs`
  - `tests/shm_publish_integration.rs`
  - `config.toml.example`
  - `docs/a-online-activation.md`
  - `docs/a-online-track-c.md`
  - `docs/a-online-frame-contract.md`
  - `docs/a-online-s2-close-checklist.md`
  - `README.md`
  - `CHANGELOG.md`

## 1. 分批（2026-12-22 11:15 用户要求 ready 小项并行推一轮）

- **Part A（本轮，12:00 前可合）**：T1 可观测 + T3 取消语义 + T4 验收口径（+ 对应文档/README/CHANGELOG）。
  **默认运行参数/线上配置一个都不改**（`cycle_timeout_ms=4000`、`source_timeout_ms=800` 保持）。
- **Part B（第二批，另开工单）**：T2 预算/事务耗时调优与交易时段实测（依赖 ops 只读诊断 278 次超时时间分布/源响应/
  PG 事务耗时 + user 批准新预算，本仓不 ssh）、T5 recorder 分片评估（可选）。
  **本 TODO 只对 Part A 写 red/green/verify 与验收；Part B 在 Part A 验收后另行细化。**

## 2. Part A 设计契约（test 写 red、todo 实现均以此为准）

### A-T1 超时可观测（结构化日志 + 指标文件）

1. **`stock_a_spider::pipeline` 新增公开类型**（可取消安全：字段直接存在 `Pipeline` 上，`run_cycle` future 被 drop 后仍可读）：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CyclePhase { #[default] Idle, Fetch, Persist }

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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimeoutReport {
    pub phase: CyclePhase,
    pub cooperative: bool,          // true=协作停止（标的边界）；false=硬取消（future 被 drop）
    pub cycle_timeout_ms: u64,
    pub elapsed_ms: u64,
    pub symbols_total: usize,
    pub symbols_committed: usize,
    pub symbols_done: usize,
    pub symbols_dropped: usize,      // symbols_total - symbols_done
    pub pg_rows_dropped: usize,      // symbols_committed - symbols_done（预期 0 或 1）
    pub expected_serial_gaps: usize, // == pg_rows_dropped；仅 PG 缺行，不补造
    pub inflight_symbol: Option<String>,
}

impl CycleProgress {
    /// 由进度快照计算超时报告：
    /// - `symbols_dropped = symbols_total.saturating_sub(symbols_done)`
    /// - `pg_rows_dropped = symbols_committed.saturating_sub(symbols_done)`
    /// - `expected_serial_gaps = pg_rows_dropped`
    pub fn timeout_report(&self, cycle_timeout_ms: u64, elapsed_ms: u64, cooperative: bool) -> TimeoutReport;
}
```

2. **`Pipeline::progress(&self) -> CycleProgress`**：任意时刻可读；`run_cycle` 各阶段更新规则：
   - 进入 cycle（非空 watchlist）：`phase=Fetch`，`started_ms=now_ms`，`symbols_total=watchlist.len()`，`committed=0`，`done=0`，`in_flight=None`；
   - fetch 错误返回 `Err`：`phase=Idle`、`in_flight=None`（计数保持便于诊断；下一次 cycle 开始重置）；
   - fetch 成功进入逐标的循环：`phase=Persist`；
   - 每个标的：在发布 SHM 帧之前 `in_flight_symbol=Some(code)`；步骤 2 提交后 `symbols_committed += 1`；
     步骤 3 `persist_cycle` 返回（`Ok` 或 `Err` fail-open）后 `symbols_done += 1` 且 `in_flight_symbol=None`；
   - 循环正常结束：`phase=Idle`，`in_flight=None`；协作停止时保持 `phase=Persist`、`in_flight=None`（见 A-T3）。

3. **`stock_a_spider::metrics` 新模块**（`src/metrics.rs`，`lib.rs` `pub mod metrics;`，serde 已依赖）：

```rust
pub const METRICS_SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TimeoutMetrics {
    pub ts_ms: i64,
    pub phase: String,              // "fetch" | "persist"（CyclePhase::Idle 序列化为 "idle"）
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

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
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
    pub fn new(started_at_ms: i64) -> Self;             // schema=METRICS_SCHEMA，其余 0/None
    pub fn record_cycle_ok(&mut self, now_ms: i64);     // cycles_total += 1, cycles_ok += 1, updated_at_ms = now_ms
    pub fn record_cycle_failed(&mut self, now_ms: i64); // cycles_total += 1, cycles_failed += 1, updated_at_ms = now_ms
    /// cycles_total += 1, cycles_timeout += 1, 按 phase 增 timeouts_fetch/persist，
    /// 按 cooperative 增 cooperative_stops/hard_cancels，expected_serial_gaps += report.expected_serial_gaps，
    /// last_timeout = Some(TimeoutMetrics::from_report(ts_ms, &report))，updated_at_ms = ts_ms。
    pub fn record_timeout(&mut self, ts_ms: i64, report: &TimeoutReport);
    /// 原子写：先写 `<path>.tmp`（同目录）再 rename；父目录不存在时 `create_dir_all`；返回 IO 错误由调用方 warn。
    pub fn write_atomic(&self, path: &std::path::Path) -> std::io::Result<()>;
}

impl TimeoutMetrics {
    pub fn from_report(ts_ms: i64, report: &TimeoutReport) -> Self;
    /// CyclePhase → "fetch" | "persist" | "idle"
    pub fn phase_str(phase: CyclePhase) -> &'static str;
}
```

   JSON 文件示例（验收脚本读取）：`{"schema":1,"started_at_ms":...,"updated_at_ms":...,"cycles_total":...,"cycles_ok":...,"cycles_failed":...,"cycles_timeout":...,"timeouts_fetch":...,"timeouts_persist":...,"cooperative_stops":...,"hard_cancels":...,"expected_serial_gaps":...,"last_timeout":{...}|null}`。

4. **配置 `metrics_path`**（`Config` 顶层字段，D25）：
   - 默认 `"cycle_metrics.json"`（相对工作目录）；TOML `metrics_path = "..."`；环境变量 `SPIDER_METRICS_PATH`；
   - 空字符串 = 禁用指标文件写（合法，不报错）；
   - **热更新安全参数**：`reload_from_path` 合法时生效、失败整体保留旧值；不属于结构性参数（不触发「需重启」warn）；
   - `config.toml.example` 补注释说明。

5. **main 接线**（`src/main.rs`）：
   - 启动时 `let mut metrics = CycleMetrics::new(now_ms)`；
   - 每轮 cycle 开始 `let cycle_started = tokio::time::Instant::now(); let deadline = cycle_started + cycle_timeout;`；
   - `tokio::time::timeout(cycle_timeout, pipeline.run_cycle_until(now_ms, Some(deadline))).await`；
   - `Ok(Ok(stats))`：`metrics.record_cycle_ok(now_ms)`；若 `stats.timeout_stopped` 则**另记一次超时**（`metrics.record_timeout(now_ms, &report)`，`report = pipeline.progress().timeout_report(cycle_timeout_ms, elapsed_ms, true)`），
     并发一条含 `cycle 超时` 的结构化 WARN（字段同下）；
   - `Ok(Err(err))`：`metrics.record_cycle_failed(now_ms)` + 现有 `cycle 失败，跳过本周期` WARN（含 `error`）；
   - `Err(_)` 硬取消：`let report = pipeline.progress().timeout_report(cycle_timeout_ms, elapsed_ms, false); metrics.record_timeout(now_ms, &report);`
     `tracing::warn!` 字段（全部必填，字段名固定）：
     `kind = "cycle_timeout"`、`phase`（"fetch"|"persist"）、`cooperative`（bool）、`cycle_timeout_ms`、`elapsed_ms`、
     `symbols_total`、`symbols_committed`、`symbols_done`、`symbols_dropped`、`pg_rows_dropped`、`expected_serial_gaps`、
     `inflight_symbol`（无则 `""`）、`timeouts_total`（=metrics.cycles_timeout）、
     message 保留 `"cycle 超时，跳过本周期"`（兼容既有 `grep 'cycle 超时'`）；
   - 每轮结束（三种结果任一）后：若 `metrics_path` 非空，`metrics.write_atomic(Path::new(&config.metrics_path))`；失败只 `tracing::warn!(error=%err, path=..., "指标文件写入失败（fail-open）")`，不中止循环。

### A-T3 取消语义（选定：保留 gap + 计数 + 定位 in-flight 标的 + 不补造 + 协作停止消除常规 gap）

**选择**：不改变「先 SHM 帧 → 提交内存 serial/volume/aggregator → 再写 PG」的 fail-open 顺序（保持 M6 契约：PG 失败不阻塞帧与下一 cycle、不重复 serial）。
**新增协作停止**（`run_cycle_until(now_ms, deadline)`）：逐标的循环**顶部**（发布任何帧之前）若 `deadline` 已到，
停止本轮并把剩余标的计入 `symbols_skipped`（不发帧、不提交 serial、不写 PG）→ **标的边界停止，PG/serial/SHM 完全一致，0 gap**。
`tokio::time::timeout` 仍保留为**硬取消兜底**（fetch 挂起或单次 persist 卡住时 future 被 drop）：
- 取消发生在 **fetch 阶段**：整轮无帧、无 serial 提交、无 PG → `expected_serial_gaps=0`；
- 取消发生在 **persist 阶段**（在途标的已发 SHM + 已提交 serial、PG 事务被取消）：恰好该标的 PG 缺 1 行 →
  `pg_rows_dropped=1`、`expected_serial_gaps=1`、`inflight_symbol=<code>`；**不补造缺行、不重放、不双写**；
  SHM 视角 serial 连续（消费者以 SHM 为准），PG `ticks` 视角该 code 缺 1 个 serial，由 `cycle_metrics.json` 的
  `expected_serial_gaps` / `last_timeout` 与 `spider.log` 的 `cycle 超时` 结构化字段解释。

**公共 API（`src/pipeline.rs`）**：

```rust
impl CycleStats {
    // 既有字段不变；新增：
    pub timeout_stopped: bool,  // true=协作停止（deadline 到期，标的边界）
    pub symbols_skipped: usize, // 协作停止时未处理的标的数；未停止为 0
}

impl Pipeline {
    /// 既有签名不变：等价于 `run_cycle_until(now_ms, None)`。
    pub async fn run_cycle(&mut self, now_ms: i64) -> Result<CycleStats, PipelineError>;
    /// deadline=None：不检查（行为与旧 run_cycle 完全一致）；
    /// deadline=Some(d)：每个标的开始前（发布任何帧之前）若 `tokio::time::Instant::now() >= d`，
    ///   停止循环：phase 保持 Persist、in_flight=None，返回 Ok(stats) 且 timeout_stopped=true、
    ///   symbols_skipped=剩余未处理标的数；本标的及之后标的无帧/无 serial 前进/无 PG。
    pub async fn run_cycle_until(
        &mut self,
        now_ms: i64,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<CycleStats, PipelineError>;
    pub fn progress(&self) -> CycleProgress;
}
```

（`CycleStats` 仍 `Copy + Default + PartialEq + Eq`；既有字段与语义不变。空 watchlist 直接返回默认 stats 且 phase=Idle。）

### A-T4 验收口径（`docs/a-online-s2-close-checklist.md`，plan 负责同步）

- 收尾口径：serial gap 只有两类可解释：
  1. **cycle_timeout**：`cycle_metrics.json` 的 `expected_serial_gaps`（累计）与 `last_timeout`（phase/cooperative/inflight_symbol/pg_rows_dropped）
     + `spider.log` 中对应时间 `cycle 超时` 结构化字段；缺口必须为「单 code 缺 1 serial、分散、code/时间能对上 `inflight_symbol`/超时日志」；
  2. **PG 写失败 fail-open**：`PG 写入失败` 日志 / `db_failed>0`。
- 未解释 gap、值损坏、OHLC 异常仍硬门失败；`cycle_metrics.json` 缺失或 `schema≠1` 记为诊断缺口（不直接 FAIL，但须说明）。
- 超时率观测：`cycles_timeout / cycles_total`、`timeouts_fetch` vs `timeouts_persist`（不再只 grep 一条 WARN）。

## 3. 测试计划（Part A，开工前确认）

- **red/green 测试命令**：`cargo test --locked --all-targets`
  - 新增 `tests/cycle_timeout.rs`：
    - 非 ignored：`CycleProgress::timeout_report` 纯逻辑（fetch 阶段 0 gap；persist 硬取消在途 `committed=done+1` → `pg_rows_dropped=1`/`expected_serial_gaps=1`/`inflight_symbol` 保留；协作停止 `committed==done, inflight=None` → 0 gap；`symbols_dropped` saturating）；
    - 非 ignored：`CycleMetrics` 初始值/`record_cycle_ok`/`record_cycle_failed`/`record_timeout` 累计与 `last_timeout`、`write_atomic` 写临时文件后 serde_json 读回相等、覆盖写后无 `.tmp` 残留；
    - 非 ignored：`TimeoutMetrics::from_report` 与 `phase_str`（fetch/persist/idle）。
    - `#[ignore = "requires PostgreSQL"]`：fetch 阶段硬取消（慢源 `tokio::time::timeout` 10ms）→ `pipeline.progress()` phase=Fetch、committed=0、done=0、inflight=None、report 0 gap；SHM `write_count` 不变；PG 0 行；
    - `#[ignore = "requires PostgreSQL"]`：persist 阶段协作停止（`run_cycle_until(now_ms, Some(Instant::now()))`，mock 源返回 1 条有效 quote）→ `Ok(stats)`、`timeout_stopped=true`、`symbols_skipped=1`、无帧无 PG、`pipeline.progress()` committed=done=0、phase=Persist、report `expected_serial_gaps=0`；
    - `#[ignore = "requires PostgreSQL"]`：正常 cycle（deadline=Some(now+10s)）→ 全部处理、`timeout_stopped=false`、progress 回到 Idle、committed=done=total、帧/PG 与旧 `run_cycle` 行为一致。
  - `tests/cycle_metrics.rs`：`metrics_path` 默认 `"cycle_metrics.json"`、TOML 解析、`SPIDER_METRICS_PATH` 覆盖、空串合法、热更新生效、非法配置保留旧值。
  - 既有测试零回归（`run_cycle` 签名/语义不变）。
- **回归命令**：`cargo test --locked --all-targets` + `python3 -m unittest discover -s tests/python -p 'test_*.py' -v`；
  PG 集成（若环境有 `TEST_DATABASE_URL`）：`TEST_DATABASE_URL=... cargo test --locked --test cycle_timeout -- --ignored`。
- 兼容：`cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、standalone `cargo package --locked`。

## 4. 验收标准（Part A）

- [x] T1：`CycleProgress`/`TimeoutReport`/`CyclePhase`/`run_cycle_until`/`progress()` + `src/metrics.rs`（`CycleMetrics`/`TimeoutMetrics`/`write_atomic`）+ `metrics_path` 配置/环境变量/热更新 + main 结构化 `cycle 超时` WARN 与每轮写指标文件（fail-open）。
- [x] T3：协作停止（标的边界 0 gap）+ 硬取消语义（fetch 0 gap；persist 在途 1 gap，记录 inflight code，不补造/不重放/不双写）；`docs/a-online-frame-contract.md` §5/§8 澄清取消语义（不改已签核字段号）。
- [x] T4：`docs/a-online-s2-close-checklist.md` 口径（plan 同步；todo 负责 README/CHANGELOG）。
- [x] 文档：`docs/a-online-activation.md` §S2 已知缺陷引用 M8 状态；`docs/a-online-track-c.md` 取消语义；`config.toml.example`、`README.md`、`CHANGELOG.md`（版本号由 todo 按既有惯例，例 0.7.1；不 push、不打 tag 除非 main 指示）。
- [x] 证据：`docs/evidence/M8.jsonl`（test 用 `evidence_run` 记录）；`scope_check(M8)` PASS。

## 5. Part B（第二批，未开工）

- **T2 预算/耗时调优**：需 ops 只读诊断（278 次超时时间分布、fetch 各源延迟、200 次 per-symbol 事务耗时/池等待）+ 方案（cycle/source 预算参数或 PG 批量/单事务优化）+ 一个交易时段实测；预算变更须 user 批准（D25），本仓不 ssh/不改线上配置。
- **T5（可选）**：M7 recorder 2,621 parts / 98.4 MB 小文件评估（flush/分片参数，热更新），与 A 独立，可另列。

## 验收记录

- 2026-12-22T03:56:14.040Z **通过** by plan — head fbe03590 (dirty)
  - 依据: cargo package --locked --allow-dirty (exit 0)
  - 说明: M8 Part A 验收通过：T1 可观测（CycleProgress/TimeoutReport/CycleMetrics/write_atomic + 结构化 cycle 超时 WARN + metrics_path 热更新）、T3 取消语义（协作停止标的边界 0 gap + 硬取消保留 gap 语义，inflight 定位，不补造）、T4 checklist 口径 + frame-contract/track-c/activation/README/CHANGELOG 同步；证据 E1–E10（verify：cargo test 145 passed/0 failed/21 ignored、python 28 OK、fmt/clippy/package 通过）。PG ignored 5 用例因本机无 TEST_DATABASE_URL 未跑，由 CI postgres job 覆盖。Part B（T2 调优实测/T5 可选）转后续 M9 第二批；默认运行参数未改；Cargo 版本保持 0.7.0。 注意：最新证据之后工作区又发生了变化，建议重新跑 evidence_run。

