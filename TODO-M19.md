---
sha: a53733da4fd3e6f44bb3c243244a8059ef7c6fff
status: accepted
tdd: true
phase: P3
---

# TODO-M19: P1 #4 Close 分支/PgPool 超时——never-returning DB 下主循环继续推进（TDD）

> 对应 PLAN：`PLAN.md` § M19（v0.19，2027-01-01）
> 依据：audit item 309（data-main 2027-01-01 派单）**P1 #4**。源码复核（2027-01-01，读码）：
> `src/main.rs:228-264`（`LoopAction::Close` 分支 `pipeline.finalize_day(day_start).await` / `pipeline.run_retention(...).await` 无 timeout，PG 挂起/锁等会永久阻塞主循环）；
> `src/db.rs:67-70`（`PgPoolOptions::new().max_connections(5)` 无 `acquire_timeout`、连接无 `statement_timeout`）。
> 执行者：test@stock_a_spider（red）→ todo@stock_a_spider（green）→ test@stock_a_spider（verify）；plan 复核/验收，data-main 批准 commit。不 push/不部署/不 ssh。
> 开发理论：Linus 完整版（`/Users/jasxu/.orca/bots/broker-main-2/memory/linus-perspective.md`）+ 马列毛方法论（`memory/dev-theory.md`：实事求是、抓主要矛盾、实践检验）。编辑**只用 Edit/apply_patch/可审查 git apply 补丁**（根 CLAUDE.md §6.15）；禁止脚本式改写；提交前查 `git diff`；检查/测试命令保留真实退出码。

## 0. 契约（钉死，red tests 按此写）

1. **lib API（测试钉死路径/名字）**：`stock_a_spider::pipeline::{CloseStep, run_close_step}`：
   ```rust
   #[derive(Debug, PartialEq, Eq)]
   pub enum CloseStep<T> { Done(T), TimedOut, Failed(String) }
   pub async fn run_close_step<T, F>(timeout: std::time::Duration, fut: F) -> CloseStep<T>
   where F: std::future::Future<Output = Result<T, PipelineError>>;
   ```
   `Ok(v)` → `Done(v)`；`Err(e)` → `Failed(e.to_string())`；`timeout` 到期 → `TimedOut`（future 被 drop）。
2. **main.rs Close 分支**（两处都包 `run_close_step(Duration::from_millis(config.close_task_timeout_ms), ...)`）：
   - `finalize_day`：`Done(count)` → `tracing::info!(finalized = count, "收盘 finalize 完成")` + `session.mark_finalize_success(day)`；`TimedOut` → `tracing::warn!(timeout_ms = config.close_task_timeout_ms, "收盘 finalize 超时，将重试")` 不 mark；`Failed(err)` → `tracing::warn!(error = %err, "收盘 finalize 失败，将重试")` 不 mark；
   - `run_retention`：`Done(Some(stats))` → info（`ticks_deleted`/`klines_deleted`）+ mark；`Done(None)` → info（默认停用跳过）+ mark；`TimedOut` → warn（含 `timeout_ms`，「retention 清理超时，将重试」）不 mark；`Failed(err)` → warn 不 mark；
   - 失败/超时后保持既有 `if session.close_tasks_pending(day) { tokio::time::sleep(poll_interval).await; }` → 下一轮 `next_action` 仍返回 `Close{...due}` 重试（主循环继续推进，不永久阻塞）。
   - 取消安全：超时 drop future 后，finalize 重试依赖既有 `Publisher` finalized 集合（同 bar 不重发 finalized=true）与 PG `upsert_kline` 幂等（既有 `finalize_day_publishes_finalized_bar_only_once_on_pg_retry` 语义），不新增机制。
3. **配置**（`src/config.rs` + `config.toml.example`；D25 配置化，不硬编码）：
   - `PsqlConfig` 新增 `acquire_timeout_ms: u64`（默认 **5000**）、`statement_timeout_ms: u64`（默认 **10000**）；`[psql]` 节可配；env `SPIDER_PSQL_ACQUIRE_TIMEOUT_MS` / `SPIDER_PSQL_STATEMENT_TIMEOUT_MS` 可覆盖（可选但按现有 apply_env 风格加）；`validate()` 要求两者 > 0；
   - `Config` 新增 `close_task_timeout_ms: u64`（默认 **30000**）；env `SPIDER_CLOSE_TASK_TIMEOUT_MS` 可覆盖；`validate()` 要求 > 0；
   - 热更新：`close_task_timeout_ms` 属安全运行参数（`reload_from_path` 合法时生效并写入 `self.close_task_timeout_ms`）；`psql` 已有结构性比较（`self.psql != new.psql`）→ pool 超时变更需重启（保留旧值 + warn 既有行为）；
   - `config.toml.example` 同步注释与默认值。
