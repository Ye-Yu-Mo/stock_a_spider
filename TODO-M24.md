---
sha: 4740058642713d83deec1576d3e085eb329ac768
status: accepted
tdd: true
phase: P2
---

# TODO-M24: P2 批次 1 —— finalized 去重裁剪 + seed 量基线同日校验 + WaitUntil 分段待机（TDD）

> 对应 PLAN：`PLAN.md` § M24（v0.23，2027-01-01）
> 依据：P2 backlog 批次 1（data-main 2027-01-01 派单；用户 2027-01-01 12:35 CST 指示「主动领取并完成未领取任务；最小修复，不做大重构」）。
> 源码复核（2027-01-01，读码）：
> - P2 #7 `src/publisher.rs:71,254-269`：`ActivePublisher.finalized: HashSet<(String, u32, i64)>` 只插入不删除（key = `(canonical, period, bar_start_ms)`；每标的每日 finalized 1m bar ≈ 14.5k 条/天累积）。
> - P2 #9 `src/pipeline.rs:265-292`：`seed_at` 对 `db.latest_quote(symbol)` 无脑 `self.volumes.restore(symbol, day, volume)`（day=今日 CN 零点）；最新 quote 可能来自前一交易日（如昨日停牌 volume=0）→ 今日首样本 cumulative=500 时 `peek_delta` 返回 500 而非 0（与 kline 首样本口径不一致）。
> - P2 #11 `src/main.rs:270-280`：`LoopAction::WaitUntil(next)` 一次 `sleep(wait)` 睡到下一交易窗口（跨周末可 3 天），期间不回 loop 顶部重查 `config_mtime` 热更新（holidays/poll_interval_secs/metrics_path 等改配置不生效直到下一交易时段）。
> 执行者：`test@stock_a_spider`（red）→ `todo@stock_a_spider`（green）→ `test@stock_a_spider`（verify）；plan 复核/验收，data-main 批准 commit。**不 push / 不部署 / 不 ssh / 不 ops**。
> 开发理论：Linus 完整版（`/Users/jasxu/.orca/bots/broker-main-2/memory/linus-perspective.md`）+ 马列毛方法论（`memory/dev-theory.md`：实事求是、抓主要矛盾、实践检验、用数字说话）。
> 编辑**只用 Edit/apply_patch/可审查 git apply 补丁**（根 CLAUDE.md §6.15）；禁止脚本式改写；提交前查 `git diff`；检查/测试命令保留真实退出码。
> 构建规则：共享 `CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target`；抢全局 `build.lock`（见 §4 回归命令）；df≥15Gi；同一时间只允许 1 个重编译。

## 0. 契约（钉死，red tests 按此写）

### 契约 1 — P2 #7 `publisher.rs` finalized 去重集合按 CN 自然日裁剪

- **现状**：`ActivePublisher.finalized` 只在 `publish_bar` 成功写入 finalized 帧后插入，从不删除 → 进程长跑内存只增（≈14.5k 条/天）。
- **修法（最小、无新 API）**：
  1. `src/publisher.rs` 新增私有 helper（如 `fn prune_finalized(finalized: &mut HashSet<(String, u32, i64)>, now_ms: i64)`）：
     保留 `bar_start_ms >= cn_day_start(now_ms) - DAY_MS` 的条目（`cn_day_start` 用 `crate::kline::cn_day_start`；`DAY_MS = 86_400_000`；即保留 **当前 CN 自然日 + 前 1 个 CN 自然日**），删除更早的 key。
  2. `publish_bar(..., finalized, ts_recv_ms)` 中：当 `finalized == true` 时，在既有 dedup `contains` 检查**之前**用 `ts_recv_ms` 作为 `now_ms` 调 `prune_finalized`；随后保持既有语义——`contains` 命中则返回 `PublishResult::default()`（去重）；`outcome.written && finalized` 才 `insert(key)`。
  3. `finalized == false` 路径不改（仍沿用既有 `contains` 检查）；key 结构 `(String, u32, i64)`、帧格式、SHM 语义、`PublishResult`、所有 pub 签名均不变。
