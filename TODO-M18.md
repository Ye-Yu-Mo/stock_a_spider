---
sha: 3af54d4423e886f83b7919b071c31079e7397795
status: accepted
tdd: true
phase: P3
---

# TODO-M18: P1 #3 price≤0 行情按 stale 跳过（pipeline 校验 + aggregator 防御 + LAST_MISSING；TDD）

> 对应 PLAN：`PLAN.md` § M18（v0.19，2027-01-01）
> 依据：audit item 309（data-main 2027-01-01 派单）**P1 #3**。源码复核（2027-01-01，读码）：
> `src/source/mod.rs:125-132`（`parse_f64` 空/`-` → 0.0，停牌语义保留）；`src/pipeline.rs:373-380` 只判 `quote_day_matches`，未校验 price>0；
> 0 价进入 `src/kline.rs::feed/start_bar`（`quote.price.expect`）→ 0 价 bar；`src/publisher.rs:406-408`（`LAST_MISSING` 仅 None/非有限）→ SHM `last_e8=0` 无标记。
> 执行者：test@stock_a_spider（red）→ todo@stock_a_spider（green）→ test@stock_a_spider（verify）；plan 复核/验收，data-main 批准 commit。不 push/不部署/不 ssh。
> 开发理论：Linus 完整版（`/Users/jasxu/.orca/bots/broker-main-2/memory/linus-perspective.md`）+ 马列毛方法论（`memory/dev-theory.md`：实事求是、抓主要矛盾、实践检验）。编辑**只用 Edit/apply_patch/可审查 git apply 补丁**（根 CLAUDE.md §6.15）；禁止脚本式改写；提交前查 `git diff`；检查/测试命令保留真实退出码。

## 0. 契约（钉死，red tests 按此写）

1. **有效的报价价格定义**：`quote.price` 为 `Some(p)` 且 `p.is_finite() && p > 0.0`。缺失（None）、NaN/±inf、`<= 0.0` 均为无效价。
2. **Pipeline 校验边界**（`src/pipeline.rs::run_cycle_until`，persist 阶段，在日期 stale 检查之后/并入同一跳过）：无效价标的按 stale 处理：
   - `stats.stale += 1`（复用既有 `CycleStats.stale` 字段；`CycleStats` 不加新字段；doc 注释改为「本轮因 quote 日期不是当日（东八区自然日）或价格无效（缺失/非有限/≤0）而跳过的标的数」）；
   - **不**发布任何 SHM 帧（quote/tick/bar 都不发）；**不**喂 `KlineAggregator`（不建/不改/不 rollover bar）；**不**推进 serial/volume（`serials`/`volumes` 不 commit）；**不**写 PG（不 `persist_cycle`）；
   - 不影响同轮其它有效标的（正常发帧/写 PG）；`stats.quotes/ticks/klines/frames_*` 不计该标的；`symbols_done`/`symbols_committed` 不推进（与日期 stale 跳过路径一致——核对现有 stale 分支语义并保持一致）。
   - `src/main.rs` 全 stale 日志逻辑（`stats.quotes == 0 && stats.stale > 0`）自然覆盖无效价场景，不改。
3. **Aggregator 防御**（`src/kline.rs::feed`，lib 公开 API 直调也安全）：样本价格缺失/非有限/≤0 → 立即返回空 `Vec`，**不**创建 bar、**不**修改已有 bar（OHLC/volume/amount 不变）、**不**触发 rollover/finalize、**不**改动 `closed_days`；不 panic（替代 `quote.price.expect` 在无效路径上的 panic）。`start_bar` 内部保持有效价断言。
4. **`LAST_MISSING` flags 口径**（`src/publisher.rs::build_quote`）：`frame::payload_flags::LAST_MISSING` 置位条件 = `quote.price` 缺失 / 非有限 / `<= 0.0`（`last_e8` 为 0 时不再无标记）；有效正价不置位（既有行为）。
5. **源解析不改**：`parse_f64(""/"-") == 0.0` 的停牌容错语义保持不变（`src/source/tencent.rs::empty_or_dash_price_parses_as_zero` 等既有测试全绿）；不改 tencent/sina/eastmoney 解析字段。
6. **回归不变**：日期 stale（上一交易日）跳过语义/测试不变；有效价正常建 bar、出帧、落 PG 不变；零价不产生 tick/quote/bar/kline 行。

## 1. 影响文件

- **影响文件**:
  - `src/pipeline.rs`
  - `src/kline.rs`
  - `src/publisher.rs`
  - `tests/price_guard.rs`（新，非 PG：aggregator + publisher）
  - `tests/pipeline_price_validation.rs`（新，PG `#[ignore]`：pipeline 零价跳过）
  - `docs/evidence/M18.jsonl`
  - `docs/milestones/M18/handoff.md`
  - `TODO-M18.md`
  - `PLAN.md`

