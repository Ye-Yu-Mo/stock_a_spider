---
sha: a6cdd8e7946e43f319d820c6a904ad4e3816ee6f
status: accepted
tdd: true
phase: P2
---

# TODO-M26: 重启/跨分钟·跨日边界后旧 bar 补发 `finalized=true`（启动 seed 恢复未收口 bar；TDD；P2）

> 对应 PLAN：`PLAN.md` § M26（v0.26，2027-01-01）
> 来源：broker-main 定时审核 draw `20270101T125525Z-8ca548` **FAIL-2**（Proxy 21:0x CST handoff `msg_7d04adb4f5d2`；item 543 FAIL-2）。
> 性质：**docs-only 立项**（不写实现代码、不跑 cargo、不部署/不 ssh；**不影响已发结论、不阻 01-04 GO**）；实现走下一 TDD lane（test red → todo green → test verify → plan 验收 → data-main 批准 commit）。
> 执行者：`plan@stock_a_spider`（本立项）→ `test@stock_a_spider`（red/verify）→ `todo@stock_a_spider`（green）；`commit_request` 报 main@data（data-main）批准后 commit；**不 push（由 main push）**。
> 开发理论：Linus 工程规范（三问/好品味/零破坏）+ 马列毛方法论（实事求是、以代码与 git 事实为准、反对本本主义）。
> 编辑**只用 Edit/Write/apply_patch/可审查 git apply 补丁**（根 CLAUDE.md §6.15）；禁止脚本式改写；提交前查 `git diff`；检查/测试命令保留真实退出码。
> 构建规则：共享 `CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target`；抢全局 `build.lock` 目录票队列（见 §4）；df≥15Gi；同一时间只允许 1 个重编译；不 `cargo clean`。

## 背景与事实（FAIL-2）

### 0.1 源码事实（2027-01-01 读码，canonical HEAD `887d8b7`，代码基线 `65f72f43`）

- **`src/db.rs:290-312` `load_current_klines`**：启动 seed 只取各 (symbol, period) 的**最新一行**
  `latest_kline`（`src/db.rs:252-287`，`ORDER BY ts DESC LIMIT 1`），与 `expected = bar_start_for(period, now)`
  （`src/db.rs:302`）比较；**`record.ts != expected` 直接 `continue` 跳过**（`src/db.rs:303-305`）。
  → 只有「当前 bar 窗口」的行会被 seed 进聚合器；上一归期（上一分钟/上一交易日/上一周/上一月）的行全部被丢弃。
- **`src/pipeline.rs:282-310` `seed_at`**：`load_current_klines(&symbols, &self.periods, now)` 后
  仅 `self.aggregator.seed(symbol, period, kline)`（`src/pipeline.rs:303-308`）；对上一归期未收口 bar **无任何处理**。
- **`src/kline.rs:162-198` `feed`**：旧 bar 只在**内存聚合器**里存在且新样本 `bar.ts < bar_start`
  时 rollover finalize（`src/kline.rs:183-190`）；重启后旧 bar 不在内存中 → 永远不会被 `feed` finalize。
- **`src/pipeline.rs:314-326` `finalize_day`**：克隆内存聚合器 → `finalize_day_with_symbols(day_start)`
  （`src/kline.rs:213-245`；只收内存里 `bar.ts ∈ [day_start, day_start+DAY)` 且周期 ≤ D1 的 bar，
  `src/kline.rs:273-281`）→ 发 `finalized=true` 帧（`src/pipeline.rs:318-320`）并 upsert PG（`321-323`）。
  重启后旧归期 bar 不在内存 → 收盘 finalize 也不会收它。
- **`src/scheduler.rs:29,49,67-69`**：`TradingSession.last_finalize_day: Option<NaiveDate>` **仅内存**；
  重启后为 `None`，`next_action`（`src/scheduler.rs:43-58`）仅在「当前交易日 ≥ 下午收盘边界」之后触发
  `finalize_day(当前 day)`；**前一日/前一窗口的未收口 bar 永不补收**。
- **`src/main.rs:111`**：`pipeline.seed().await?` 启动只调用一次；`src/main.rs:236-255` Close 分支
  `run_close_step(close_timeout, pipeline.finalize_day(day_start))` 只对内存聚合器。
- **`src/pipeline.rs:429-473`**：每轮 cycle 把 active bar 以 `finalized=false` 发帧
  （`src/pipeline.rs:448-450`）并随 `persist_cycle`（`src/pipeline.rs:459-464`；`src/db.rs:188-206`
  写 `active_klines`）以**最新值 upsert 到 PG `klines`**；PG 行本身不丢，但没有「已 finalize」标记列（DDL 不改）。
- **`src/publisher.rs:234-274` `publish_bar`**：`finalized=true` 去重集合
  `active.finalized: HashSet<(canonical, period, bar_start_ms)>`（`src/publisher.rs:72,254-273`）
  只在**进程内存**；重启后为空（M24 #7 已对其按 CN 日裁剪，`src/publisher.rs:369-373`）。
- **`docs/a-online-frame-contract.md:130-133`（违约条款）**：
  「bar 帧也是 latest+delta：… **边界/finalize 后发 `finalized=true` 的最终帧**（同 `bar_start_ms` 覆盖语义，消费者按 seq 取最新/覆写）。**quant-core 确认：`finalized=true` 后 producer 不得再发同 bar 帧**；producer 需记录已 finalized 的 `(symbol, period, bar_start_ms)` 集合（内存/seed）以避免 close/restart 后重发。」

### 0.2 缺口结论（FAIL-2）

进程在**跨分钟边界或跨日/跨周/跨月边界**停机（watchdog 重启/崩溃/发布重启）后：