- **可观测验收**（非 PG，`tests/publisher_finalized_prune.rs`；只看 `PublishResult.written`，无需访问私有字段）：
  - A 窗口内去重不变：同一「今天」finalized bar 连续 publish 两次 → `written==true`、然后 `written==false`；前一 CN 自然日（D-1）finalized bar 连续两次 → 同样去重。
  - B 旧 key 被裁剪（保留当前 + 1 天）：
    1. `t_old` = 今天 CN 日 - 3 天的 15:00（CN）；以 `ts_recv_ms = t_old` publish 一条 D-3 finalized bar（bar.ts = D-3 14:30 的 1m bar，或 D-3 的 D1 bar）→ `written==true`；同 `ts_recv_ms` 再 publish → `written==false`（当时窗口内去重成立）。
    2. 以 `ts_recv_ms = now`（今天 CN 日 09:30）publish 一条今天 finalized bar（触发 prune）→ `written==true`；再 publish 今天 bar → `written==false`；publish 一条 D-1 finalized bar → `written==true`，再 publish → `written==false`（D-1 保留）。
    3. 回到 `ts_recv_ms = now` 再 publish 第 1 步那条 D-3 finalized bar → **`written==true`**（旧 key 已被裁剪；未裁剪时为 `false` → red）。
    4. 再次 publish 今天 bar → 仍 `written==false`（当前日保留）。
  - 测试构造：`Publisher::new(&config)`（`shm.enabled=true`，tmp root，watchlist `560010`，periods 含 `1m`/`1d` + `shm.slot_count=16`/`slot_size=2048`，参考 `tests/shm_publish_integration.rs` / `tests/price_guard.rs`）；`Kline` 用 `Period::M1 as i32` / `Period::D1 as i32`；symbol 用 `stock_a_spider::symbol::symbol(Market::A, "560010")`。
- **已知限制（收口注记）**：裁剪窗口外的 finalized bar（D-3 及更早）**不支持重放去重**——内存集合只保留当前 + 前 1 个 CN 自然日，旧 key 被 prune 后同一 bar 再以 `finalized=true` 发布会被再次写出；生产只发近实时 bar（`finalize_day` 只重试当日、W1/Month1 finalized 由 rollover 单次发出），该边界可接受。

### 契约 2 — P2 #9 `pipeline.rs` seed 仅在同 CN 自然日才恢复 tick 量基线

- **现状**：`seed_at(now)` 对每个 symbol：`day = cn_day_start(now)`，`db.latest_quote(symbol)`（`quotes` 表每标的最新一行）若存在就 `volumes.restore(symbol, day, quote.volume)`；但该 quote 的 `ts` 可能是前一交易日（昨日停牌/昨日收盘后重启）→ 旧日累计量被当成今日基线。
- **修法（最小）**：仅当最新 quote 的 `ts` 与 `now` 属于同一 CN 自然日时才 restore：
  `quote_day_matches(now, quote_ts)`（既有函数：`cn_day_start(now) == cn_day_start(quote_ts)`）为真 → `self.volumes.restore(symbol, day, volume)`；否则**跳过 restore**（不插入 baseline → 今日首个样本 `peek_delta` 走 `None` 分支返回 `0.0`，与 kline 首样本口径一致）。
  - `quote.volume` 仍 `expect("quote volume present")`（DB 列 NOT NULL）；`quote.ts` 缺失也跳过 restore（不 panic）。
  - `serials.restore`（`max_serial` 按今日 `day` 窗口查询）不改；`load_current_klines`/aggregator seed 不改；非交易时段 stale 跳过逻辑不改。