> 不改 `src/source/**`（`parse_f64`/源解析）、`src/frame.rs`（帧结构）、`src/main.rs`、`src/db.rs`、`Cargo.*`、`migrations/**`、`config.toml.example`；不新增 `CycleStats` 字段；不改其它仓；不部署/不 ssh/不 push。

## 2. 任务

- [ ] **T1（test，red）**：
  - 新增 `tests/price_guard.rs`（非 PG，可独立 `cargo test`）：
    - `KlineAggregator::feed`（`periods=[M1,D1]`）：price=Some(0.0)/Some(-1.0)/Some(NaN)/None → 返回空；`active_bar_count()==0`；随后有效价正常建 bar；
    - 已有有效 09:30 bar（open/high/low/close=10.0）后喂 09:31 price=0 样本 → 返回空、09:30 bar 仍 active 且 OHLC/volume 未变；随后 09:31 有效样本（10.2）→ 正常 rollover：finalized 09:30（close=10.0，volume 只含有效样本），新 active 09:31 为 10.2（非 0）；
    - `Publisher`（临时 `TMPDIR` root，`shm.enabled=true`，watchlist `560010`）：`publish_quote` 传 `price=Some(0.0)` → `ShmReader::open` 读 `latest`；decode `frame::Quote` 断言 `flags & LAST_MISSING != 0` 且 `last_e8 == 0`；传 `price=Some(10.5)` → `LAST_MISSING == 0`；`price=None` → 置位（既有）；（可选）`publish_quote` 有效价 + NaN 价对比；
  - 新增 `tests/pipeline_price_validation.rs`（`#[ignore = "requires PostgreSQL"]`，仿 `tests/pipeline_integration.rs` 用 `mod support; TestDb` + 本地/CI PG）：
    - mock `QuoteSource` 返回 2 只标的：A `560010` 零价（`price=Some(0.0)`）+ B `000001` 有效价；`seed_at` + `run_cycle`：`stats.stale==1`、`stats.quotes==1`、`stats.frames_quote==1`（仅 B）；SHM `latest_by_symbol("SSE:560010")` 为 None（或只有旧值——新 root 即 None）、`"SZ:000001"` 存在；PG `ticks`/`quotes`/`klines` 中 code `560010` 行数 0、`000001` 行数 >0；
    - 全零价周期：`stale==N`、`quotes==0`、`frames_*=0`、无新 PG 行；
    - 零价不污染已有 bar：第 1 轮有效价 10.0（09:30）→ 第 2 轮同标的零价（09:31）→ `stale==1`、active 1m bar 仍为 09:30（未被 roll），PG `klines` 无 0 价/09:31 行；第 3 轮有效价 10.3（09:31）→ 正常收 09:30 bar（close=10.0）；PG 09:30 kline close=10.0；
    - 运行 red 证据（非 PG 文件必失败：aggregator/publisher 当前行为）；PG 文件用 `TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test --locked --test pipeline_price_validation -- --ignored --test-threads=1` 运行（red 亦失败）；记录 handoff。
  - 注：test 阶段只写测试（不写源码）。若 `tests/pipeline_price_validation.rs` 需要复用 `support` 模块（`mod support; use support::TestDb;`），照 `tests/pipeline_integration.rs` 头部写法。
- [ ] **T2（todo，green）**：最小改 `src/pipeline.rs`（无效价 → `stale += 1; continue;` + `CycleStats.stale` 注释）、`src/kline.rs`（`feed` 防御）、`src/publisher.rs`（`LAST_MISSING` 口径）；使 T1 全绿；`cargo fmt`；`evidence_run` green；`milestone_complete`。
- [ ] **T3（test，verify）**：复跑 T1 全部（含 PG `--ignored`）+ 全量回归命令；报告 plan。

## 3. 验收标准

- [x] price=0 / 负数 / NaN / None 样本不建 bar、不改已有 bar、不 rollover、不 panic。
- [x] pipeline 零价标的 `stats.stale+=1`，无 quote/tick/bar 帧、无 PG 行、不推进 serial/volume；同轮有效标的照常；全零价周期 `quotes==0`。
- [x] 零价样本后有效样本正常建/收 bar，数值不含 0 污染。
- [x] `LAST_MISSING` 对 price 缺失/非有限/≤0 置位，有效正价不置位。
- [x] 停牌 `parse_f64` 既有测试全绿；日期 stale 语义不变；`CycleStats` 字段不变；`git diff` 仅影响文件；编辑来源合规（§6.15）。
- [x] 回归命令 exit 0（含 PG 测试本地实跑证据）；`scope_check(M18)` PASS；不 push。