1. 停机前最后一个归期 bar（如 09:30 的 1m bar、昨日 D1、上周 W1）只以 `finalized=false` 写过 PG/SHM；
2. 重启后 `load_current_klines` 只 seed「当前窗口」的行（`src/db.rs:302-305`），旧 bar 被跳过；
3. 旧 bar 不在内存聚合器，`feed` rollover / `finalize_day` / `scheduler` 都不再触及它；
4. 结果：**该 bar 只留 `finalized=false`、永不发 `finalized=true` 帧**；PG 行不丢但值停在停机前最后 active 写入值；
   SHM kind=8 下游（quant-core 等）收不到该 bar 的封口帧（违反契约 `docs/a-online-frame-contract.md:130-133`）。
   若停机跨多日，每个 (symbol, period) 各缺最新一行的封口帧（PG 无缺口行则不补造）。

### 0.3 复现路径（读码 + 可测）

- **跨分钟边界**：pipeline#1 在 `T0=09:30:10` 跑 cycle 写 M1 bar `ts=09:30`（PG active 行 + 仅 `finalized=false` 帧）；
  drop；pipeline#2 在 `now=T0+65_000`（`09:31:05`）`seed_at(now)`：
  `expected=09:31`，`latest_kline.ts=09:30 != expected` → 跳过；下一 quote 从 09:31 起新 bar；
  **09:30 bar 无 `finalized=true` 帧**。
- **跨日边界**：PG 有昨日 D1 行（`ts=昨日 CN 零点`）与昨日最后 M1 行（`ts=昨日 14:59`）；
  次日 `09:25` `seed_at`：`expected D1=今日零点` / `expected M1=09:25` → 两行全跳过；当日收盘 `finalize_day(今日)`
  只收今日内存 bar；**昨日 D1 与 14:59 M1 永无 `finalized=true` 帧**。
- **多日缺失**：停机 D 日 → D+3 日重启：每个 (symbol, period) 最新 PG 行仍是 D 日（缺失日无行）；同样跳过永不封口。

## 0.4 方案取舍

- **推荐 A（本 M 实现）**：启动 `seed_at` 时对「上一归期未 finalize 的 bar」补 finalize——`load` 阶段同时识别
  `record.ts < bar_start_for(period, now)` 的 stale 行（PG `klines` 只读；**不改 DDL/schema**），在 seed 当前 bar 之后
  对 stale bar 发一次 `finalized=true` 帧（值取 PG 现有行；不写 PG、不 seed 聚合器；同进程/同 epoch 幂等）。
  边界与契约协调见 §0 契约 1。
- **备选 B（不推荐，仅对照）**：仅在 `docs/a-online-frame-contract.md` 文档化「重启窗口缺 finalize 帧为已知限制」，
  不改代码。缺点：契约 130-133 明确要求边界/finalize 后发 `finalized=true` 帧，下游按帧封口，文档化不能修复 SHM 流；
  不过若 quant-core 明确接受「重启后由读 PG 兜底」，可由 main 决策改走 B（本 TODO 只记录对照，不实现）。

## 0. 契约（钉死，red tests 按此写）

### 契约 1 — 启动 seed 对上一归期 stale bar 补 `finalized=true`（方案 A）

- **DB（`src/db.rs`，只读查询；不改表结构/DDL）**：
  - 新增 `pub async fn load_seed_klines(&self, symbols: &[Symbol], periods: &[Period], now: i64) -> Result<SeedKlines, sqlx::Error>`
    （或等价的 `load_current_klines` 扩展 + 新 `load_stale_klines`；**保留**既有 `load_current_klines` 语义/签名或兼容别名，
    既有调用/测试不破坏），其中 `pub struct SeedKlines { pub current: Vec<(Symbol, Period, Kline)>, pub stale: Vec<(Symbol, Period, Kline)> }`：
  - 对每个 (symbol, period) 只查一次 `latest_kline(symbol, period)`（`ORDER BY ts DESC LIMIT 1`）：
    - `record.ts == bar_start_for(period, now)` → `current`（现行为）；
    - `record.ts < bar_start_for(period, now)` → `stale`（**上一归期未收口 bar**：bar 窗口在 `now` 前已结束；
      含 M1/M5/M15/M30/M60/D1/W1/Month1 所有配置周期——W1/Month1 也走此规则，镜像「首个新样本 rollover」语义；
      `finalize_day` 排除 W1/Month1 的 M17 语义不变）；
    - `record.ts > bar_start_for(period, now)` → 两个列表都不进（防御：时钟回拨/未来行，不 seed 不发帧）。
  - 每个 (symbol, period) 至多 1 条 stale（最新行）；无任何 INSERT/UPDATE/DELETE。
- **Pipeline（`src/pipeline.rs` `seed_at(now)`，`src/pipeline.rs:282-310`）**：
  1. 先按现行为 `current` → `aggregator.seed(symbol, period, kline)`；
  2. 再遍历 `stale`：**若该 (symbol, period) 已有 `current` bar 被 seed，则跳过该 stale**（rollover guard：
     PG 当前窗口行存在 ⇒ 上一归期 bar 已在创建当前行的同一 feed/同一事务里被 rollover finalize 或已被上一次启动恢复封口，
     见 §0 边界 3/4）；否则 `self.publisher.publish_bar(&symbol, &kline, true, now)`（`ts_recv_ms = now`，注入时钟，确定性测试）；
  3. **不写 PG**（stale 行即真源；恢复只读 PG → 发 SHM 帧；PG 行数/值 0 变化）、**不 seed 聚合器**（bar 已关闭）、
     **不动 `closed_days`**（旧日样本本就被 `pipeline.rs:409` stale 过滤/`feed` 拒收）；
  4. `shm.enabled=false` 时 `publish_bar` 为 no-op（既有行为）；DB 错误与既有 seed 查询一致用 `?` 上抛（启动失败语义不变）；
  5. 不改 `finalize_day`/`publish_bar` 签名、不改 `scheduler`/`main` 流程（`main.rs:111` `pipeline.seed()` 自然获得恢复）。
