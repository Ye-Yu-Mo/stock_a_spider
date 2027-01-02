---
sha: 79ea310a9139b15b4e80d0408f936a9be09a20c3
status: accepted
tdd: false
phase: P2
---

# TODO-M27: CI 红修复——`pipeline_integration` stale_quote 测试对齐 M26 §3.2 契约（最小测试适配；Q-stock_a_spider-001=A；测试-only）

> 对应 PLAN：`PLAN.md` § M27（v0.28，2027-01-02）
> 来源：**紧急·CI 红（Proxy item 591 / 用户报告）**——GitHub CI run 53302633153 @20a32d6、run 53302707047 @8ce6aaf（2027-01-02 13:16/13:17Z）ubuntu+macos Test job 均绿，仅 PostgreSQL job 的 **Pipeline integration test**（`cargo test --locked --test pipeline_integration -- --ignored --test-threads=1`）失败：`stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames` panicked at `tests/pipeline_integration.rs:293:5` `assert_eq!(write_count(&root, Kind::Bar), 0)` left:1 right:0（调用链 :341→:237→:293；同文件另一用例 passed）。01-01 CI 曾 success；失败出现在 M26 落库（`970dd28d..8ce6aaf`）之后。
> 裁定：**Q-stock_a_spider-001 = A**（plan → main@data，2027-01-02，blocking=yes，status=answered→closed）：最小测试适配（不改 `src/**`、不改 M26 契约、不加 allow、不放松断言）；data-main 理由：不取 B——排除昨日 D1 会撤回 M26 已验收的跨日 D1 恢复（audit FAIL-2 原修复目标），且须改契约/重开缺口；A 与已验收契约 `docs/a-online-frame-contract.md` §3.2 一致（重启 seed 对上一归期 D1 补发重述帧，每启动至多 1 帧）。
> 执行者：`plan@stock_a_spider`（立项/裁定回写/验收/收口）→ `todo@stock_a_spider/M27`（lane 内最小测试适配 + 证据 + commit_request）；`commit_request` 报 main@data 批准后 commit；**不 push（由 main 按 push 规则决定）**。
> 性质：**测试-only 修复**（`tdd: false`：修复对象即既有失败测试的期望适配，无新实现代码；red 基线 = 既有失败用例本地复现 rc=101，green = 适配后 rc=0）。
> 开发理论：Linus 工程规范（三问/好品味/零破坏）+ 马列毛方法论（实事求是、以代码与 git 事实为准、反对本本主义）。
> 编辑**只用 Edit/Write/apply_patch/可审查 git apply 补丁**（根 CLAUDE.md §6.15）；禁止脚本式改写；提交前查 `git diff`；检查/测试命令保留真实退出码。
> 构建规则：共享 `CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target`；抢全局 `build.lock` 目录票队列（见 §4）；df≥15Gi；同一时间只允许 1 个重编译；不 `cargo clean`。

## 0. 背景与事实（根因，2027-01-02）

### 0.1 本地复现（canonical HEAD `8ce6aaf`；本地 PG `stock_a_spider_m6_test`）

- 命令：`TEST_DATABASE_URL=postgres://<local>@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_integration -- --ignored --test-threads=1`
- 结果（与本仓 M27 red 证据一致）：`test result: FAILED. 1 passed; 1 failed`，panic at `tests/pipeline_integration.rs:293:5`：`assertion left == right failed left: 1 right: 0`；`pipeline_publishes_frames_to_shm_and_persists_with_failover ... ok`；exit=101。与 GitHub CI 失败同用例、同行号、同 left/right。

### 0.2 根因（读码 + 已验收契约 + M26 冻结测试证据）