- **可观测验收**（PG，`tests/pipeline_seed_volume.rs`；`#[ignore = "requires PostgreSQL"]`，用 `support::TestDb` 隔离 schema）：
  - 常量：`T0 = 1_787_880_600_000`（2026-08-28 09:30 +08:00）；`DAY_START = T0 - 34_200_000`；`PREV_DAY_START = DAY_START - 86_400_000`；`PREV_QUOTE_TS = PREV_DAY_START + 36_000_000`（前一日 10:00 +08:00）。periods `["1m"]`，watchlist `560010`。
  - **A 前日停牌 volume=0 → 今日首样本 delta=0**：
    1. TestDb 上建 pipeline#1（SequenceSource `[(PREV_QUOTE_TS, price=3.20, volume=0.0)]`）；`seed_at(PREV_QUOTE_TS)` → `run_cycle(PREV_QUOTE_TS)`（写入前日 quotes 行 volume=0 与 ticks 行）；`drop(pipeline#1)`。
    2. 新建 pipeline#2（同一 `db.clone()`；SequenceSource `[(T0, price=3.30, volume=500.0)]`）；`seed_at(T0)` → `run_cycle(T0)`。
    3. 断言今日 tick 行 `SELECT volume FROM ticks WHERE ts = $1`（`T0`）== `0.0`。red：当前实现 restore 0.0 后 `peek_delta` 返回 `500.0` → 失败。
  - **B 同日重启 → 基线恢复仍生效（delta = 500 - prev）**：
    1. 新 TestDb 建 pipeline#1（SequenceSource `[(T0, price=3.20, volume=100.0)]`）；`seed_at(T0)` → `run_cycle(T0)`；`drop(pipeline#1)`。
    2. 新建 pipeline#2（SequenceSource `[(T0 + 60_000, price=3.30, volume=500.0)]`）；`seed_at(T0 + 60_000)`（同一 CN 自然日）→ `run_cycle(T0 + 60_000)`。
    3. 断言该 tick `volume == 400.0`（500-100），且 serial 续接（== 2，既有语义回归）。
  - 说明：pipeline#1 跑完不必清库（同 schema 复用即测「重启后 seed 读 DB 最新 quote」）；释放 pipeline#1 用 `drop(pipeline)`（`Pipeline` 持有 `Db` clone，与 `TestDb::db` 共享 pool 无碍）。

### 契约 3 — P2 #11 `main.rs` WaitUntil 分段休眠 + 待机期间热更新

- **现状**：`LoopAction::WaitUntil(next)` 一次睡到 `next`（跨周末 3 天）；配置热更新只在 `loop` 顶部（`config_mtime` 比较 + `reload_from_path`），长待机期间 `config.toml` 修改（holidays / poll_interval_secs / metrics_path 等）直到下一交易时段才生效。
- **修法**：
  1. `src/scheduler.rs` 新增公开（lib 可测）：
     - `pub const IDLE_WAIT_SEGMENT: std::time::Duration = std::time::Duration::from_secs(30);`
     - `pub fn idle_wait_duration(next: NaiveDateTime, now: NaiveDateTime) -> std::time::Duration`：
       `(next - now).to_std()` 为 `Ok(wait)` 且 `!wait.is_zero()` → 返回 `wait.min(IDLE_WAIT_SEGMENT)`；`Err(_)` 或 `wait.is_zero()`（`next <= now`，时钟回拨/已到期）→ 返回 `IDLE_WAIT_SEGMENT`（保持既有 30s 退避，不忙等；验收 A3 断言 `next == now` 返回 `IDLE_WAIT_SEGMENT`）。
     - 注意 `scheduler.rs` 顶部已 `use chrono::Duration`；std 的 Duration 需显式写 `std::time::Duration`（或用别名）。
  2. `src/main.rs` `LoopAction::WaitUntil(next)` 分支：`let wait = idle_wait_duration(next, now);` 仅 `tokio::time::sleep(wait).await`（≤ 30s 一段），不再睡整个 `next - now`。随后循环自然回到 `loop` 顶部 → 下一轮立即执行既有 `config_mtime` 热更新检查（`reload_from_path` 成功则 `apply_runtime_config` + info 日志）并重新 `session.next_action(cn_now(), ...)`（仍在待机 → 下一段；到达交易窗口 → `RunCycle` / `Close`）。
  3. 日志降噪：`loop` 外新增 `let mut idle_logged_next: Option<NaiveDateTime> = None;`（`NaiveDateTime` 从 chrono 引入）；`WaitUntil` 分支仅当 `idle_logged_next != Some(next)` 时记一次 info「非交易时段，待机」，字段沿用 `next_trading_start = %next`、`wait_secs = (next - now).to_std().unwrap_or_default().as_secs()`（总剩余秒数）并加 `segment_secs = IDLE_WAIT_SEGMENT.as_secs()`，然后 `idle_logged_next = Some(next)`；避免周末每 30s 刷一行日志。
  4. **其余行为不变**：`RunCycle` / `Close` 分支、`session` 状态、`poll_interval`、close 超时、`stale` 计数、`metrics` 写入逻辑均不改；`next_action` / `next_trading_start` 语义不改。