- **幂等与边界（必须写清并测试；与契约 `docs/a-online-frame-contract.md:130-133` 协调）**：
  1. **同进程/同 epoch 去重**：`publisher.publish_bar(..., true, now)` 复用既有 `active.finalized` 集合
     （`src/publisher.rs:257-273`）；同 bar 再次发布返回 `PublishResult::default()`（`written=false`，无新 SHM 帧）。
     恢复每 (symbol, period) 每次启动至多 1 帧，不重放更深历史。
  2. **跨日重启**：次日开盘前/盘中重启：前一日最新 D1 与最后 M1（按配置周期）在 PG 无当前行可 seed 时
     各补发 1 帧 `finalized=true`（`bar_start_ms` = PG 行 ts；OHLCV = PG 行值；`finalized=true`；`bar_close_ms`
     由 `build_bar` 既有逻辑 `bar_start + period` 计算，不改帧格式）；若 PG 已有今日当前 D1 行（如收盘后重启），
     今日 D1 seed 为 active 并按既有 `finalize_day` 路径封口；此时 `latest_kline` 只返回今日 D1、昨日 D1 不进 stale
     （同契约 1「每 (symbol, period) 只查一次 latest_kline」+ rollover guard；2027-01-02 口径确认 A）。
  3. **盘中重启（跨分钟边界）**：停机在 `T` 分钟、重启在 `T+1` 分钟：
     - PG 无当前分钟行（崩溃早于新分钟首 quote）→ stale = `T` 分钟 bar → 补发 1 帧 `finalized=true`；
       下一 quote 起新 bar。
     - PG 已有当前分钟行（重启晚于新分钟首 quote，说明上一进程已 rollover 写当前行）→ `current` seeded →
       stale（上一分钟）被 rollover guard 跳过（0 恢复帧）。
  4. **盘中重启（同分钟）**：`latest_kline.ts == expected` → `current` seeded；若有更早 stale（上一分钟/前日），
     被 guard 跳过 → 0 恢复帧，行为与现实现一致（既有 `restart_increments_epoch_resets_seq_and_resumes_serial_from_pg` 不回归）。
  5. **多日缺失**：`now` 距最新行多日 → 每 (symbol, period) 只补发最新一行 1 帧（从最后一个 active 日 D），
     不为缺失日造行/造帧；帧数上界 = symbols × periods，与缺口天数无关。
  6. **跨进程重启的重述边界（诚实边界，写入 `docs/a-online-frame-contract.md` §3.2 注记 + 本 TODO/PLAN）**：
     PG `klines` 无 finalized 标记列（本 M 不改 DDL），无法区分「干净收盘已 finalize 后重启」与「崩溃未 finalize」；
     当无当前行 guard 时（典型：次日开盘前重启），启动补发会对最新归期 bar 在**新 epoch** 重述一次 `finalized=true`
     （同 `bar_start_ms`、同值；旧 epoch 帧已随 writer 重启/epoch 递增清环，M16）。因此：
     - **同一进程/同一 epoch**：严格不重发同 bar `finalized=true`（publisher 去重）；
     - **跨 epoch**：每次启动每 (symbol, period) 至多 1 帧重述（不放大、不重放历史）；消费者按 `bar_start_ms` 覆盖语义
       得到一致最终值；有当前行 guard 时跳过。
     该边界为不改 schema 下的最小代价；若未来需严格跨重启去重，应另立 M 讨论持久化 finalized 水位（本 M 不做）。
  7. **不改**：帧格式/SHM 布局/frame schema=1/PG DDL/schema/config 结构/CLI/equity/其它仓；不部署/不 ssh/不 push。

### 契约 2 — 顺带抽 `valid_price` / `cn_day_start` helper（不改变行为）

- **`valid_price`**：`pub fn valid_price(price: Option<f64>) -> bool { price.is_some_and(|p| p.is_finite() && p > 0.0) }`；
  落点建议 `src/kline.rs`（公开，供测试与三处调用）。替换三处重复谓词：
  - `src/kline.rs:166-167`（`feed` 无效价守卫）；
  - `src/pipeline.rs:406-409`（cycle 守卫，去掉局部 `price_valid` 重复表达式）；
  - `src/publisher.rs:416`（`quote.price.filter(|v| v.is_finite() && *v > 0.0)` → `!valid_price(quote.price)`，`LAST_MISSING` 语义不变）。
  替换后 `grep -rn 'is_finite() && price > 0.0\|is_finite() && \*v > 0.0' src/` 应为 **0 命中**。
- **`cn_day_start` / CN 日 helper**：保留 `src/kline.rs:283-293` `cn_day_start(ts)` 为唯一实现并提升 `pub`；
  新增 `pub fn cn_day_start_for_date(day: chrono::NaiveDate) -> i64`（CN 零点 epoch ms）；
  `src/main.rs:17-24 day_start_epoch_ms` 改为调用该 helper（删除 main 本地 `FixedOffset` 重复）。
  `src/scheduler.rs:9,79` 与 `src/source/{mod,tencent}.rs` 的 CN offset 常量重复**仅列为观察项**，本 M 不扩大重构、
  不改 source 解析行为；`pipeline.rs:521-523 quote_day_matches` 语义不变。
- **影响文件**：`src/kline.rs`、`src/pipeline.rs`、`src/publisher.rs`、`src/main.rs`；
  测试 `tests/valid_price_helper.rs`（新，非 PG）+ 既有 `tests/price_guard.rs`、`tests/pipeline_price_validation.rs`、
  `tests/kline_finalize.rs`、`tests/config_reload.rs` 回归全绿。
- **行为零变化**：既有测试全绿；新 helper 边界断言见契约 3。

### 契约 3 — 新 red 测试（test 写；只写 `tests/**`，不改 `src/**`）

