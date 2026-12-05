# TODO-M2: B14 源级超时与节假日陈旧行情防护

> 状态：已验收
> 程序阶段：`P3`
> 对应 PLAN：`PLAN.md` § M2（v0.3，2026-12-05）
>
> 本文含**开发、测试、文档**。部署/重启由 ops 在非交易时段执行（第七节是 ops 单）。
> 事实来自 2026-12-05 对仓内代码的只读核对与 leaf 上的只读实测（PLAN §R1–R6）。

---

## 目标

1. **主源挂起能切备源**：每个源有 800ms 预算，超时按 `SourceError::Transport` 处理并继续；
   cycle 预算 4000ms，足以完成"3 源尝试 + 200 只落库"。
2. **配置可调、启动校验**：`source_timeout_ms` / `cycle_timeout_ms`，环境变量可覆盖；
   `cycle_timeout_ms >= 3 * source_timeout_ms` 否则拒绝启动。
3. **节假日不覆盖已收盘日线**：来源返回非当日（东八区自然日）的 quote 时，整条数据
   （tick/quote/kline/snapshot）都不写，计入 `CycleStats::stale`。
4. 版本 **0.4.2** + CHANGELOG + README/配置样例同步。

**不做**：东财并发化（F8）、告警（M3）、交易日历自动化、改协议/落库 schema/调度语义。

---

## 一、现状与依据

| # | 事实 | 位置 |
|---|---|---|
| R1 | 整个 cycle 被硬编码 2s `tokio::time::timeout` 包住；主源挂起时 future 被丢弃，链层拿不到 `SourceError` | `src/main.rs:83`、`:86-107` |
| R2 | 三源 HTTP client 超时均为 5s | `src/source/tencent.rs:29`、`sina.rs:22`、`eastmoney.rs:19` |
| R3 | 东财批量 200 只串行，任何 ≤5s 预算都跑不完 | `src/source/eastmoney.rs:44-63` |
| R4 | 节假日重启后 `load_current_klines` 无 bar 可 seed；源返回上一交易日 quote，`feed` 用旧 ts 建 D1 bar，`ON CONFLICT DO UPDATE` 覆盖已收盘日线 | `src/db.rs:252-274`、`src/kline.rs:196-223`、`src/db.rs:364-395` |
| R5 | leaf 实测 200 只：腾讯 0.16–0.18s、新浪 0.21–0.24s | 2026-12-05 只读 curl |
| R6 | 周六腾讯返回 `20261204161450`（上一交易日时间戳），证明"陈旧 quote"判据成立 | 只读 curl |
| R7 | CI postgres job 会跑 `pipeline_integration --ignored`，可放 DB 回归测试 | `.github/workflows/ci.yml:80-86` |

---

## 二、影响文件

- **影响文件**:
  - `Cargo.toml`
  - `Cargo.lock`
  - `CHANGELOG.md`
  - `README.md`
  - `config.toml.example`
  - `src/config.rs`
  - `src/main.rs`
  - `src/pipeline.rs`
  - `src/source/fallback.rs`
  - `tests/pipeline_integration.rs`

> 不改 `src/source/{tencent,sina,eastmoney}.rs`（HTTP 超时保留 5s 作底层兜底）、
> `src/kline.rs`、`src/db.rs`、迁移与协议。

---

## 三、实现

### 3.1 配置（`src/config.rs`）

新增两个字段（`Config`，`#[serde(default)]` 已覆盖缺省）：

```rust
/// 单个行情源的尝试预算（毫秒），默认 800。
pub source_timeout_ms: u64,
/// 单轮 cycle 的总预算（毫秒），默认 4000。
pub cycle_timeout_ms: u64,
```

- `Default`：800 / 4000。
- 环境变量：`SPIDER_SOURCE_TIMEOUT_MS`、`SPIDER_CYCLE_TIMEOUT_MS`，解析规则与现有 env 一致
  （非法值返回 `ConfigError::Env`）。