- **可观测验收**（非 PG，`tests/idle_wait_config.rs`，用 `stock_a_spider::scheduler::{IDLE_WAIT_SEGMENT, idle_wait_duration, next_trading_start, TradingSession, LoopAction, cn_now}` 等公开 API）：
  - **A1 有界分段**：`now = 2026-08-28 15:00:01`（周五，CN naive），`hours = TradingHours::default()`，`holidays = []`；`next = next_trading_start(now, &hours, &holidays)`（= 周一 2026-08-31 09:30，总等待 > 3 天）；断言 `idle_wait_duration(next, now) == IDLE_WAIT_SEGMENT`，`IDLE_WAIT_SEGMENT <= Duration::from_secs(60)`，且 `IDLE_WAIT_SEGMENT < total_wait`（总等待 `next - now`）。
  - **A2 模拟待机循环 + 配置热更新在段内（≤ 30s）被重查**：
    - 临时目录写 `config.toml`（合法最小配置：`watchlist = [{ market = "A", code = "560010" }]`、`poll_interval_secs = 1`、`holidays = []`、`periods = ["1m"]`、`[psql] dsn = "postgres://u:p@localhost/db_a"`、`[shm] enabled = false` 等，参考 `tests/config_reload.rs::base_toml`；`Config::load_from_path(path)` 加载）；`let mut session = TradingSession::default();`
    - 模拟主循环：`while now < next { let step = idle_wait_duration(next, now); assert!(step <= IDLE_WAIT_SEGMENT && !step.is_zero()); now += chrono::Duration::from_std(step).unwrap(); steps += 1; /* 模拟 loop 顶部：若 mtime 变化则 reload + 重算 next_action */ ... }`；**第一个时间步**结束后（`steps == 1`）改写 `config.toml`（`poll_interval_secs = 7` 和/或 `holidays = ["2026-08-31"]` 使周一休市），按主循环同样方式调用 `config.reload_from_path(path)`（mtime 检测本身已有 `tests/config_reload.rs` 覆盖）；断言在 ≤ 1 个段（≤ 30s 模拟时钟）内新配置生效：`config.poll_interval_secs == 7`，且（若加 holidays）重算的下一交易起点变为周二 09:30（`next_trading_start` 跳过周一）。
    - 断言整个模拟循环不是「一次睡 3 天」：`steps >= 2`；每段 `step <= IDLE_WAIT_SEGMENT`；步数上界 `steps <= total_wait.as_secs() / IDLE_WAIT_SEGMENT.as_secs() + 2`；模拟时钟最终到达 `next`（误差 ≤ 1 段）。
  - **A3 时钟回拨/已过期**：`idle_wait_duration(next, next)` 与 `next < now` → `IDLE_WAIT_SEGMENT`（非零，不忙等）。

### 明确不做（不碰）

- **不修** P2 #8 / #10 / #12 / #13 / #14（保持登记，不实现、不加 TODO 项）。
- 不改 `src/kline.rs`、`src/db.rs`、`src/config.rs`、`Cargo.toml`、`Cargo.lock`、`config.toml.example`、`migrations/**`、`python/**`、`scripts/**`、`deploy/**`、`docs/**`（尤其 `docs/evidence/*` 既有行、`docs/milestones/**` 既有 handoff、`docs/agent-questions.md`）、`README.md`、`docs/index.md`、`docs/truth-inventory-20261231.md`。
- 不做大重构（不抽公共 `valid_price` helper、不改 `VolumeTracker`/`SerialCounter` 数据结构、不改 `LoopAction` 枚举、不引新依赖）。
- 不 push / 不部署 / 不 ssh / 不 ops / 不联网 / 不碰其它仓。

## 1. 影响文件

- **影响文件**:
  - `src/publisher.rs`（契约 1：finalized 裁剪）
  - `src/pipeline.rs`（契约 2：seed 量基线同日校验）
  - `src/scheduler.rs`（契约 3：IDLE_WAIT_SEGMENT + idle_wait_duration）
  - `src/main.rs`（契约 3：WaitUntil 分段休眠 + 日志降噪）
  - `tests/publisher_finalized_prune.rs`（新，非 PG；test 写）
  - `tests/pipeline_seed_volume.rs`（新，PG ignored；test 写）
  - `tests/idle_wait_config.rs`（新，非 PG；test 写）
  - `TODO-M24.md`
  - `PLAN.md`
  - `docs/evidence/M24.jsonl`（evidence_run 机器写入）
  - `docs/milestones/M24/handoff.md`（workflow 机器生成）