- **`tests/startup_finalize_recovery.rs`**（PG；`#[ignore = "requires PostgreSQL"]`；`mod support; use support::TestDb;`；
  参考 `tests/pipeline_seed_volume.rs` / `tests/pipeline_integration.rs` 构造 SequenceSource + `Publisher::new(&config)`
  （`shm.enabled=true`，tmp root，watchlist `560010`，periods 按用例）+ `ShmReader::open(root, Kind::Bar)` + `frame::Bar::decode`）：
  - **A 跨分钟边界重启 → 旧 bar 收到 `finalized=true`**：
    PG 预置/由 pipeline#1 `run_cycle(T0)` 写入 M1 bar `ts=T0`（`T0=09:30:10` 所在分钟）；
    新 pipeline#2 在 `now=T0+65_000`（`09:31:05`）`seed_at(now)`（无当前分钟行）→
    bar ring 解码到 `finalized=true`、`bar_start_ms == T0`、OHLCV == PG 行；`bar_close_ms == T0+60_000`。
    red：当前实现 0 finalized 帧 → 失败。
  - **B 跨日边界重启 → 前一日 bar `finalized=true`**：
    PG 预置昨日 D1（`ts=昨日 CN 零点`，如 3.20/3.25/3.19/3.22，volume/amount）与昨日最后 M1（`ts=昨日 14:59`）；
    新 pipeline `seed_at(次日 09:25)` → 各收到 1 帧 `finalized=true`（D1 + M1），值 == PG 行；不凭空创建今日 bar 行。
    red：0 帧失败。
  - **C PG 行不丢/不重复**：
    seed 前后 `SELECT count(*)` 与逐行 `(ts, open, high, low, close, volume, amount)` 快照完全一致；
    无新 ts 行/无更新值；同一 stale bar 两次不同 Publisher 重启后再查 PG 行数仍一致。
  - **D SHM 帧幂等**：
    1. 同进程：`seed_at` 恢复后再次 `publisher.publish_bar(sym, &stale_kline, true, now)` → `window` 内该 bar
       `finalized=true` 帧数 == 1（第二次 `PublishResult.written == false`）；重复恢复（对同一 pipeline seed 两次或等价）不增帧；
    2. 两次重启（Publisher#1 写 shm root → drop → Publisher#2 同 root 新 epoch 清环）各自 `seed_at`：
       新 epoch 中该 stale bar 恰好 1 帧 `finalized=true`（每 epoch 1 帧，不随重启次数放大）；
    3. rollover guard：PG 同时有 stale（09:30）与 current（09:31）M1 行时，`seed_at(09:31:05)` → 当前 bar active 被 seed，
       09:30 不补发（恢复帧数 == 0，`finalized=true` 帧数 == 0）；
  - **E 当前 D1 seeded 后由 `finalize_day` 封口（不重叠）**（2027-01-02 口径确认 A：与契约 1 单次 `latest_kline` + rollover guard 一致）：
    PG 有今日 D1 行与昨日 D1 行；`seed_at(今日 15:01)` 后今日 D1 被 seed 为 active、恢复帧 0
    （`latest_kline` 只返回今日 D1；昨日 D1 stale 恢复由 B（无 current 行）覆盖）；再调
    `pipeline.finalize_day(今日零点)` → 今日 D1 恰 1 帧 `finalized=true`、同一 bar 无重复帧。
- **`tests/valid_price_helper.rs`**（非 PG）：
  - `valid_price`：`None`/`Some(NaN)`/`Some(f64::INFINITY)`/`Some(f64::NEG_INFINITY)`/`Some(0.0)`/`Some(-0.0)`/`Some(-1.0)` → `false`；
    `Some(1e-9)`/`Some(3.2)` → `true`。
  - `cn_day_start` / `cn_day_start_for_date`：CN 零点 `==` `cn_day_start(零点)`；零点 `-1ms` 属于前一日；零点 `+1ms` 属于当日；
    UTC `16:00:00`（CN 次日 00:00）边界正确；`cn_day_start_for_date(2026-08-28) == 1_787_846_400_000`（既有常量口径核对；2027-01-02 修正原字面 1_787_788_800_000 实为 2026-08-27 08:00 CST，非 CN 零点）。
  - red：新 pub 函数不存在 → 编译失败（预期 red）。
- **既有测试回归**：全 `cargo test -p stock_a_spider --locked --all-targets` 须绿；若某既有测试因新恢复帧（如「分钟边界重启 + SHM enabled」场景）
  断言 written/frames 数失败，**停下报 plan**（不静默改冻结测试或弱化断言）；当前已读码核对：`tests/shm_publish_integration.rs:1398-1490`
  重启用例为**同分钟**（`T0 → T0+1000`，current seeded + guard 跳过）不受影响；`tests/pipeline_seed_volume.rs` 的 `shm.enabled=false`。

## 1. 影响文件

- **影响文件**:
  - `src/db.rs`（契约 1：`load_seed_klines` / stale 查询）
  - `src/pipeline.rs`（契约 1：`seed_at` 恢复 stale finalize + rollover guard；契约 2：`valid_price` 复用）
  - `src/kline.rs`（契约 2：`valid_price`、`cn_day_start` pub、`cn_day_start_for_date`；`feed` 复用）
  - `src/publisher.rs`（契约 2：`valid_price` 复用，`LAST_MISSING` 语义不变）
  - `src/main.rs`（契约 2：`day_start_epoch_ms` 复用 helper）
  - `tests/startup_finalize_recovery.rs`（新，PG ignored；test 写）
  - `tests/valid_price_helper.rs`（新，非 PG；test 写）
  - `docs/a-online-frame-contract.md`（**plan 收口时**补 §3.2「启动补 finalize 边界」注记；todo 不改 docs）
  - `TODO-M26.md`
  - `PLAN.md`
  - `docs/index.md`（立项/closeout 同步）
  - `docs/truth-inventory-20261231.md`（立项/closeout 同步）
  - `docs/evidence/M26.jsonl`（evidence_run 机器写入）
  - `docs/milestones/M26/handoff.md`（workflow 机器生成）

> 除上述文件外不改任何文件（其它 `src/**`/`tests/**`/配置/迁移/DDL/`README.md`/`docs/agent-questions.md`/既有 evidence/handoff 不动）。
> 硬边界：**不改 PG DDL/schema、不改帧格式/SHM 布局/frame schema=1、不改 config 结构/CLI、不碰 equity、不部署/不 ssh/不 push**。

## 2. 任务

- [ ] **T1（test，red）**：按 §0 契约 3 新增 `tests/startup_finalize_recovery.rs`（PG ignored）与 `tests/valid_price_helper.rs`（非 PG）；
  **只写测试，不改生产源码**。red 证据（`evidence_run` M26：非 PG 编译红 / PG `--ignored` 必失败），写 `docs/milestones/M26/handoff.md`，alert plan。