4. **`Db`（`src/db.rs`）**：
   - 新增 `pub async fn connect_with_timeouts(dsn: &str, acquire_timeout: std::time::Duration, statement_timeout: std::time::Duration) -> Result<Self, sqlx::Error>`：`PgPoolOptions::new().max_connections(5).acquire_timeout(acquire_timeout)`，并在 `after_connect` 对每条新连接执行 `SET statement_timeout = '<ms>ms'`（ms 取 `statement_timeout.as_millis()`，u64 直接内插无注入；或等价 `set_config('statement_timeout', ...)`）；
   - `Db::connect(dsn)` 保留签名与语义，等价调用 `connect_with_timeouts(dsn, 5000ms, 10000ms)`；
   - `Db::connect_in_schema(dsn, schema)` 保留签名（测试隔离库用默认 10000ms statement_timeout；其 `after_connect` 闭包内追加 `SET statement_timeout`，与 `search_path` 同闭包）；
   - `main.rs` 启动改为 `Db::connect_with_timeouts(&config.psql.dsn, Duration::from_millis(config.psql.acquire_timeout_ms), Duration::from_millis(config.psql.statement_timeout_ms))`。
5. **不做**：不改 `Pipeline` 的 PG 写语义/事务边界/`finalize_day` 内部循环；不改 `Db` 其他公开方法签名；不改 `scheduler` 时段；不引入新依赖（tokio/sqlx 已有）；不改 `CycleStats`/帧/SHM。
6. **acquire_timeout 语义注记（green 阶段实证）**：sqlx `PgPoolOptions::acquire_timeout` 同时约束池 `acquire()`（含建立新连接的 PG 握手）与 `connect()` 首次建连；宿主高负载下实测 PG TCP connect 36–3762ms，故 red 测试 `acquire_timeout=150ms` 会随机在 connect 阶段 `PoolTimedOut`（非实现缺陷）。测试 re-baseline 为 1500ms 且初始 connect 带最多 3 次重试（容忍负载尖峰），第 6 次 acquire 上界 <6000ms；statement_timeout 用例 `pg_sleep(1)`→`pg_sleep(3)` + 上界 <2500ms（负载下仍能区分「被取消」与「跑完 3s」）。实现语义不变。

## 1. 影响文件

- **影响文件**:
  - `src/config.rs`
  - `src/db.rs`
  - `src/pipeline.rs`
  - `src/main.rs`
  - `config.toml.example`
  - `src/frame.rs`（仅 clippy 0.1.101 `manual_range_patterns` 等价 lint 改写：`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`，2 处；不改语义/帧格式/64B header；与 M16 同一改动/M16 已合入，lane 基座较早故同改）
  - `tests/close_timeout.rs`（新，非 PG）
  - `tests/db_timeouts.rs`（新，PG `#[ignore]`；re-baseline：acquire 用例 acquire_timeout 150ms→1500ms + 第 6 次 acquire 上界 <6000ms + 初始 connect 最多 3 次重试；statement_timeout 用例 pg_sleep(1)→(3) + 上界 <2500ms；断言语义不变——因 sqlx acquire_timeout 同时约束首次 connect/新连接 PG 握手，高负载下实测 connect 36–3762ms）
  - `tests/config_reload.rs`（仅当现有断言受新字段影响时最小同步；不改既有语义断言）
  - `docs/evidence/M19.jsonl`
  - `docs/milestones/M19/handoff.md`
  - `TODO-M19.md`
  - `PLAN.md`

> 不改 `src/kline.rs`/`src/publisher.rs`/`src/shm.rs`/`src/source/**`、`Cargo.*`、`migrations/**`、`docs/a-online-*.md`（除非口径漂移需同步，先报 plan）；不改其它仓；不部署/不 ssh/不 push。

## 2. 任务