> 除上述文件外不改任何文件（其它 `src/**`/`tests/**`/配置/文档/既有 evidence/handoff 不动）。

## 2. 任务

- [ ] **T1（test，red）**：按 §0 契约新增 3 个测试文件（**只写测试，不改生产源码**）：
  - `tests/publisher_finalized_prune.rs`：契约 1 场景 A/B（非 PG，直接可跑）；
  - `tests/idle_wait_config.rs`：契约 3 A1/A2/A3（非 PG；引用 `scheduler::{IDLE_WAIT_SEGMENT, idle_wait_duration}` → red 阶段编译失败（预期 red））；
  - `tests/pipeline_seed_volume.rs`：契约 2 A/B（PG；`#[ignore = "requires PostgreSQL"]`；`mod support; use support::TestDb;`）。
  - red 证据：`evidence_run` 记录三个测试的失败（非 PG 两个必失败：publisher 断言红 / idle_wait 编译红；PG 用例 `--ignored` 必失败），写 `docs/milestones/M24/handoff.md`，alert plan。
- [ ] **T2（todo，green）**：按 §0 契约最小实现 `src/publisher.rs` / `src/pipeline.rs` / `src/scheduler.rs` / `src/main.rs`；**不得改测试文件（冻结 hash）**；使 T1 三文件全绿 + scoped 回归 exit 0 + PG 用例绿；`evidence_run` green；`milestone_complete`。
- [ ] **T3（test，verify）**：复跑 T1 三文件（含 PG `--ignored`）+ 原样回归命令（§4 回归命令）；核对冻结测试 sha 未变；报告 plan。

## 3. 验收标准

- [x] `tests/publisher_finalized_prune.rs` 通过：窗口内（当前日 + D-1）finalized 去重不变；D-3 旧 key 被裁剪（触发 prune 后重发 `written==true`）；当前日/前一日 key 保留。
- [x] `tests/pipeline_seed_volume.rs`（PG `--ignored`）通过：前日停牌 volume=0 → 今日首样本 tick volume=0.0；同日重启 prev volume=100 → tick volume=400.0 且 serial 续接 ==2。
- [x] `tests/idle_wait_config.rs` 通过：`IDLE_WAIT_SEGMENT == 30s` 有界，`idle_wait_duration` 周末长等待返回 30s、时钟回拨/过期回退 30s；模拟待机循环每段 ≤30s、段内 reload 生效（`poll_interval_secs==7`/holiday 跳过周一）、非一次睡 3 天、步数有界。
- [x] 回归命令（§4）exit 0：`cargo fmt -p stock_a_spider -- --check` + `cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` + `cargo test -p stock_a_spider --locked --all-targets` + PG `pipeline_seed_volume`；既有测试全绿。
- [x] 仅影响文件改动（`git diff --stat` 核对）；未改 `src/kline.rs`/`db.rs`/`config.rs`/`Cargo.*`/配置/迁移/其它仓；未修 P2 #8/#10/#12/#13/#14；未改冻结 handoff 与既有 evidence 行；编辑来源合规（§6.15，Edit/apply_patch）；不 push。

## 4. 测试计划