- **测试命令**: `cargo test -p stock_a_spider --locked --test price_guard`
- **回归命令**: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo fmt -p stock_a_spider -- --check && cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings && cargo test -p stock_a_spider --locked --all-targets && TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_price_validation --test pipeline_integration -- --ignored --test-threads=1`

## 4. 证据要求

```text
evidence_run(command="cargo test --locked --test price_guard", milestone="M18")   # red 必失败；green/verify 必过
evidence_run(command="TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_price_validation -- --ignored --test-threads=1", milestone="M18")
evidence_run(command="<回归命令>", milestone="M18")
```

## 5. 兼容性与回滚

- 影响：零价/停牌报价不再发帧/落库/建 bar（此前会污染 bar 与 SHM last=0）；有效数据路径不变；`LAST_MISSING` 语义更准确；停牌股在 SHM 中保持上一有效帧（不覆盖为 0），消费者看到的是旧值而非 0。
- 回滚 = 反向提交 `src/pipeline.rs` + `src/kline.rs` + `src/publisher.rs` + 测试 diff。
- 不部署/不 ssh/不 push；不连生产 PG（仅本地/disposable TEST_DATABASE_URL）。

## 6. 提交与交付

- lane 内 `commit_request(repo="stock_a_spider", message="fix(M18): P1 #3 price≤0 按 stale 跳过（pipeline 校验 + aggregator 防御 + LAST_MISSING 口径）；零价不建/不改 bar、不发帧、不写 PG（TDD；evidence）", files=[...])` → data-main 批准 → `commit` → main `lane_merge`（不 push）。

## 验收记录

- 2026-12-31T19:53:52.635Z **通过** by plan — head 3af54d44 (dirty)
  - 依据: LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo test -p stock_a_spider --locked --lib empty_or_dash_price_parses_as_zero (exit 0)
  - 说明: plan 验收（Linus 完整版 + 马列毛方法论）：【品味评分】🟢 好品味；【致命问题】无；【改进方向】无阻塞（可选：有效价谓词在 pipeline/kline/publisher 三处各写一次，如后续出现第 4 处再收敛到公共函数——非本 M 返工项）。P1 #3 根因：parse_f64 空/`-`→0.0（停牌语义保留）且 pipeline 只判日期 stale，0 价进入 aggregator/发布器 → 0 价 bar / SHM last_e8=0 无标记。修法：src/pipeline.rs 无效价（缺失/非有限/≤0）并入日期 stale 跳过（stale+=1；不发帧、不喂 aggregator、不推 serial/volume/committed/done、不写 PG）；src/kline.rs feed 防御性忽略无效价样本（返回空、不建/不改 bar、不 rollover/不 panic）；src/publisher.rs build_quote LAST_MISSING 口径扩为缺失/非有限/≤0；不改 parse_f64/源解析/CycleStats 字段/帧结构。TDD：red E1/E2 exit 101 → green E3 price_guard 3 passed / E4 PG pipeline_price_validation 3 passed / E5 原样 scoped 回归 exit 0 → verify E6/E7/E8/E9 exit 0（pinned hash price_guard ce2eba19 / pipeline_price_validation 097b0b7c 一致；scope_check PASS）。影响核查：仅 lane 8 files（src/pipeline.rs、src/kline.rs、src/publisher.rs、tests/price_guard.rs、tests/pipeline_price_validation.rs、TODO-M18.md、docs/evidence/M18.jsonl、docs/milestones/M18/handoff.md）；不改 src/frame.rs/parse_f64/源解析/配置/迁移/生产/他仓；既有产出与 evidence/milestones 未改；不 push/不部署/不 ssh。

## 合并记录

- 2027-01-01 main lane_merge（local，scoped 回归命令 exit 0）：lane `stock_a_spider-M18-7ad202` commit `813de0a5`（approval `ap-mybzfd28-3870fc`，8 files，不含 `src/frame.rs`）；merge commit `67437b7b6c1766c491ea64a6073011c31dac607f`（parents `8440cc2` + `813de0a`）；lane released；不 push。
- canonical post-merge 复跑（head `67437b7b`，clean）：E10 exit=0（scoped `cargo fmt -p stock_a_spider -- --check` + `cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` + `cargo test -p stock_a_spider --locked --all-targets` + `TEST_DATABASE_URL=… cargo test -p stock_a_spider --locked --test pipeline_price_validation --test pipeline_integration -- --ignored --test-threads=1`）。