- [ ] **T1（test，red）**：
  - 新增 `tests/close_timeout.rs`（非 PG）：
    - `CloseStep` 形状：`run_close_step(Duration::from_millis(50), std::future::pending::<Result<usize, PipelineError>>()).await == CloseStep::TimedOut` 且耗时 < 500ms；`ready(Ok(7))` → `Done(7)`；`ready(Err(PipelineError::Source(SourceError::Unavailable("x".into()))))` → `Failed(msg 含 x)`；
    - **never-returning DB stub 下主循环继续推进**：按 main Close 分支语义写驱动循环（`TradingSession::default()` + 脚本化 stub futures：第 1、2 轮 `pending`（永不返回），第 3 轮 `ready(Ok(1))`；每次 `CloseStep::Done` 才 `mark_finalize_success(day)`，`TimedOut`/`Failed` 不 mark）：断言 3 轮在有限时间（< 2s）内推进完；前两轮后 `close_tasks_pending(day)==true`；第三轮后 == false；总计 `TimedOut` 2 次、`Done` 1 次。并在第 1 轮后验证 `session.next_action(close_time, &hours, &[])` 仍返回 `LoopAction::Close{finalize_due:true,..}`（重试路径）；
    - 配置（可同文件）：`Config::default()` 的 `close_task_timeout_ms==30000`、`psql.acquire_timeout_ms==5000`、`psql.statement_timeout_ms==10000`；TOML `[psql] acquire_timeout_ms/statement_timeout_ms` + 顶层 `close_task_timeout_ms` 解析；`validate()` 对三者任一为 0 返回 `ConfigError::Invalid`；`reload_from_path` 改 `close_task_timeout_ms` 生效、改 `[psql] acquire_timeout_ms` 保留旧值（结构参数需重启）；
  - 新增 `tests/db_timeouts.rs`（`#![allow(...)]` 如需；`#[ignore = "requires PostgreSQL"]`）：
    - `statement_timeout`：`Db::connect_with_timeouts(&dsn, Duration::from_secs(5), Duration::from_millis(120))` → `SELECT current_setting('statement_timeout')` 返回含 `120ms`；`SELECT pg_sleep(1)` 在 < 900ms 内返回 Err（error 文本含 `timeout`/`canceling` 任一，宽松匹配小写）；随后 `SELECT 1` 成功（连接池未坏）；
    - 默认：`Db::connect(&dsn)` → `SELECT current_setting('statement_timeout')` 为 `10s`（或 `10000ms`）；
    - `acquire_timeout`：`Db::connect_with_timeouts(&dsn, Duration::from_millis(150), Duration::from_secs(5))`，`let _held: Vec<_> = (0..5).map(acquire).collect`（占满 `max_connections=5`）后第 6 次 `pool.acquire()` 在 < 1.5s 返回 `Err`（`PoolTimedOut`）；释放后 acquire 恢复成功；
    - （可选）`connect_in_schema` 仍可用且 `statement_timeout` 为默认（`10s`）。
  - red 证据：两文件在未改源码时编译失败（缺 `CloseStep`/`run_close_step`/`connect_with_timeouts`/新配置字段）即 red；记录 handoff。
- [ ] **T2（todo，green）**：实现契约 1–4；使 T1（含 PG `--ignored` 本地实跑）全绿；`cargo fmt`；`evidence_run` green；`milestone_complete`。
- [ ] **T3（test，verify）**：复跑 T1（含 PG）+ 全量回归；报告 plan。

## 3. 验收标准

<<<<<<< HEAD
- [ ] `run_close_step` 三态语义正确；never-returning stub 下主循环 Close 重试驱动 3 轮在有限时间推进，仅 `Done` mark 成功。
- [ ] main.rs Close 分支 finalize 与 retention 都用 `close_task_timeout_ms` 包装；超时/失败 warn 不 mark，下一轮重试（`close_tasks_pending` 语义不变）。
- [ ] `Db::connect_with_timeouts` 的 `acquire_timeout` 与 `statement_timeout` 在本地 PG 实测生效（`pg_sleep(1)` 快速中断 + 后续查询恢复；占满池 acquire 快速 `PoolTimedOut`）；`Db::connect`/`connect_in_schema` 默认 5000/10000ms 语义保留。
- [ ] 配置默认值/TOML/env/校验（>0）/热更新（close 安全参数生效、psql 结构参数保留旧值）符合契约；`config.toml.example` 同步。
- [ ] `cargo fmt -p stock_a_spider -- --check`、`cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings`、`cargo test -p stock_a_spider --locked --all-targets` exit 0（scoped `-p stock_a_spider`：canonical 在伞仓 workspace 内，不得全 workspace 成员执行）；PG 测试本地实跑记录；`scope_check(M19)` PASS；编辑来源合规（§6.15）；不 push。
=======
- [x] `run_close_step` 三态语义正确；never-returning stub 下主循环 Close 重试驱动 3 轮在有限时间推进，仅 `Done` mark 成功。
- [x] main.rs Close 分支 finalize 与 retention 都用 `close_task_timeout_ms` 包装；超时/失败 warn 不 mark，下一轮重试（`close_tasks_pending` 语义不变）。
- [x] `Db::connect_with_timeouts` 的 `acquire_timeout` 与 `statement_timeout` 在本地 PG 实测生效（`pg_sleep(1)` 快速中断 + 后续查询恢复；占满池 acquire 快速 `PoolTimedOut`）；`Db::connect`/`connect_in_schema` 默认 5000/10000ms 语义保留。
- [x] 配置默认值/TOML/env/校验（>0）/热更新（close 安全参数生效、psql 结构参数保留旧值）符合契约；`config.toml.example` 同步。
- [x] `cargo fmt -p stock_a_spider -- --check`、`cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings`、`cargo test -p stock_a_spider --locked --all-targets` exit 0（scoped `-p stock_a_spider`：canonical 在伞仓 workspace 内，不得全 workspace 成员执行）；PG 测试本地实跑记录；`scope_check(M19)` PASS；编辑来源合规（§6.15）；不 push。
>>>>>>> 3ed215d (wip M19 pre-rebase)