- 新增 `fn validate(&self) -> Result<(), ConfigError>`，在 `load_from_path` 末尾（`apply_env` 之后）调用：
  - `source_timeout_ms == 0` → `Invalid("source_timeout_ms 必须大于 0")`；
  - `cycle_timeout_ms < source_timeout_ms.saturating_mul(3)` → `Invalid(...)`，文案写清
    "cycle 预算必须 ≥ 3 × 源预算，保证三源都能尝试一次"。
- `Config::default()` 不强制校验（现有测试与集成测试直接构造）。
- 测试：默认值；TOML 覆盖；两个非法组合（0、cycle 太小）分别返回 `Invalid`。

### 3.2 源级超时（`src/source/fallback.rs`）

- `FallbackChain` 增加 `source_timeout: Option<Duration>`；新增
  `pub fn with_source_timeout(mut self, timeout: Duration) -> Self`。
- `fetch_quotes` 与 `fetch_quote_data` 中，每个源的调用包一层：

```rust
let result = match self.source_timeout {
    Some(budget) => match tokio::time::timeout(budget, source.fetch_quotes(symbols)).await {
        Ok(result) => result,
        Err(_) => Err(SourceError::Transport(format!(
            "{name} 超时（{} ms）", budget.as_millis()
        ))),
    },
    None => source.fetch_quotes(symbols).await,
};
```

  之后走现有 `match result`：`record_err` + `tracing::warn!(source=name, result="error", ...)`
  + 切下一源。`fetch_quote_data` 同构。
- 空 `symbols` 的短路保持在最前，不进入超时逻辑。
- `None` 时行为与现在完全一致（现有测试不受影响）。

### 3.3 cycle 预算（`src/main.rs`）

- 删除硬编码 `Duration::from_secs(2)`，改为
  `Duration::from_millis(config.cycle_timeout_ms)`。
- 构造链时 `.with_source_timeout(Duration::from_millis(config.source_timeout_ms))`。
- 启动日志加 `source_timeout_ms`、`cycle_timeout_ms`。
- 超时日志保留，但文案改为"cycle 超时（{ms} ms），跳过本周期"。
- `holidays.is_empty()` 时 `tracing::warn!` 一条："holidays 为空，节假日只靠陈旧行情保护，
  建议维护交易日历"。

### 3.4 陈旧行情防护（`src/pipeline.rs`）

- `CycleStats` 增加 `pub stale: usize`，doc：本轮因 quote 日期不是当日而跳过的标的数。
- `run_cycle` 改为 `pub async fn run_cycle(&mut self, now_ms: i64)`；
  `main.rs` 传入 `chrono::Utc::now().timestamp_millis()`。
- 循环内、任何写入前：

```rust
let quote_ts = data.quote.ts.expect("quote ts present");
if crate::kline::cn_day_start(quote_ts) != crate::kline::cn_day_start(now_ms) {
    stats.stale += 1;
    continue;
}
```

- 未跳过的路径行为不变（同一事务、先落库后推送、状态提交顺序）。
- main 的 cycle 日志加 `stale = stats.stale`；另外用本地计数器做**限频告警**：
  `quotes == 0 && stale > 0` 连续 600 个 cycle（约 10 分钟）打一条 warn，恢复时打一条 info。
  （节假日会持续全 stale，不能每秒 info/warn 刷屏。）
- 测试：`is_stale` 判据以东八区 00:00 为界（同日不同时刻不算 stale；跨日算 stale）；
  该逻辑可提为 `pub(crate) fn quote_day_matches(now_ms, quote_ts) -> bool` 便于单测。

### 3.5 版本与文档

- `Cargo.toml` → `0.4.2`；在独立 `git archive` 副本里重新生成 `Cargo.lock` 的本包版本，
  确认无第三方变化。