1. M26（lane commit `9b41da6` / merge `f3df3024`）在 `src/db.rs load_seed_klines` 把 PG 每个 `(symbol, period)` 最新行按 `record.ts < bar_start_for(period, now)` 归为 `stale`；`src/pipeline.rs seed_at` 在无 current 行被 seed 时 `publisher.publish_bar(&symbol, &kline, true, now)` 补发 1 帧 `finalized=true`（跨 epoch 重述，≤1 帧/启动/(symbol, period)）。
2. `tests/pipeline_integration.rs` `stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames` fixture：`config_for(&root, &["1d"])`；`db.upsert_kline(prev_day_start D1, 3.20, volume=999)`（2026-08-27 已收盘日线）；`now = 2026-08-28 09:30 +08:00`；`pipeline.seed_at(now)`。M26 把该昨日 D1 视作 stale → seed 立即补发 1 帧 `finalized=true`（`write_count(Kind::Bar)=1`）。
3. 该测试在 M26 之前写死「seed + 陈旧行情周期合计 `write_count(Kind::Bar)==0`（:293）」且 fresh 周期后 `write_count(Kind::Bar)==1`（:341，M26 下为 2）。测试自身语义断言（`stale.stale==1`、`quotes==0`、`frames_quote/tick/bar==0`、PG ticks/quotes=0、已收盘日线 volume 仍 999）在 M26 下**全部仍成立**；仅累计 `write_count` 未计入 seed 重述帧。
4. **契约冲突（逻辑互斥）**：`TODO-M26.md` §0 契约 1 与 `docs/a-online-frame-contract.md` §3.2（M26 收口落文，main 已接受合并）明确「跨日重启无 current 行时，前一日最新 D1 与最后 M1（按配置周期）各补发 1 帧 `finalized=true`」「跨 epoch 每启动每 `(symbol, period)` 至多 1 帧重述」；M26 冻结测试 `tests/startup_finalize_recovery.rs::b_cross_day_restart_finalizes_previous_day_d1_and_last_m1`（PG 7/7 绿）显式断言同场景（昨日 D1 + 昨日最后 M1、次日 09:25 seed）补发 2 帧 `finalized=true`。即：同 DB 状态下 M26 test B 要求昨日 D1 发 finalized 帧，stale_quote 要求 Bar 帧=0，二者互斥。
5. **无干净代码判据**：PG `klines` 无 finalized 标记列（M26 明确不改 DDL），无法区分「已正常 finalize 的昨日 D1」vs「崩溃前未 finalize 的昨日 D1」；M26 选择「无 current 行时每启动重述 ≤1 帧」并写入 §3.2 契约（消费者按 `bar_start_ms` 覆盖同值）。收紧为「只 intraday / 同日」会重开 audit FAIL-2 的跨日 D1 缺口并需改 M26 契约/test B。
6. **遗漏原因**：M26 验收只跑 `cargo test --locked --all-targets`（`#[ignore]` 的 `pipeline_integration` 不执行）；CI 的 PostgreSQL job 才暴露该旧期望。

### 0.3 裁定与方案（Q-stock_a_spider-001=A）

- **方案 A（采用）**：最小测试适配 `tests/pipeline_integration.rs` 的 `stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames` 用例，对齐 M26 §3.2 契约；**保留并加强断言**（显式断言 seed 重述帧内容/来源 + stale 周期增量 0 帧 + PG 不变 + fresh 周期增量各 1）；不改 `src/**`、不改 M26 契约、不加 allow、不修改该文件其余用例。
- **方案 B（不采用）**：改代码收紧恢复判据（排除昨日 D1/仅同日）→ 需改 M26 契约/test B、重开 audit FAIL-2 跨日 D1 缺口。
- 既有测试文件 sha256：旧 `tests/pipeline_integration.rs` = `edde203f7ec75d531629675d1c8569e7467840a34721d15b0db80b32f907e01d`（HEAD `8ce6aaf`）；新 sha256 由 todo 适配后实测回填至 `docs/evidence/M27.jsonl` 与本文件 §合并记录，并记录 `git diff` 摘要。

## 1. 任务（T 编号）