- **测试命令**: `cargo test -p stock_a_spider --locked --test close_timeout`
- **回归命令**: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo fmt -p stock_a_spider -- --check && cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings && cargo test -p stock_a_spider --locked --all-targets && TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test db_timeouts -- --ignored --test-threads=1`

## 4. 证据要求

```text
evidence_run(command="cargo test --locked --test close_timeout", milestone="M19")   # red 编译失败/必败；green/verify 必过
evidence_run(command="TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test db_timeouts -- --ignored --test-threads=1", milestone="M19")
evidence_run(command="<回归命令>", milestone="M19")
```

## 5. 兼容性与回滚

- 影响：主循环 Close 分支超时不再永久阻塞（warn + 下轮重试）；PG 每连接 statement_timeout=10s、池 acquire 超时=5s（配置可调）；默认行为对正常 PG 无影响（正常语句 < 10s、正常 acquire < 5s）。重启 finalize 超时取消后的重试依赖既有幂等（不重发 finalized bar，PG upsert 幂等）。
- 回滚 = 反向提交 `src/config.rs`/`src/db.rs`/`src/pipeline.rs`/`src/main.rs`/`config.toml.example` + 测试 diff。
- 不部署/不 ssh/不 push；不连生产 PG（仅本地/test DB）。

## 6. 提交与交付

- lane 内 `commit_request(repo="stock_a_spider", message="fix(M19): P1 #4 Close 分支 finalize/retention 超时（run_close_step + close_task_timeout_ms）与 PgPool acquire/statement_timeout（psql.*_timeout_ms）；never-returning DB 下主循环继续推进（TDD；evidence）", files=[...])` → data-main 批准 → `commit` → main `lane_merge`（不 push）。

## 验收记录

- 2026-12-31T19:24:57.003Z **通过** by plan — head a53733da (dirty)
  - 依据: git diff --check (exit 0)
  - 说明: plan 验收（Linus 完整版 + 马列毛方法论）：【品味评分】🟢 好品味；【致命问题】无；【改进方向】无阻塞（可选：main Close 分支 close_timeout 绑定提取一次、config/db 默认常量去重——非本 M 返工项）。P1 #4 根因：Close 分支 finalize_day/run_retention 无 timeout + PgPool 无 acquire_timeout/statement_timeout 可永久阻塞主循环。修法：lib 新增 pipeline::{CloseStep, run_close_step}（tokio::time::timeout 单点）；main Close 分支 finalize/retention 均包 run_close_step(close_task_timeout_ms)，Done 才 mark，TimedOut/Failed warn 不 mark，下轮 close_tasks_pending 重试；Config 增 close_task_timeout_ms=30000（热更安全参数）/PsqlConfig acquire_timeout_ms=5000、statement_timeout_ms=10000（结构参数）+ env/校验/示例同步；Db::connect_with_timeouts（acquire_timeout + after_connect SET statement_timeout），connect/connect_in_schema 默认 5s/10s；src/frame.rs 2 行 b'0'..=b'3' 等价 lint（同 M16）。TDD：red E1/E2 exit 101 → green E12 close_timeout 9 passed exit 0、E13 PG db_timeouts 4 passed exit 0、E14 原样 scoped 回归 exit 0 → verify E15/E16/E17/E18 exit 0（pinned hash close_timeout 3e39132e / db_timeouts aaf81663 / config_reload b53593e0 一致；scope_check PASS；re-baseline：acquire 150ms→1500ms + connect 最多 3 次重试 + 上界 6000ms；statement_timeout pg_sleep(3)+上界 2500ms，因 sqlx acquire_timeout 同时约束首次 connect 且宿主高负载 PG connect 36–3762ms）。影响核查：仅 lane 11 files；不改 Pipeline PG 写语义/事务边界/Db 其它签名/scheduler/CycleStats/帧/SHM/迁移/他仓；不 push/不部署/不 ssh。注：main.rs/canonical 既有测试未改。