- [ ] **T2（todo，green）**：按 §0 契约 1/2 最小实现 `src/db.rs`、`src/pipeline.rs`、`src/kline.rs`、`src/publisher.rs`、`src/main.rs`；
  **不得改测试文件（冻结 hash）**；使 T1 两文件全绿 + §4 回归命令 exit 0；`evidence_run` green；`milestone_complete`。
- [ ] **T3（test，verify）**：复跑 T1 两文件（含 PG `--ignored`）+ 原样 §4 回归命令；核对冻结测试 sha 未变；报告 plan。
- [ ] **T4（plan，验收 + 收口 docs-only 另提）**：复核 diff/行为边界 → `milestone_accept`；`docs/a-online-frame-contract.md` §3.2 注记 +
  PLAN/TODO/index/truth-inventory closeout（含 README 由 main 同步提示）；后续部署/上线由 main/ops 决定（本 M 不部署）。

## 3. 验收标准

- [x] `tests/startup_finalize_recovery.rs`（PG `--ignored`）通过：A 跨分钟边界重启旧 bar 收到 `finalized=true`（`bar_start_ms`/OHLCV/`bar_close_ms` 正确）；
      B 跨日边界重启前一日 D1 与最后 M1 各收到 `finalized=true`；C PG 行不丢/不重复（count/值快照一致）；D SHM 帧幂等
      （同进程仅 1 帧、两次重启每 epoch 各 1 帧、rollover guard 时 0 恢复帧）；E 当前 D1 由 `finalize_day` 封口恰 1 帧无重复。
- [x] `tests/valid_price_helper.rs` 通过；`valid_price`/`cn_day_start`/`cn_day_start_for_date` 边界断言全过；
      `grep -rn 'is_finite() && price > 0.0\|is_finite() && \*v > 0.0' src/` 0 命中。
- [x] §4 回归命令 exit 0（fmt + clippy `-D warnings` + `--all-targets` test + PG `startup_finalize_recovery --ignored`）；
      共享 `CARGO_TARGET_DIR` + build.lock 目录票队列 + `touch src/lib.rs` + 断言 `Compiling stock_a_spider` + 产物 mtime 更新 + 无 `cargo clean`。
- [x] 仅影响文件改动（`git diff --stat`）；不改 DDL/schema/帧格式/SHM 布局/config 结构/CLI/equity/其它仓；
      边界（rollover guard/多日缺失/跨 epoch 重述）与契约 130-133 协调说明齐全；不部署/不 ssh/不 push；编辑来源合规（§6.15，Edit/apply_patch）。

- **测试命令**（非 PG）：`cargo test -p stock_a_spider --locked --test valid_price_helper`
- **PG 测试命令**（需 `TEST_DATABASE_URL`；red/green/verify）：
  `TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test startup_finalize_recovery -- --ignored --test-threads=1`

## 4. 回归命令