- [ ] **T1（red 基线，plan；已完成于 M27 立项证据）**：本地 PG 复现既有失败：`pipeline_integration` rc=101，`:293` `left:1 right:0`（E1，red）。不改任何文件。
- [ ] **T2（green，todo@stock_a_spider/M27，lane 内）**：仅适配 `tests/pipeline_integration.rs::stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames`，按下列断言加强（文件其余内容/用例不变；不改 src/契约/allow）：
  - **① seed 重述**：`pipeline.seed_at(now)` 后，`write_count(&root, Kind::Bar) == 1`；`ShmReader::open(&root, Kind::Bar)` → `retained_frames()` 恰 1 帧：`frame::Bar::decode` 后 `finalized == true`、`bar_start_ms == prev_day_start`（2026-08-27 00:00 +08:00）、`period == Period::D1 as i32 as u32`、`close_e8 == 320_000_000`、`volume == 999`、`total_amount_e8 == 99_900_000_000`、`symbol == "SSE:560010"`；记录该帧 `header.seq == 1` 且 `epoch == 1`（新 ring 首帧，来源为 seed 恢复而非 stale quote）；同时 `write_count(Kind::Quote) == 0`、`write_count(Kind::Tick) == 0`（seed 不发 Quote/Tick）。
  - **② stale cycle 增量 0**：记录 `stale = pipeline.run_cycle(now)` 前后基线（`before_bar = write_count(Kind::Bar)` 等）；断言 `stale.stale == 1`、`stale.quotes == 0`、`stale.ticks == 0`、`stale.frames_quote == 0`、`stale.frames_tick == 0`、`stale.frames_bar == 0`；`write_count(Kind::Quote)==0`、`write_count(Kind::Tick)==0`、`write_count(Kind::Bar)==before_bar`（仍 ==1，增量 0）；Bar ring `retained_frames().len()` 与最新 `header.seq` 前后不变；PG `ticks=0`、`quotes=0`；已收盘 `klines` 行 `volume` 仍 999（不被陈旧行情覆盖）。
  - **③ fresh cycle 增量各 1**：`fresh = pipeline.run_cycle(now)` 后 `fresh.stale == 0`、`fresh.quotes == 1`、`fresh.frames_quote == 1`、`fresh.frames_tick == 1`、`fresh.frames_bar == 1`；`write_count(Kind::Quote)==1`、`Kind::Tick)==1`、`Kind::Bar)==2`（seed 重述 1 + 当日 active 1）；PG `ticks=1`、`quotes=1`；今日 `klines` 行 `ts == today_start` 恰 1 行；已收盘昨日 D1 行仍 volume 999/未被覆盖。
  - 说明：新增断言若需小 helper（如解码 Bar 帧）可加在测试文件内；不要改其他测试/用例；保持文件 fmt/clippy 干净。
- [ ] **T3（verify，todo@stock_a_spider/M27）**：在 lane 持 build.lock 目录票队列执行并 `evidence_run` 记真实 rc（M27）：
  1. 单测先验：`cargo test -p stock_a_spider --locked --test pipeline_integration -- --ignored --test-threads=1 stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames --exact` exit 0；
  2. 完整 PG integration：`cargo test -p stock_a_spider --locked --test db_integration -- --ignored --test-threads=1` exit 0 + `cargo test -p stock_a_spider --locked --test pipeline_integration -- --ignored --test-threads=1`（全量 2 passed）exit 0；
  3. 常规：`cargo test -p stock_a_spider --locked --all-targets` exit 0；
  4. `cargo fmt --all -- --check` exit 0；`cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` exit 0；
  5. `git diff --check` exit 0；`git diff --stat` 仅 `tests/pipeline_integration.rs`（+ TODO 状态行由工具维护）；新 `sha256sum tests/pipeline_integration.rs` 与旧 sha 一并记入证据。
- [ ] **T4（流程）**：lane `stock_a_spider-M27-*` commit_request → 批准 → lane commit（含 `tests/pipeline_integration.rs`；approval 记录旧/新 sha256）→ main/P12 `lane_merge`（回归命令见 §4）→ plan 收口 docs（`PLAN.md` 合并 sha/证据、`TODO-M27.md` 合并记录、`docs/a-online-frame-contract.md` §3.2 M27 注记、`docs/index.md`/`docs/truth-inventory-20261231.md` 同步）→ 报 data-main 批准 push（secret 扫描 0 命中；不 force/不改历史）→ push main → 核对 GitHub CI run success（ubuntu/macos Test + PostgreSQL integration tests + Pipeline integration test 全绿）→ 回报 fix sha、CI run id。