- **测试命令**: `cargo test -p stock_a_spider --locked --test publisher_finalized_prune --test idle_wait_config`
- PG 测试命令（需 `TEST_DATABASE_URL`；red/green/verify）: `TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_seed_volume -- --ignored --test-threads=1`
- **回归命令**: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; export CARGO_NET_OFFLINE=true; touch src/lib.rs; cargo fmt -p stock_a_spider -- --check && cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings && cargo test -p stock_a_spider --locked --all-targets && TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_seed_volume -- --ignored --test-threads=1`
- 回归命令 scoped 说明：`-p stock_a_spider`（绝不用 `--all`/`--workspace`）；含 build.lock / df≥15Gi / 共享 `CARGO_TARGET_DIR` / 指纹污染缓解 `touch src/lib.rs`；`lane_merge` 在合并后、提交前原样运行（下方 code block 为可读副本，与上方单行逐字符相同）。

```sh
LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; export CARGO_NET_OFFLINE=true; touch src/lib.rs; cargo fmt -p stock_a_spider -- --check && cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings && cargo test -p stock_a_spider --locked --all-targets && TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_seed_volume -- --ignored --test-threads=1
```

> 说明：`touch src/lib.rs` 只改 mtime 不改内容（共享 `CARGO_TARGET_DIR` 跨 lane rlib 指纹污染缓解；data-main msg-20270101-881504-foew / proxy 硬规则）；提交前 `git status` 应无内容 diff。红/green/verify 单独跑测试命令时同样须抢 build.lock + df≥15Gi + 共享 `CARGO_TARGET_DIR` + `touch src/lib.rs`（可用与回归命令相同的锁/检查前缀）。

## 5. 证据要求

```text
evidence_run(repo="stock_a_spider", milestone="M24", command="cargo test -p stock_a_spider --locked --test publisher_finalized_prune --test idle_wait_config")   # red 必失败；green/verify 必过
evidence_run(repo="stock_a_spider", milestone="M24", command="TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_seed_volume -- --ignored --test-threads=1")   # red 必失败；green/verify 必过
evidence_run(repo="stock_a_spider", milestone="M24", command="<§4 回归命令>")
```

> red/green/verify 的 cargo 测试命令实际执行时须带 §4 的 build.lock + df≥15Gi + `CARGO_TARGET_DIR` + `touch src/lib.rs` 前缀（evidence 记录真实 rc；red 预期 exit≠0，green/verify exit=0）。

## 6. 兼容性与回滚

- **行为变化（仅边界/资源）**：
  - 契约 1：finalized 去重集合只保留当前 + 前 1 个 CN 自然日（内存有界）；窗口内去重语义不变；窗口外（>1 天前）的 finalized bar 不再保证只发一次（生产 finalize_day 只重试当日，W1/Month1 finalized 由 rollover 单次发出，不受影响）。
  - 契约 2：重启 seed 仅在最新 quote 与当前同 CN 自然日时恢复 tick 量基线；跨日重启后今日首样本 tick 增量 = 0（修正原误报旧日累计量），同日重启语义不变。
  - 契约 3：非交易时段待机按 ≤30s 一段循环（每段回到 loop 顶部重查 config mtime / 重算 next_action）；config.toml 修改在长待机期间 ≤30s 内生效；日志每个待机目标只记一次；交易时段/收盘/轮询行为不变。
  - **既有输出不变**：帧格式/SHM/PG 表结构/写入行内容（除契约 2 修正的今日首 tick 量）/config 结构/CLI/部署物均不变；无新依赖。
- 回滚：revert 本 M 提交（`src/publisher.rs`/`src/pipeline.rs`/`src/scheduler.rs`/`src/main.rs` + 3 个新测试文件）；无 schema/配置/迁移变更，无需数据回滚。
- 不部署/不 ssh/不 push；本变更不涉及线上运行态（部署由 main/ops 决定）。

## 7. 提交与交付

- lane 内 `commit_request(repo="stock_a_spider", message="fix(M24): P2 批次 1 — finalized 去重按 CN 日裁剪 + seed 量基线同日校验 + WaitUntil 分段待机热更新（TDD；evidence）", files=[...])` → data-main 批准 → `commit`（不 push）→ main `lane_merge`（local；回归命令见 §4）。
- 合并后 closeout（plan，docs-only 另提）：PLAN M24 行/节标已验收/已提交/已合并 + 代码基线更新为本 M merge SHA；`TODO-M24.md` 增合并记录；README 顶部块若需同步由 main 用 Edit。
- 报 main：approval id、commit SHA、files/diffstat、evidence 真实 rc、Linus【品味评分】🟢/🟡/🔴 + 致命问题 + 改进方向、影响核查（延迟/行为变化、既有输出不变及理由）。

## 验收记录

（待验收后由 workflow 写入）

- 2027-01-01T05:17:05.668Z **通过** by plan — head 47400586 (dirty)
  - 依据: LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; export CARGO_NET_OFFLINE=true; touch src/lib.rs; cargo fmt -p stock_a_spider -- --check && cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings && cargo test -p stock_a_spider --locked --all-targets && TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_seed_volume -- --ignored --test-threads=1 (exit 0)
  - 说明: plan 验收通过（Linus 品味评分 🟢 好品味）。三契约最小实现、无 pub 签名改动/无新依赖/无特例堆叠：① publisher.rs 私有 prune_finalized 在 finalized==true 时于 contains 去重前按 ts_recv_ms 裁剪（保留 cn_day_start(now)-DAY_MS 起的当前 + 前 1 CN 日），窗口内去重不变、finalized==false 路径未改；② pipeline.rs seed_at 用既有 quote_day_matches 单点守卫，仅同 CN 自然日才 volumes.restore（跨日/缺失跳过 → 今日首样本 delta=0），serial/klines 不动；③ scheduler.rs 纯函数 IDLE_WAIT_SEGMENT=30s + idle_wait_duration（含 next<=now 回退 30s 守卫，与验收 A3 一致；TODO §0 字面措辞收口时同步），main.rs WaitUntil 只睡一段回 loop 顶部自然重查 config mtime/重算 next_action，日志同 next 只记一次。致命问题：无。改进方向：收口时在 TODO 注明「不支持 D-3 及更早 finalized 重放去重」并同步契约 3 措辞与 phase 笔误（P3→P2）。证据：red E1–E3 exit=101 → green E4–E6 exit=0 → verify E7 非 PG 5 passed / E8 PG 2 passed / E9 完整 scoped 回归链 exit=0（fmt+clippy -D warnings+all-targets+PG）；冻结 sha idle f74df0c7 / pipeline 1a67bf8d / publisher 84e06400 跑前跑后一致；scope 仅 TODO-M24 + src/{publisher,pipeline,scheduler,main}.rs（+3 新测试/evidence/handoff）；不 push/不部署/不 ssh。

## 合并记录

- 2027-01-01 main `lane_merge local`（回归命令按 §4 单行 `回归命令`，scoped `-p stock_a_spider`：build.lock + df≥15Gi + 共享 `CARGO_TARGET_DIR` + `touch src/lib.rs` 指纹污染缓解；`cargo fmt -p stock_a_spider -- --check` + `cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` + `cargo test -p stock_a_spider --locked --all-targets` + PG `pipeline_seed_volume --ignored`；exit 0）：lane `stock_a_spider-M24-79913a` merge commit **`65f72f4327a49626db2a4ca728efa07fd77ff8f6`**（parents `47400586` + `6986ae34`；lane released；canonical clean；不 push）。
- lane commits：`88e10a9de367af51b8fd48477df576ed9c30df29`（10 files / 711 insertions / 17 deletions；approval `ap-mycjl3mu-ef38d3`；data-main 审 diff 批准）+ `6986ae348658a8cb7962d3faff9712e890ba47ec`（docs-only gate 修复：TODO 测试/回归命令改单行内联反引号格式 + 3 处收口注记；approval `ap-mycjqgkv-a09578`；data-main 批准）。
- 收口注记确认（已写入 commit `6986ae34` 并随 merge 入 canonical）：① 契约 1 已知限制——D-3 及更早 finalized bar 重放去重不支持（窗口外 key 被 prune 后重发会再次写出；生产只发近实时 bar 可接受）；② 契约 3 措辞——`(next - now).to_std()` 为 `Ok(wait)` 且 `!wait.is_zero()` → `min(wait, 30s)`；`Err(_)` 或 `wait.is_zero()`（`next <= now`）→ `IDLE_WAIT_SEGMENT`；③ frontmatter `phase: P2`。
- merge 回归证据：由 main `lane_merge local` 在合并树执行 §4 `回归命令` 并通过（`.workflow/runtime/events.jsonl` 记录 `lane_merge` ok，sha `65f72f43`；merge 流程未追加 M24.jsonl 条目）；本 closeout 为 docs-only，补 E10 只读 docs 自检（`git diff --check` + grep 核对，exit 0；遵循 17:05 Proxy shared-build 新规本收口不跑 cargo；后续 lane 回归按 touch 源 + 断言 `Compiling <pkg>`，禁 `cargo clean -p`）。
- closeout（plan，docs-only）：`PLAN.md` v0.24（M24 行/§/§6/§7 + 代码基线 `65f72f43`）+ 本合并记录；`README.md` 顶部块与 `docs/index.md`/`docs/truth-inventory-20261231.md` 若需同步由 main 用 Edit（本轮未改）。