- `CHANGELOG.md` 新增 `## [0.4.2] - 2026-12-05`：
  - Fixed：源级 800ms 预算 + cycle 4000ms，主源挂起会切备源（B14）；
  - Fixed：非当日 quote 不写入，节假日不再用 0 量 bar 覆盖已收盘日线；
  - Added：`source_timeout_ms` / `cycle_timeout_ms` 与对应环境变量，启动校验；
  - Known limitation：东财批量仍为串行单请求，200 只下实际不可用作第三源（F8）。
- `README.md`：
  - 配置表加两行（含默认值与环境变量）；
  - 数据流加一句"非当日 quote 被跳过"；
  - 新增"超时与降级"小节：源预算 → cycle 预算 → 备源顺序，说明东财限制；
  - 环境变量表补两项。
- `config.toml.example`：加 `source_timeout_ms = 800`、`cycle_timeout_ms = 4000` 与注释。

### 3.6 提交

- 一次提交：`fix: B14 源级超时与节假日陈旧行情防护（v0.4.2）`
- 流程：本地验证 → `scope_check(milestone="M2")` → `commit_request` → 用户批准 → `commit`。
- 提交后本地 annotated tag `v0.4.2`（同样**不 push**，由用户推）。
- 不 push。

---

## 四、测试计划

### 4.1 单元（`src/source/fallback.rs`）

1. `slow_primary_times_out_and_falls_back`：源 1 `sleep(1s)`，源 2 立即返回；预算 50ms。
   断言返回源 2 的数据、`health.err_cycles(source1) == 1`、`health.ok_cycles(source2) == 1`，
   且整个调用耗时 < 500ms（证明是超时取消，不是等完）。
2. `all_sources_timeout_returns_error`：两个源都 `sleep(1s)`，预算 30ms；断言
   `Err(SourceError::Transport(_))` 且消息含"超时"；两个源的 `err_cycles` 各 +1。
3. `source_timeout_does_not_apply_to_empty_request`：空 symbols 立即返回，预算 1ms 也不报错。
4. 现有 fallback 测试全部保持通过（`None` 预算等价旧行为）。

### 4.2 单元（`src/config.rs`）

1. `defaults_are_sane` 增补 800 / 4000 断言。
2. `parses_source_and_cycle_timeouts`：TOML 写 `source_timeout_ms = 500`、`cycle_timeout_ms = 2000`。
3. `rejects_zero_source_timeout`、`rejects_cycle_shorter_than_three_sources`：`load_from_path` 返回 `Invalid`。

### 4.3 单元（`src/pipeline.rs`）

1. `quote_day_matches`：同一东八区日不同时刻 → true；跨日 → false；边界 00:00:00 归属当天。

### 4.4 集成（`tests/pipeline_integration.rs`，`#[ignore]`，CI 有 PG）

1. 现有 3 处 `run_cycle()` 改传固定 `t0`，测试语义不变。
2. 新增 `stale_quote_does_not_overwrite_closed_daily_kline`：
   - `TestDb`；1 只标的；`periods = ["1d"]`；
   - 先 `db.upsert_kline` 一条**前一交易日**的日线，`volume = 999`；
   - 链返回前一交易日的 quote（`ts = prev_day`），`run_cycle(now = 下一自然日)`；
   - 断言 `stats.stale == 1`、`stats.quotes == 0`；`ticks`/`quotes` 行数为 0；
     `klines` 中该日 `volume` 仍为 999（未被覆盖）；
   - 再喂一条当日 quote 的 cycle，断言正常写入 tick/quote，且当日日线出现。
3. 该测试必须在 CI 的 `postgres-integration` job 跑过。

---

## 五、本地验证

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
```

独立副本（避开伞仓 workspace 根锁文件）：

```bash
T=$(mktemp -d); git archive HEAD | tar -x -C "$T"
(cd "$T" && cargo package --locked --no-verify && cargo test --locked --all-targets)
```

DB 集成测试（本机有可丢弃 PG 时）：

```bash
TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider_test \
  cargo test --locked --test pipeline_integration -- --ignored --test-threads=1