## 2. 影响文件

- **影响文件**:
  - `tests/pipeline_integration.rs`
  - `docs/a-online-frame-contract.md`
  - `TODO-M27.md`
  - `PLAN.md`
  - `docs/index.md`
  - `docs/truth-inventory-20261231.md`

> 本 M 不改 `src/**`、`Cargo.toml`、`Cargo.lock`、`config.toml.example`、`migrations/**`、`python/**`、`scripts/**`、`deploy/**`、`.github/**`；不改其它测试文件（`tests/startup_finalize_recovery.rs` 等）；不改 `README.md`（plan ACL 不可写，由 main 同步）；不改冻结 `docs/milestones/**/handoff.md`、既有 `docs/evidence/*` 行、`docs/agent-questions.md`（Q 由工具记录）；不 ssh/不部署/不 push（push 由 main 按规则执行）。

## 3. 验收标准

- [x] **A1** red 证据：本地 PG `pipeline_integration` 在 HEAD `8ce6aaf` 复现 rc=101（`:293` left:1 right:0），与 CI 失败一致（E1）。
- [x] **A2** green：适配后 `tests/pipeline_integration.rs` 用例断言 ①②③ 全过，单测 `--exact` exit 0；同文件 `pipeline_publishes_frames_to_shm_and_persists_with_failover` 仍 passed；该文件其余内容未改（`git diff` 仅 stale_quote 用例/必要 helper）。
- [x] **A3** 完整 PG integration（`db_integration` + `pipeline_integration` 全量 `--ignored --test-threads=1`）exit 0。
- [x] **A4** 常规 `cargo test -p stock_a_spider --locked --all-targets` exit 0；`cargo fmt --all -- --check` exit 0；`cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` exit 0；`git diff --check` exit 0。
- [x] **A5** 仅影响文件改动（`git diff --stat`）；不改 `src/**`/DDL/schema/帧格式/config/CLI/equity/其它测试/allow；Q-stock_a_spider-001=A 已回写并 close。
- [x] **A6** 流程闭环：lane commit → main `lane_merge` → 收口 docs（基线/合并 sha/evidence/CI run id）→ data-main 批准 push → push main rc=0 → GitHub CI run **success**（三 job 全绿）。
- [x] **A7** 证据 M27 全部真实 rc（red rc=101；green/verify 全 rc=0）；证据中不打印口令/敏感 DSN。

## 4. 构建/证据命令模板（build.lock 目录票 FIFO + shared target）

> 规则来源：根 `CLAUDE.md` §6.13/§6.14/§6.15；`PLAN.md` §6.17。票名 `mkdir` 目录票（20 位零填充 epoch 秒-pid）；同一票重试；仅队首取锁；`trap` 释放；`owner.pid` 写 pid/cmd/started/eta；df≥15Gi；共享 `CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target`；`CARGO_NET_OFFLINE=true`；`touch src/lib.rs` + 断言输出含 `Compiling stock_a_spider `；不 `cargo clean`；单命令超时（test 2400s / PG 1200s / fmt 120s / clippy 1800s）。