- **回归命令**: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; QDIR=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock.queue; LOG=$(mktemp /tmp/m26-regress.XXXXXX); MARK=$(mktemp /tmp/m26-marker.XXXXXX); TICKET=""; cleanup(){ rc=$?; rm -f "$LOG" "$MARK"; [ -n "$TICKET" ] && rm -rf "$TICKET"; if [ "$(cat "$LOCK/pid" 2>/dev/null)" = "$$" ] || [ "$(head -1 "$LOCK/owner.pid" 2>/dev/null)" = "pid=$$" ]; then rm -f "$LOCK/owner.pid" "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; fi; exit $rc; }; trap cleanup EXIT INT TERM; mkdir -p "$QDIR"; TICKET="$QDIR/$(printf '%020d-%d' "$(date +%s)" "$$")"; mkdir "$TICKET" || { echo TICKET_FAIL; exit 98; }; got=0; waited=0; while [ "$waited" -lt 300 ]; do first=$(ls -1 "$QDIR" 2>/dev/null | sort | head -1); if [ "$first" = "$(basename "$TICKET")" ] && mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; sleep 5; waited=$((waited+5)); done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT_5MIN_REPORT_PROXY; exit 97; }; printf "pid=%s\ncmd=%s\nstarted=%s\neta=%s\n" "$$" "M26 stock_a_spider regression (touch->fmt+clippy+test+PG)" "$(date -u +%FT%TZ)" "3-8min" > "$LOCK/owner.pid"; echo $$ > "$LOCK/pid"; rm -rf "$TICKET"; TICKET=""; df -h /System/Volumes/Data | tail -1; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo DISK_LT_15GI; exit 98; }; export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; perl -e 'alarm shift; exec @ARGV' 120 cargo fmt -p stock_a_spider -- --check || { echo FMT_FAIL; exit 91; }; perl -e 'alarm shift; exec @ARGV' 1800 cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings || exit 92; touch src/lib.rs; touch "$MARK"; perl -e 'alarm shift; exec @ARGV' 2400 cargo test -p stock_a_spider --locked --all-targets > "$LOG" 2>&1; rc=$?; tail -n 120 "$LOG"; [ "$rc" -eq 0 ] || { echo TEST_EXIT=$rc; exit "$rc"; }; grep -q "Compiling stock_a_spider " "$LOG" || { echo NO_COMPILING_STALE_REDO; exit 96; }; find "$CARGO_TARGET_DIR/debug/build/stock_a_spider" -path "*/out/libstock_a_spider-*.rlib" -newer "$MARK" 2>/dev/null | grep -q . || find "$CARGO_TARGET_DIR/debug/deps" -maxdepth 1 -type f -name "libstock_a_spider-*" -newer "$MARK" | grep -q . || { echo ARTIFACT_MTIME_NOT_UPDATED; exit 95; }; perl -e 'alarm shift; exec @ARGV' 1200 env TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test startup_finalize_recovery -- --ignored --test-threads=1 || exit 94; echo REGRESSION_OK`
- 回归命令 scoped 说明：`-p stock_a_spider`（绝不用 `--all`/`--workspace`）；含 build.lock 目录票队列 / df≥15Gi / 共享 `CARGO_TARGET_DIR` / `touch src/lib.rs` + 断言 `Compiling stock_a_spider` + 产物 mtime 更新 / 无 `cargo clean`；`lane_merge` 在合并后、提交前原样运行（下方 code block 为可读副本，与上方单行逐字符相同）。

```sh
LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; QDIR=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock.queue; LOG=$(mktemp /tmp/m26-regress.XXXXXX); MARK=$(mktemp /tmp/m26-marker.XXXXXX); TICKET=""; cleanup(){ rc=$?; rm -f "$LOG" "$MARK"; [ -n "$TICKET" ] && rm -rf "$TICKET"; if [ "$(cat "$LOCK/pid" 2>/dev/null)" = "$$" ] || [ "$(head -1 "$LOCK/owner.pid" 2>/dev/null)" = "pid=$$" ]; then rm -f "$LOCK/owner.pid" "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; fi; exit $rc; }; trap cleanup EXIT INT TERM; mkdir -p "$QDIR"; TICKET="$QDIR/$(printf '%020d-%d' "$(date +%s)" "$$")"; mkdir "$TICKET" || { echo TICKET_FAIL; exit 98; }; got=0; waited=0; while [ "$waited" -lt 300 ]; do first=$(ls -1 "$QDIR" 2>/dev/null | sort | head -1); if [ "$first" = "$(basename "$TICKET")" ] && mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; sleep 5; waited=$((waited+5)); done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT_5MIN_REPORT_PROXY; exit 97; }; printf "pid=%s\ncmd=%s\nstarted=%s\neta=%s\n" "$$" "M26 stock_a_spider regression (touch->fmt+clippy+test+PG)" "$(date -u +%FT%TZ)" "3-8min" > "$LOCK/owner.pid"; echo $$ > "$LOCK/pid"; rm -rf "$TICKET"; TICKET=""; df -h /System/Volumes/Data | tail -1; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo DISK_LT_15GI; exit 98; }; export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; perl -e 'alarm shift; exec @ARGV' 120 cargo fmt -p stock_a_spider -- --check || { echo FMT_FAIL; exit 91; }; perl -e 'alarm shift; exec @ARGV' 1800 cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings || exit 92; touch src/lib.rs; touch "$MARK"; perl -e 'alarm shift; exec @ARGV' 2400 cargo test -p stock_a_spider --locked --all-targets > "$LOG" 2>&1; rc=$?; tail -n 120 "$LOG"; [ "$rc" -eq 0 ] || { echo TEST_EXIT=$rc; exit "$rc"; }; grep -q "Compiling stock_a_spider " "$LOG" || { echo NO_COMPILING_STALE_REDO; exit 96; }; find "$CARGO_TARGET_DIR/debug/build/stock_a_spider" -path "*/out/libstock_a_spider-*.rlib" -newer "$MARK" 2>/dev/null | grep -q . || find "$CARGO_TARGET_DIR/debug/deps" -maxdepth 1 -type f -name "libstock_a_spider-*" -newer "$MARK" | grep -q . || { echo ARTIFACT_MTIME_NOT_UPDATED; exit 95; }; perl -e 'alarm shift; exec @ARGV' 1200 env TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test startup_finalize_recovery -- --ignored --test-threads=1 || exit 94; echo REGRESSION_OK
```

> **本仓 cargo lane 规则（shared-build + build.lock 目录票，2027-01-01 17:05 CST 广播 + 21:05 CST 判死票口径；todo/test 与本仓所有 cargo lane 必须遵守）**：
> 1. **队列票一律 `mkdir` 目录票**：票名 = 20 位零填充 epoch 时间戳 + `-` + pid（`printf '%020d-%d' "$(date +%s)" "$$"`；21:05 口径：新进程用新票，微秒时间戳-pid，**不跨进程复用旧 pid 票名**）；**禁止** `: > TICKET` / `touch` 建 0 字节普通文件票；票放在 `build.lock.queue/` 下。
> 2. **同一票重试**：等待/超时/重试保留同一张票连续重试，不得新建票插队；只有取锁成功或放弃时才删自己的票；仅当队首 `basename == 自己票名` 才能 `mkdir "$LOCK"` 取锁；取锁后写 `owner.pid`（pid/cmd/started/eta）+ `pid`；`trap cleanup EXIT INT TERM` 释放自己的锁（判据 `$LOCK/pid == $$` 或 `owner.pid` 首行 `pid=$$`）并删自己的票。
> 3. **不删他人票/锁；死票判活口径（21:05 CST）**：判活 waiter 必须 `pgrep -fl "<票全名>"` 或查进程 command 含票名，**不能只看票后缀 pid**；清死票仅 proxy/main 确认无进程引用后精确 `rmdir`（本命令等待上限 300s，超时 `LOCK_TIMEOUT_5MIN_REPORT_PROXY` exit 97 报 proxy，不自行清票）。
> 4. **shared-build**：`CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target`、`CARGO_NET_OFFLINE=true`、`df ≥ 15Gi`（否则 exit 98）；**禁 `cargo clean`/`cargo clean -p`**；`touch src/lib.rs` → `cargo test` 必须断言日志含 `Compiling stock_a_spider`（缺失 exit 96 重来）+ 产物 mtime 更新（`debug/build/stock_a_spider/*/out/libstock_a_spider-*.rlib` 或 `debug/deps/libstock_a_spider-*` 任一 `-newer $MARK`，否则 exit 95；cargo 1.101 实测本机 lib 产物落在 `target/debug/build/stock_a_spider/<hash>/out/`，2027-01-02 修正 gate 路径）；单命令超时（fmt 120s / clippy all-targets 1800s / test 2400s / PG test 1200s）。
> 5. 回归命令含 build.lock FIFO 等待；若 `lane_merge` 因锁等待/超时失败（非代码失败），报 plan/main 在锁空闲时重跑，不绕过 build.lock、不删他人锁/票。
> 6. red/green/verify 单独跑测试命令时同样须带本 §4 的 build.lock 目录票 + df≥15Gi + 共享 `CARGO_TARGET_DIR` + `touch src/lib.rs` + 断言 `Compiling stock_a_spider` 前缀（evidence 记录真实 rc；red 预期 exit≠0，green/verify exit=0）。
> 7. 回归命令 scoped `-p stock_a_spider`；PG 用例在 `TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test` 临时 schema 跑 `--ignored --test-threads=1`。

## 5. 证据要求

```text
evidence_run(repo="stock_a_spider", milestone="M26", command="cargo test -p stock_a_spider --locked --test valid_price_helper")   # red 编译失败；green/verify 必过
evidence_run(repo="stock_a_spider", milestone="M26", command="TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test startup_finalize_recovery -- --ignored --test-threads=1")   # red 必失败；green/verify 必过
evidence_run(repo="stock_a_spider", milestone="M26", command="<§4 回归命令>")
```

> red/green/verify 的 cargo 测试命令实际执行时须带 §4 的 build.lock 目录票 + df≥15Gi + `CARGO_TARGET_DIR` + `touch src/lib.rs` + `Compiling` 断言前缀（evidence 记录真实 rc；red 预期 exit≠0，green/verify exit=0）。
> 立项 docs-only 证据（本提交）：只读 grep/断言（TODO/PLAN/index 存在 M26 关键契约字面）+ `git diff --check` + 无代码改动断言（`git diff --name-only -- src tests Cargo.toml Cargo.lock ...` 为空）。

## 6. 兼容性与回滚

- **行为变化（仅启动恢复路径）**：
  - 启动 `seed_at` 对 PG 中每 (symbol, period) 最新 stale 行（`ts < bar_start_for(period, now)`，且无 current 行 guard）补发 1 帧 `finalized=true`
    （值取 PG 行；`ts_recv_ms = now`）；同进程/同 epoch 去重；跨 epoch 每启动至多 1 次重述（见契约 1 边界 6）。
  - PG 写入/表结构/行内容、帧格式/schema=1、SHM 布局、config/CLI、收盘 `finalize_day` 语义、W1/Month1 排除（M17）、
    stale/price 校验（M18）、超时（M19）、东财并发（M20）、finalized 去重裁剪/seed 量基线/WaitUntil 分段待机（M24）**均不变**。
  - `valid_price`/`cn_day_start_for_date` 抽取为等价重构（行为零变化）。
- 回滚：revert 本 M 提交（`src/db.rs`/`pipeline.rs`/`kline.rs`/`publisher.rs`/`main.rs` + 2 个新测试文件 + 文档注记）；无 schema/配置/迁移变更，无需数据回滚；
  重启恢复帧不影响 PG，回滚后旧行为（缺恢复帧）恢复。
- 不部署/不 ssh/不 push；本变更不涉及线上运行态（部署/重启由 main/ops 决定；K 线/权益/DDL 不碰）。

## 7. 提交与交付

- 立项（本次）：plan 写 `PLAN.md` v0.26 + `TODO-M26.md` + `docs/index.md` + `docs/truth-inventory-20261231.md` → `scope_check(M26)` PASS →
  `commit_request(repo="stock_a_spider", message="docs(M26): 启动 seed 补 finalize 上一归期 bar + valid_price/cn_day_start helper 抽取立项（TDD；P2；audit draw 20270101T125525Z-8ca548 FAIL-2）", files=[...])`
  → data-main 批准 → `commit`（不 push；由 main push）。
- 实现 lane：`agent_spawn(todo/test)` 独立 worktree；red→green→verify→`milestone_complete`→plan `milestone_accept`→`todo`/plan `commit_request`→data-main 批准→`commit`→main `lane_merge local`（回归命令原样，exit 0）→plan docs-only closeout。
- closeout：PLAN M26 行/节标已验收/已提交/已合并 + 代码基线更新为本 M merge SHA；`TODO-M26.md` 合并记录 + 边界确认；
  `docs/a-online-frame-contract.md` §3.2 注记；`docs/index.md`/`docs/truth-inventory-20261231.md` 同步；
  `README.md` 顶部块（PLAN v0.25→v0.26、M26）由 main 用 Edit 同步（plan ACL 不可写）。
- 报 main：approval id、commit SHA、files/diffstat、evidence 真实 rc、Linus【品味评分】🟢/🟡/🔴 + 致命问题 + 改进方向、
  影响核查（延迟/行为变化、既有输出不变及理由）。

## 验收记录

- 2027-01-02T12:58:21.399Z **通过** by plan — head a6cdd8e7 (dirty)
  - 依据: LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; QDIR=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock.queue; LOG=$(mktemp /tmp/m26-verify-sfr.XXXXXX); MARK=$(mktemp /tmp/m26-marker.XXXXXX); TICKET=""; cleanup(){ rc=$?; rm -f "$LOG" "$MARK"; [ -n "$TICKET" ] && rm -rf "$TICKET"; if [ "$(cat "$LOCK/pid" 2>/dev/null)" = "$$" ] || [ "$(head -1 "$LOCK/owner.pid" 2>/dev/null)" = "pid=$$" ]; then rm -f "$LOCK/owner.pid" "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; fi; exit $rc; }; trap cleanup EXIT INT TERM; mkdir -p "$QDIR"; TICKET="$QDIR/$(printf '%020d-%d' "$(date +%s)" "$$")"; mkdir "$TICKET" || { echo TICKET_FAIL; exit 98; }; got=0; waited=0; while [ "$waited" -lt 300 ]; do first=$(ls -1 "$QDIR" 2>/dev/null | sort | head -1); if [ "$first" = "$(basename "$TICKET")" ] && mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; sleep 5; waited=$((waited+5)); done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT_5MIN_REPORT_PROXY; exit 97; }; printf "pid=%s\ncmd=%s\nstarted=%s\neta=%s\n" "$$" "M26 verify startup_finalize_recovery PG --ignored (touch->test)" "$(date -u +%FT%TZ)" "2-5min" > "$LOCK/owner.pid"; echo $$ > "$LOCK/pid"; rm -rf "$TICKET"; TICKET=""; df -h /System/Volumes/Data | tail -1; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo DISK_LT_15GI; exit 98; }; export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; touch src/lib.rs; touch "$MARK"; perl -e 'alarm shift; exec @ARGV' 1200 env TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test startup_finalize_recovery -- --ignored --test-threads=1 > "$LOG" 2>&1; rc=$?; tail -n 80 "$LOG"; grep -q "Compiling stock_a_spider " "$LOG" || { echo NO_COMPILING_STALE_REDO; exit 96; }; (find "$CARGO_TARGET_DIR/debug/build/stock_a_spider" -path "*/out/libstock_a_spider-*.rlib" -newer "$MARK" -print -quit 2>/dev/null | grep -q . || find "$CARGO_TARGET_DIR/debug/deps" -maxdepth 1 -type f -name "libstock_a_spider-*" -newer "$MARK" -print -quit 2>/dev/null | grep -q .) || { echo ARTIFACT_MTIME_NOT_UPDATED; exit 95; }; echo TEST_EXIT=$rc; exit "$rc" (exit 0)
  - 说明: 验收：契约 1（load_seed_klines latest-only current/stale + seed_at 恢复补发 finalized=true + rollover guard；只读 PG、不 seed 聚合器不写 PG）+ 契约 2（valid_price pub / cn_day_start pub / cn_day_start_for_date；feed/pipeline/publisher/main 复用；行为零变化）+ 契约 3 两新测试（A–E，口径 A）全绿。E12 §4 回归 exit 0（末尾 REGRESSION_OK，含 fmt/clippy -D warnings/all-targets/PG --ignored 7 passed）；E13 valid_price_helper 4 passed；E14 PG 7 passed；scope_check PASS（7 文件全在影响清单）；Q-stock_a_spider-M26-001 答 A：test 仅给 tests/startup_finalize_recovery.rs:19 加文件级 allow(clippy::too_many_arguments)（sha aa5df866→830741aa），plan handoff_note 接受 drift 并重冻结 handoff，verify #2 只读复核一致。未改 DDL/schema/帧格式/config/CLI/equity；未 push/部署/ssh。Linus 品味 🟢 8.5/10：最小实现、零破坏兼容（load_current_klines 保留）、诚实边界（跨 epoch 重述写入 docs 待收口）；致命问题 0。 注意：最新证据之后工作区又发生了变化，建议重新跑 evidence_run。

## 合并记录

- 2027-01-02：M26 收口（docs-only closeout；实现与证据见上）。
- canonical TODO docs commit：`970dd28d67b225e3e366aba0c665831ddda4c450`（approval `ap-myef4z1k-66da30`；仅 `TODO-M26.md`：口径 A 对齐 + §4 产物 mtime gate 双路径修正 + `cn_day_start_for_date(2026-08-28)=1_787_846_400_000` 常量字面修正）。
- lane commit：`9b41da61324b34aedb5208375f95848a3bba42ce`（approval `ap-myefgph9-08f050`；10 files / 1219 insertions / 41 deletions：`src/{db,kline,main,pipeline,publisher}.rs` + `tests/startup_finalize_recovery.rs` + `tests/valid_price_helper.rs` + `TODO-M26.md` + `docs/evidence/M26.jsonl` + `docs/milestones/M26/handoff.md`）。
- main P12 `lane_merge local` merge：**`f3df3024`**（parents `9b41da6` + `970dd28`；lane `stock_a_spider-M26-6bf8a6` released；回归命令 exit 0；不 push）。
- 证据摘要：E7 非 PG red exit101（E0432）；E8 PG red exit101（5 failed / 2 passed；handoff red=E8）；E10 PG green 7 passed；E11 `--all-targets` green；E12 §4 回归 exit 0（末尾 `REGRESSION_OK`，含 fmt `--check` + clippy `-D warnings --all-targets` + all-targets + PG `--ignored`）；E13 `valid_price_helper` 4 passed；E14 PG `startup_finalize_recovery` 7 passed。
- 收口注记：① 口径 A（2027-01-02 确认）：`latest_kline` 每 `(symbol, period)` 只查一次 + `current` seeded 时 rollover guard 跳过 stale；E 测试按 A（今日 D1 current → 恢复帧 0；`finalize_day` 恰 1 帧无重复；昨日 D1 stale 恢复由 B 覆盖）；② Q-stock_a_spider-M26-001 答 A：test 给 `tests/startup_finalize_recovery.rs:19` 加文件级 `allow(clippy::too_many_arguments)`（sha `aa5df866…`→`830741aa…`，断言/源码/配置未变；`valid_price_helper.rs` sha `cc9c784c…` 不变），plan `handoff_note` 接受 drift 并重冻结 handoff，verify #2 只读复核一致；③ `§4` 产物 mtime gate 修正为 `debug/build/stock_a_spider/*/out/libstock_a_spider-*.rlib` 或 `debug/deps/libstock_a_spider-*` 任一 `-newer $MARK`（cargo 1.101 实测本机 lib 产物落在 `target/debug/build/stock_a_spider/<hash>/out/`）；④ 跨 epoch 重述边界 + current 行 guard + 同 epoch 去重写入 `docs/a-online-frame-contract.md` §3.2（不改 DDL）；⑤ 未改 DDL/schema/帧 schema=1/SHM 布局/config/CLI/equity；未 push/未部署/未 ssh。
- closeout（plan，docs-only）：`PLAN.md` v0.27（M26 行/节/§5/§6/§7 + 代码基线 `f3df3024`）+ 本合并记录 + `docs/a-online-frame-contract.md` §3.2 注记 + `docs/index.md`/`docs/truth-inventory-20261231.md` 同步 + `docs/agent-questions.md` Q-M26-001 关闭记录（P12 代关写入）；`README.md` 顶部块（PLAN v0.26→v0.27、基线 `f3df3024`、M26 已合并）由 main 用 Edit 同步（plan ACL 不可写）；本收口不跑 cargo、不改代码/测试/配置/DDL、不 push/不部署/不 ssh。