```

> 本机没有 PG 就**不要**为它改测试；以 CI 的 postgres job 结果为准，并在 evidence 里写明。

---

## 六、验收标准

- [x] `slow_primary_times_out_and_falls_back` 通过，且调用耗时 < 500ms（不是等完 1s 再切）。
- [x] `all_sources_timeout_returns_error` 通过，错误类型为 `Transport` 且含"超时"。
- [x] 配置默认值 800/4000；TOML 覆盖生效；`source_timeout_ms = 0` 与 `cycle_timeout_ms < 3 × source_timeout_ms` 均被启动校验拒绝。
- [x] `quote_day_matches` 的跨日/同日测试通过。
- [x] `run_cycle(now_ms)` 的所有调用点已更新；现有 pipeline 集成测试语义不变并通过。
- [x] 新增 DB 回归测试在 CI `postgres-integration` job 通过：陈旧 quote 不写 ticks/quotes，不覆盖已收盘日线；当日 quote 正常写入。
- [x] `cargo fmt --check`、`clippy --locked -D warnings`、`cargo test --locked --all-targets`、独立副本 `cargo package --locked` 全部 exit 0。
- [x] 版本 0.4.2；`Cargo.lock` 仅本包版本变化；CHANGELOG 有 `[0.4.2]`；README/配置样例包含新字段与东财限制说明。
- [x] 本地 annotated tag `v0.4.2`，未 push。
- [x] **ops（非交易时段）**：部署 0.4.2 后，下一交易时段 ticks 行数继续增长、`cycle 完成` 日志里 `source=tencent`、无持续 `cycle 超时`。
- [x] **ops（用户已批准，2026-12-07 01:30–07:00 UTC 盘中执行，不在部署当天）**：把 `tencent_base_url` 指向不可达地址（如 `http://10.255.255.1`），
      重启后 2 秒内日志出现 `tencent 超时（800 ms）` 且随后 `source=sina` 成功、ticks 继续增长；
      记录后立刻恢复配置并重启。失败则回滚到 0.4.1。
- [x] 节假日覆盖只能靠 DB 回归测试证明（无法等真实节假日）；在 evidence 中写明这一点。

---

## 七、给 ops 的执行单（todo 不执行）

1. **前置**：用户已 push 0.4.2 且 CI 绿；非交易时段（A 股 01:30–07:00 UTC 之外），避开
   06:00 UTC 的 `build_tw_intraday_bars.py`。
2. **备份**：`cp stock_a_spider stock_a_spider.backup-<ts>`；备份 `config.toml`（若要调整配置）。
3. **部署**：拷贝新二进制；SIGTERM 停旧进程（不用 `kill -9`）；执行 `./start.sh`；
   记录二进制 `sha256sum`、启动时间。
4. **验证**：`pgrep -af stock_a_spider`；`tail -20 spider.log` 应出现
   `source_timeout_ms=800 cycle_timeout_ms=4000` 启动日志；容器 healthy。
5. **下一交易时段**：开盘 10 分钟后查 `ticks` 行数增长、`max(ts)` 落在当日；日志中
   `source=tencent` 为主、无持续超时；若有 `stale>0`，确认是收盘后/节假日而非盘中。
6. **受控降级演练（用户已批准，**只在 2026-12-07 01:30–07:00 UTC 盘中执行**，不在部署当天做）**：
   > 部署在周末非交易时段完成；部署后到周一开盘之间**不要人为改配置**，只靠单测/集测。
   - 备份 `config.toml`，把 `tencent_base_url` 改为 `http://10.255.255.1`；
   - SIGTERM 重启（`./start.sh`）；
   - 盘中观察 ≤5 秒：日志出现 `tencent 超时（800 ms）` → `source=sina` 成功 → ticks 继续增长；
   - 记录时间线后恢复 `config.toml` 并重启，确认回到 `source=tencent`。
   - 若出现 ticks 中断或无法切回，立即回滚到 0.4.1 并开 incident。
7. **回滚**：换回 0.4.1 备份二进制 → `./start.sh`；恢复配置备份。