```sh
cd /Users/jasxu/Documents/trade_system/stock_a_spider   # lane 内为 lane worktree
LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock
QDIR=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock.queue
LOG=$(mktemp /tmp/m27-verify.XXXXXX); MARK=$(mktemp /tmp/m27-marker.XXXXXX); TICKET=""
cleanup(){ rc=$?; rm -f "$LOG" "$MARK"; [ -n "$TICKET" ] && rm -rf "$TICKET"; if [ "$(cat "$LOCK/pid" 2>/dev/null)" = "$$" ] || [ "$(head -1 "$LOCK/owner.pid" 2>/dev/null)" = "pid=$$" ]; then rm -f "$LOCK/owner.pid" "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; fi; exit $rc; }
trap cleanup EXIT INT TERM
mkdir -p "$QDIR"; TICKET="$QDIR/$(printf '%020d-%d' "$(date +%s)" "$$")"; mkdir "$TICKET" || { echo TICKET_FAIL; exit 98; }
got=0; waited=0
while [ "$waited" -lt 300 ]; do first=$(ls -1 "$QDIR" 2>/dev/null | sort | head -1); if [ "$first" = "$(basename "$TICKET")" ] && mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; sleep 5; waited=$((waited+5)); done
[ "$got" = 1 ] || { echo LOCK_TIMEOUT_5MIN_REPORT_PROXY; exit 97; }
printf "pid=%s\ncmd=%s\nstarted=%s\neta=%s\n" "$$" "M27 verify" "$(date -u +%FT%TZ)" "2-5min" > "$LOCK/owner.pid"; echo $$ > "$LOCK/pid"; rm -rf "$TICKET"; TICKET=""
df -gk /System/Volumes/Data | awk 'NR==2{exit !($4>=15728640)}' || { echo DISK_LT_15GI; exit 98; }
export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target
touch src/lib.rs; touch "$MARK"
perl -e 'alarm shift; exec @ARGV' 1200 env TEST_DATABASE_URL="postgres://$(whoami)@localhost:5432/stock_a_spider_m6_test" cargo test -p stock_a_spider --locked --test pipeline_integration -- --ignored --test-threads=1 > "$LOG" 2>&1; rc=$?
tail -n 120 "$LOG"; grep -q "Compiling stock_a_spider " "$LOG" || { echo NO_COMPILING_STALE_REDO; exit 96; }
echo TEST_EXIT=$rc; exit "$rc"
```

### 回归命令（字面，供 lane_merge / 复跑）