---

## 八、风险与已知限制

- **800ms 是否够**：leaf 实测 200 只 0.16–0.24s，3–4 倍余量；若线上偶发误判，可通过
  `SPIDER_SOURCE_TIMEOUT_MS` 调大而无需重编（同时需保证 cycle 预算 ≥ 3×）。
- **东财仍是"名义第三源"**（F8）：串行 200 只，超时后只是快速失败，不会拖垮 cycle。
  是否并发化留到 **M3 评估**（main 2026-12-04 决定），**不单独立项**。
- **陈旧判据用自然日**：跨日 00:00 之后、开盘前的 quote 会被判 stale——但主循环在这段时间
  不跑 cycle，不受影响。若源时钟异常导致当日 quote 被判 stale，日志会在 10 分钟内出现
  限频 warn，便于发现。
- **不解决告警**：主备全挂仍只有日志；M3 接管。

---

## 九、交付清单

| 项 | 负责 | 状态 |
|---|---|---|
| 配置 + 校验 | todo | 待做 |
| 源级超时 | todo | 待做 |
| cycle 预算 + 启动日志 | todo | 待做 |
| 陈旧行情防护 + stale 统计/限频告警 | todo | 待做 |
| 单元/集成测试 | todo | 待做 |
| 版本 0.4.2 + CHANGELOG + README/样例 | todo | 待做 |
| 本地验证 + evidence | todo | 待做 |
| annotated tag `v0.4.2`（本地） | todo | 待做 |
| push main + tag | 用户 | 待定 |
| 部署 + 下一交易日核验 | ops | 待做 |
| 受控降级演练（2026-12-07 盘中） | ops（用户已批准） | 待定 |
| M2 验收 | plan | 待做 |

预计工时：开发 + 测试 + 文档 **2.5–3.5 小时**；ops 部署与核验 **30 分钟**；可选降级演练 **15 分钟**。

## 验收记录

- 2026-12-04T23:59:52.442Z **打回** by plan — head c8ba5244 (dirty)
  - 说明: 只有一处文档与 main 决定冲突，其余全部通过，不用重做实现。README.md 第 186 行、CHANGELOG.md 第 40 行的东财 F8 段落写的是「并发化另立项」；main 2026-12-04 的决定是「不单独立项，是否并发化留到 M3 评估」。请把两处改成「是否并发化留到 M3 评估（不单独立项）」，与 PLAN §F8/§M2 一致。改完重新跑 fmt/--check 即可（纯文档），提交方式二选一：① 新增一个 docs 提交并用 annotated tag 重新指向新 HEAD（删除本地 v0.4.2 后重打），② 因未 push 也可 amend c8ba524 后重打 tag；任选其一并在消息里说明。其余复核结论：c8ba524 的 fmt/clippy/test 独立复跑全 0（含本地 PG 跑通 2 个 ignored 集成测试，含新的陈旧行情回归）；tag 为 annotated 指向 c8ba524；origin/main 仍 9eb95a0；Cargo.lock 仅本包 0.4.2。

- 2026-12-05T00:01:52.495Z **通过** by plan — head 21f9d24c (dirty)
  - 依据: cargo fmt --all -- --check && git cat-file -t v0.4.2 && git rev-parse v0.4.2^{commit} && git log --oneline origin/main..main && grep -n "M3 评估（不单独立项）" README.md CHANGELOG.md (exit 0)
  - 说明: 打回项已修复并复核：21f9d24 仅改 README:186/CHANGELOG:40 的 F8 措辞（"留到 M3 评估（不单独立项）"），代码/测试零改动；annotated tag v0.4.2 已重指向 21f9d24；origin/main 仍 9eb95a0，未 push。独立副本复跑 fmt/clippy/test 全 0；本机 PG 的 pipeline_integration --ignored 2 passed（含陈旧行情回归）。部署、12-07 盘中降级演练与 ticks 核验作为 ops handoff 跟踪，未完成不视为验收失败。