- **回归命令**: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; QDIR=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock.queue; LOG=$(mktemp /tmp/m27-regress.XXXXXX); TICKET=""; cleanup(){ rc=$?; rm -f "$LOG"; [ -n "$TICKET" ] && rm -rf "$TICKET"; if [ "$(cat "$LOCK/pid" 2>/dev/null)" = "$$" ] || [ "$(head -1 "$LOCK/owner.pid" 2>/dev/null)" = "pid=$$" ]; then rm -f "$LOCK/owner.pid" "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; fi; exit $rc; }; trap cleanup EXIT INT TERM; mkdir -p "$QDIR"; TICKET="$QDIR/$(printf '%020d-%d' "$(date +%s)" "$$")"; mkdir "$TICKET" || { echo TICKET_FAIL; exit 98; }; got=0; waited=0; while [ "$waited" -lt 900 ]; do first=$(ls -1 "$QDIR" 2>/dev/null | sort | head -1); if [ "$first" = "$(basename "$TICKET")" ] && mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; sleep 5; waited=$((waited+5)); done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT_15MIN_REPORT_PROXY; exit 97; }; printf "pid=%s\ncmd=%s\nstarted=%s\neta=%s\n" "$$" "M27 regression: PG db_integration+pipeline_integration full --ignored; all-targets; fmt; clippy -D warnings; diff-check" "$(date -u +%FT%TZ)" "3-8min" > "$LOCK/owner.pid"; echo $$ > "$LOCK/pid"; rm -rf "$TICKET"; TICKET=""; df -gk /System/Volumes/Data | awk 'NR==2{exit !($4>=15728640)}' || { echo DISK_LT_15GI; exit 98; }; export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; DSN="postgres://$(whoami)@localhost:5432/stock_a_spider_m6_test"; fail=0; touch src/lib.rs; perl -e 'alarm shift; exec @ARGV' 1200 env TEST_DATABASE_URL="$DSN" cargo test -p stock_a_spider --locked --test db_integration -- --ignored --test-threads=1 > "$LOG" 2>&1; rc=$?; grep -q "Compiling stock_a_spider " "$LOG" || rc=96; echo DB_INTEGRATION_RC=$rc; [ "$rc" -eq 0 ] || fail=1; touch src/lib.rs; perl -e 'alarm shift; exec @ARGV' 1200 env TEST_DATABASE_URL="$DSN" cargo test -p stock_a_spider --locked --test pipeline_integration -- --ignored --test-threads=1 > "$LOG" 2>&1; rc=$?; grep -q "Compiling stock_a_spider " "$LOG" || rc=96; echo PIPELINE_INTEGRATION_FULL_RC=$rc; [ "$rc" -eq 0 ] || fail=1; touch src/lib.rs; perl -e 'alarm shift; exec @ARGV' 2400 cargo test -p stock_a_spider --locked --all-targets > "$LOG" 2>&1; rc=$?; grep -q "Compiling stock_a_spider " "$LOG" || rc=96; echo ALL_TARGETS_RC=$rc; [ "$rc" -eq 0 ] || fail=1; perl -e 'alarm shift; exec @ARGV' 120 cargo fmt --all -- --check > "$LOG" 2>&1; rc=$?; echo FMT_CHECK_RC=$rc; [ "$rc" -eq 0 ] || fail=1; touch src/lib.rs; perl -e 'alarm shift; exec @ARGV' 1800 cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings > "$LOG" 2>&1; raw_rc=$?; gate_fail=0; grep -q "Checking stock_a_spider \|Compiling stock_a_spider " "$LOG" || gate_fail=1; echo CLIPPY_RC=$raw_rc CLIPPY_GATE_FAIL=$gate_fail; { [ "$raw_rc" -eq 0 ] && [ "$gate_fail" -eq 0 ]; } || fail=1; git diff --check; rc=$?; echo GIT_DIFF_CHECK_RC=$rc; [ "$rc" -eq 0 ] || fail=1; echo VERIFY_FAIL=$fail; exit "$fail"`

## 5. 边界与不做

- 不做：不改 `src/**`（含 `db.rs`/`pipeline.rs`/`kline.rs`/`publisher.rs`）；不改 M26 契约语义（§3.2 仅由 plan 在收口补 M27 测试对齐注记）；不改 M26 test B / `startup_finalize_recovery.rs`；不加 `#[allow(...)]`、不改 Cargo/clippy 配置；不改 DDL/schema/帧 schema=1/SHM 布局/config/CLI/equity；不重跑/重写历史 evidence；不 ssh/不部署/不 push（push 走审批由 main 执行）。
- 不打印口令/敏感 DSN 到 evidence（本地测试库用 `$(whoami)`/无口令连接）。
- 不阻塞 01-04 GO；本 lane 纯 Rust/PG 离线。

## 6. 合并记录（已收口，2027-01-02）

- lane：`stock_a_spider-M27-80389f`（branch `mpt/stock_a_spider/M27-80389f`；worktree `/Users/jasxu/orca/workspaces/stock_a_spider/mpt-stock_a_spider-M27-80389f`；已 released）
- lane commit：`b9e1d02693b2026a86e112b7d2fd4238ff653071`（approval `ap-myehfx1z-75ee3d`；3 files：`tests/pipeline_integration.rs` +52/-3、`TODO-M27.md`、`docs/evidence/M27.jsonl`）
- merge sha：`1554e91eea35b018cf30da35d18358c56af7b38d`（`Merge lane stock_a_spider-M27-80389f`；parents `b2ad2e2` docs(Q) Q-stock_a_spider-001 closed + `b9e1d02` fix(M27)）
- 受验：plan `milestone_accept(M27)` 受验 SHA `79ea310a9139b15b4e80d0408f936a9be09a20c3`（lane E6 exit=0）；merge 后 canonical 复跑 E7（head `1554e91e`，clean，单票单次持锁）exit=0：DB_INTEGRATION_RC=0（2 passed）、PIPELINE_INTEGRATION_FULL_RC=0（2 passed）、ALL_TARGETS_RC=0、FMT_CHECK_RC=0、CLIPPY_RC=0（-D warnings；CLIPPY_GATE_FAIL=0）、GIT_DIFF_CHECK_RC=0。
- **lane_merge force 说明**：首试因 TODO-M27 原 §4 仅「构建/证据命令模板」代码块、缺少字面 `- **回归命令**:` 行被拒；main 按 M46 先例显式 `--force`（local）放行——原因：测试适配已在 lane E6 单票单次持锁 verify 全绿 rc=0，§4 为命令模板非内容缺失。本收口已在 §4 补字面 `- **回归命令**:` 单行命令（下个 M / 复跑可直接使用）。
- 旧/新 `tests/pipeline_integration.rs` sha256：`edde203f7ec75d531629675d1c8569e7467840a34721d15b0db80b32f907e01d` → `e7aadf59f10d50ad70182de337654c82bce4c71765565f16a91a566529863f17`（+52/-3，仅 stale_quote 用例；旧/新 diff 见 lane commit `b9e1d02` 与 evidence M27 E6/E7）。
- 证据（`docs/evidence/M27.jsonl`）：E1 red rc=101（plan；本地 PG 复现 :293 left:1 right:0）；E2 lock 5min 等锁超时 rc=97（M211 持锁，非测试失败）；E3 `--exact` rc=0；E4/E5 定位 fmt 两处折行 + clippy gate 字符串（rc=1）；E6 lane merged verify exit=0；E7 canonical closeout 复跑 exit=0。
- Q-stock_a_spider-001=A：已回写 TODO-M27 §0.3/PLAN § M27 并 close（main@data 2027-01-02；answer+resolution 落 `docs/agent-questions.md`，canonical `b2ad2e2`）。
- CI：push 后核对 GitHub Actions run（fix 已含于 merge `1554e91e`；run id/sha 由收口回报 data-main）。

## 验收记录

- 2027-01-02T13:53:48.175Z **通过** by plan — head 79ea310a (dirty)
  - 依据: LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; QDIR=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock.queue; LOG=$(mktemp /tmp/m27-verify3.XXXXXX); MARK=$(mktemp /tmp/m27-marker.XXXXXX); TICKET=""; cleanup(){ rc=$?; rm -f "$LOG" "$MARK"; [ -n "$TICKET" ] && rm -rf "$TICKET"; if [ "$(cat "$LOCK/pid" 2>/dev/null)" = "$$" ] || [ "$(head -1 "$LOCK/owner.pid" 2>/dev/null)" = "pid=$$" ]; then rm -f "$LOCK/owner.pid" "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; fi; exit $rc; }; trap cleanup EXIT INT TERM; mkdir -p "$QDIR"; TICKET="$QDIR/$(printf '%020d-%d' "$(date +%s)" "$$")"; mkdir "$TICKET" || { echo TICKET_FAIL; exit 98; }; got=0; waited=0; next_eta=60; while [ "$waited" -lt 1500 ]; do first=$(ls -1 "$QDIR" 2>/dev/null | sort | head -1); if [ "$first" = "$(basename "$TICKET")" ] && mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ "$waited" -ge "$next_eta" ]; then echo "WAIT_ETA $(date -u +%FT%TZ) waited=${waited}s head=${first:-none} owner=$(head -1 "$LOCK/owner.pid" 2>/dev/null || echo none)"; next_eta=$((next_eta+60)); fi; sleep 5; waited=$((waited+5)); done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT_25MIN_REPORT_PROXY; exit 97; }; printf "pid=%s\ncmd=%s\nstarted=%s\neta=%s\n" "$$" "M27 merged verify: exact+db+pipeline+all-targets+fmt+clippy+diff" "$(date -u +%FT%TZ)" "3-8min" > "$LOCK/owner.pid"; echo $$ > "$LOCK/pid"; rm -rf "$TICKET"; TICKET=""; df -h /System/Volumes/Data | tail -1; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo DISK_LT_15GI; exit 98; }; export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; DSN="postgres://$(whoami)@localhost:5432/stock_a_spider_m6_test"; fail=0; touch src/lib.rs; touch "$MARK"; perl -e 'alarm shift; exec @ARGV' 2400 env TEST_DATABASE_URL="$DSN" cargo test -p stock_a_spider --locked --test pipeline_integration -- --ignored --test-threads=1 stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames --exact > "$LOG" 2>&1; rc=$?; grep -E "^test |^test result:" "$LOG"; grep -q "Compiling stock_a_spider " "$LOG" || { echo NO_COMPILING_exact; rc=96; }; echo EXACT_RC=$rc; [ "$rc" -eq 0 ] || fail=1; touch src/lib.rs; perl -e 'alarm shift; exec @ARGV' 1200 env TEST_DATABASE_URL="$DSN" cargo test -p stock_a_spider --locked --test db_integration -- --ignored --test-threads=1 > "$LOG" 2>&1; rc=$?; grep -E "^test |^test result:" "$LOG"; grep -q "Compiling stock_a_spider " "$LOG" || { echo NO_COMPILING_db_integration; rc=96; }; echo DB_INTEGRATION_RC=$rc; [ "$rc" -eq 0 ] || fail=1; touch src/lib.rs; perl -e 'alarm shift; exec @ARGV' 1200 env TEST_DATABASE_URL="$DSN" cargo test -p stock_a_spider --locked --test pipeline_integration -- --ignored --test-threads=1 > "$LOG" 2>&1; rc=$?; grep -E "^test |^test result:" "$LOG"; grep -q "Compiling stock_a_spider " "$LOG" || { echo NO_COMPILING_pipeline_full; rc=96; }; echo PIPELINE_INTEGRATION_FULL_RC=$rc; [ "$rc" -eq 0 ] || fail=1; touch src/lib.rs; touch "$MARK"; perl -e 'alarm shift; exec @ARGV' 2400 cargo test -p stock_a_spider --locked --all-targets > "$LOG" 2>&1; rc=$?; grep -E "^test result:" "$LOG"; grep -q "Compiling stock_a_spider " "$LOG" || { echo NO_COMPILING_alltargets; rc=96; }; echo ALL_TARGETS_RC=$rc; [ "$rc" -eq 0 ] || fail=1; perl -e 'alarm shift; exec @ARGV' 120 cargo fmt --all -- --check > "$LOG" 2>&1; rc=$?; grep -E "^Diff in " "$LOG" | head -n 20; echo FMT_CHECK_RC=$rc; [ "$rc" -eq 0 ] || fail=1; touch src/lib.rs; perl -e 'alarm shift; exec @ARGV' 1800 cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings > "$LOG" 2>&1; raw_rc=$?; gate_fail=0; grep -q "Checking stock_a_spider \|Compiling stock_a_spider " "$LOG" || gate_fail=1; grep -E "^error|^warning: .*generated|Finished" "$LOG" | head -n 20; echo CLIPPY_RC=$raw_rc CLIPPY_GATE_FAIL=$gate_fail; { [ "$raw_rc" -eq 0 ] && [ "$gate_fail" -eq 0 ]; } || fail=1; git diff --check; rc=$?; echo GIT_DIFF_CHECK_RC=$rc; [ "$rc" -eq 0 ] || fail=1; git diff --stat; git diff --numstat; sha256sum tests/pipeline_integration.rs; echo VERIFY3_FAIL=$fail; exit "$fail" (exit 0)
  - 说明: plan 验收通过（Q-stock_a_spider-001=A）：仅 tests/pipeline_integration.rs stale_quote 用例最小适配（+52/-3，新 sha256 e7aadf59…；旧 edde203f…），对齐 M26 已验收契约 §3.2；断言加强 ① seed 重述恰 1 帧 finalized D1（bar_start_ms=prev_day_start、close=3.20、volume=999、seq=1、epoch=1、Quote/Tick=0）② stale cycle 增量 0 帧+PG ticks/quotes=0+已收盘 volume 999 ③ fresh 增量各 1、Bar 累计 2、今日行=1；不改 src/契约/allow/其它用例。E1 red rc=101；E6 merged verify（同一 build.lock 票单次持锁）exit=0：EXACT/DB_INTEGRATION(2)/PIPELINE_FULL(2)/ALL_TARGETS/FMT/CLIPPY/DIFF_CHECK 全 rc=0。Lane diff 仅 3 文件（tests/pipeline_integration.rs + TODO 状态行 + evidence M27.jsonl）。 注意：最新证据之后工作区又发生了变化，建议重新跑 evidence_run。

