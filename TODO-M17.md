---
sha: a53733da4fd3e6f44bb3c243244a8059ef7c6fff
status: accepted
tdd: true
phase: P3
---

# TODO-M17: P1 #2 `finalize_day` 只收归属当日的 bar（W1/Month1 走 rollover；TDD）

> 对应 PLAN：`PLAN.md` § M17（v0.19，2027-01-01）
> 依据：audit item 309（data-main 2027-01-01 派单）**P1 #2**。源码复核（2027-01-01，读码）：
> `src/kline.rs:194-218`（`finalize_day_with_symbols` 过滤 `bar.ts ∈ [day_start, day_start+DAY)`，W1/Month1 的 ts=周一/1 号零点，周一/1 号落在窗口 → 提前收口并移除，随后 feed 新建同 ts bar 覆盖）；
> `src/kline.rs:280-303`（`bar_start_for`：W1=周一零点、Month1=1 号零点、D1=当日零点）；`feed` rollover：`bar.ts < bar_start` 时先 push finalized 再开新 bar。
> 执行者：test@stock_a_spider（red）→ todo@stock_a_spider（green）→ test@stock_a_spider（verify）；plan 复核/验收，data-main 批准 commit。不 push/不部署/不 ssh。
> 开发理论：Linus 完整版（`/Users/jasxu/.orca/bots/broker-main-2/memory/linus-perspective.md`；三问/五层分解/好品味/Never break userspace/简洁）+ 马列毛方法论（`memory/dev-theory.md`：实事求是、抓主要矛盾、实践检验）。测试/源码/文档编辑**只用 Edit/apply_patch/可审查 git apply 补丁**（根 CLAUDE.md §6.15）；禁止脚本式改写；提交前查 `git diff`；检查/测试命令保留真实退出码。

## 0. 契约（钉死，red tests 按此写）

1. **`finalize_day_with_symbols(day_start)` 只 finalize 归属该交易日的 bar**：
   - due 判据 = `bar.ts ∈ [day_start, day_start + DAY_MS)` **且** `bar.period ∈ {Period::M1, M5, M15, M30, M60, D1}`（周期长度 ≤ 1 天）；
   - `Period::W1` / `Period::Month1`（及 `Unspecified`）**不在 `finalize_day` 内 finalize/移除**，保持 active 在 `self.bars` 中。
2. **W1/Month1 的收口路径保持**：`feed` 在新周期首个样本（`bar.ts < bar_start_for(period, ts)`）时 rollover：先 push 旧 bar 的 finalized Kline，再开新 bar（W1 在下周一首个样本、Month1 在下月首个样本时收上月/上周）；进程收尾仍由 `finalize_all` 收全部 active bar（含 W1/Month1），行为不变。
3. **日关闭标记（`closed_days`）不丢**：凡当前在 `self.bars` 中有任意 bar（任意周期）的标的，`finalize_day_with_symbols(day_start)` 都要 `closed_days.insert((symbol, day_start))`——即使该标的当日在窗口内没有被 finalize 的 bar（例如只配置 `[W1]`/`[Month1]`，或周一只有 W1 bar 在窗口）。语义：该交易日收盘后 `feed` 对同日样本（`cn_day_start(quote.ts) == day_start`）仍返回空、不建/不改 bar（`feed` 既有 closed_days 检查）。不要求处理「当日无任何 bar 的标的」（与现状一致）。
4. **返回值**：只返回被 finalize 的 due bar（W1/Month1 不出现）；D1（`bar.ts == day_start`）仍被 finalize（现状保持）；intraday（M1–M60）仍被 finalize（现状保持）。
5. **不做**：不引入交易日历/不按周五提前收 W1；不改 `bar_start_for`、`cn_week_start`/`cn_month_start`、`feed` rollover 逻辑、`finalize_all`、`Pipeline::finalize_day`/scheduler。

## 1. 影响文件

- **影响文件**:
  - `src/kline.rs`
  - `src/frame.rs`（仅 clippy 0.1.101 `manual_range_patterns` 等价 lint 改写：`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`，2 处；不改语义/帧格式/64B header；Q-stock_a_spider-M17-001 裁定 2A）
  - `tests/kline_finalize.rs`（新，非 PG 测试；Q-M17-001 裁定 1A：仅允许 rustfmt 折行，断言/逻辑不变，plan 用 handoff_note 重接受基线）
  - `docs/evidence/M17.jsonl`
  - `docs/milestones/M17/handoff.md`
  - `TODO-M17.md`
  - `PLAN.md`

> 不改 `src/frame.rs` 语义/帧格式/64B header 布局（仅允许 Q-M17-001 裁定的 2 行 clippy 等价 lint 改写 `b'0'..=b'3'`）、`src/pipeline.rs`、`src/publisher.rs`、`src/scheduler.rs`、`src/main.rs`、`Cargo.*`、`migrations/**`、`config.toml.example`、`docs/a-online-*.md`（除非测试暴露文档口径漂移，先报 plan）；不改其它仓；不部署/不 ssh/不 push。

## 2. 任务

- [ ] **T1（test，red）**：新增 `tests/kline_finalize.rs`（用 `stock_a_spider::kline::KlineAggregator` + `stock_a_spider::symbol::symbol`；合成时间戳，东八区）覆盖：
  - **周一 finalize 排除 W1**：`periods=[M1, W1]`；周一 09:30/09:31 行情（如 2026-08-31 周一，T0=09:30 +08）；`finalize_day(MondayDayStart)` 返回仅 M1（`ts=周一09:30`），**不含** W1（`ts=周一00:00`）；`active_klines_for_symbol` 仍含 W1 且 close/volume 未收；随后周一 15:00 样本被 closed 忽略（W1 不变）；周二 09:30 样本更新同一 W1（ts=周一，close 为周二值，不 finalize）；下周一 09:30 样本触发 rollover → `feed` 返回含上周 W1 finalized（`ts=上周一`，含周一+周二数据）；active 新 W1 `ts=下周一`；
  - **Month1 同理**：`periods=[M1, Month1]`；2026-09-01（周二，1 号）09:30 样本；`finalize_day(9/1 零点)` 不含 Month1；9/2 样本更新同一 Month1；10/1（周四）09:30 样本 rollover 才收 9 月 Month1（`ts=9/1`）；
  - **D1 回归**：`periods=[D1]` 当日 `finalize_day(day_start)` 返回该 D1 bar（`ts=day_start`），closed 后同日样本忽略；
  - **只配 W1/Month1**：`periods=[W1]`（另测 `[Month1]`）周一 09:30 样本 → `finalize_day(Monday)` 返回空、W1 仍 active；同日周一晚些样本被 closed 忽略（closed_days 生效）；若实现不改 closed 标记，此断言当前实现会失败或需对应断言（按当前实现：当前实现会在 Monday finalize W1 并 remove → `finalize_day` 返回 1 条，测试期望 0 且 active 仍在 → red）。`finalize_all` 仍收 W1/Month1；
  - red 证据：`cargo test --locked --test kline_finalize` 必失败（当前实现周一 finalize 返回 W1 / 移除 W1）；记录 handoff。
- [ ] **T2（todo，green）**：最小改 `src/kline.rs` `finalize_day_with_symbols`（due 过滤 period + closed_days 标记覆盖 `self.bars` 全部标的）；使 T1 全绿；**Q-M17-001 裁定 1A+2A**：（1A）冻结测试仅由 test 侧 rustfmt 折行（断言不变），plan 重派 green 时以 handoff_note 重接受 handoff 基线；（2A）`src/frame.rs:496,564` 2 行 clippy 等价 lint 改写（`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`，语义/帧格式不变）；`cargo fmt`；用 TODO 回归命令原样（含 `cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked --all-targets`）`evidence_run` 记录 green；`milestone_complete`。
- [ ] **T3（test，verify）**：复跑验收测试 + 全量回归（含 `cargo fmt --all -- --check`、`clippy -D warnings`、`cargo test --locked --all-targets`）；`milestone_accept` 前报告 plan。

## 3. 验收标准

- [x] 周一 `finalize_day(周一零点)` 不含 W1 bar，只收 M1/D1 等归属当日 bar；W1 bar 保持 active 且数据未被早收/覆盖。
- [x] 周二样本更新同一 W1；下周一 rollover 才收上周 W1（`ts=上周一`，含整周数据）。
- [x] Month1 在 1 号 finalize 不被早收；下月首个样本 rollover 才收上月 Month1。
- [x] 只配 `[W1]`/`[Month1]` 时 `finalize_day` 返回空且当日 `closed_days` 标记生效（同日样本被忽略）；`finalize_all` 仍收全部。
- [x] D1 与 intraday 收口语义不变；无其它源码/文档改动；`git diff` 仅影响文件；编辑来源合规（§6.15）。
- [x] 回归命令 exit 0；`scope_check(M17)` PASS；不 push。

- **测试命令**: `cargo test -p stock_a_spider --locked --test kline_finalize --lib kline`
- **回归命令**: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo fmt -p stock_a_spider -- --check && cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings && cargo test -p stock_a_spider --locked --all-targets`

## 4. 证据要求

```text
evidence_run(command="cargo test --locked --test kline_finalize", milestone="M17")   # red 必失败；green/verify 必过
evidence_run(command="<回归命令>", milestone="M17")
```

## 5. 兼容性与回滚

- 影响：`finalize_day` 不再早收 W1/Month1（修复数据损坏）；D1/M1–M60 行为不变；`closed_days` 覆盖面扩大（更严格忽略收盘后同日样本，符合既有语义）。
- 回滚 = 反向提交 `src/kline.rs` + 测试 diff。
- 不部署/不 ssh/不 push。

## 6. 提交与交付

- lane 内 `commit_request(repo="stock_a_spider", message="fix(M17): P1 #2 finalize_day 只收归属当日 bar（M1–M60/D1），W1/Month1 走 rollover/finalize_all + closed_days 覆盖全标的（TDD；evidence）", files=[...])` → data-main 批准 → `commit` → main `lane_merge`（不 push）。

## 验收记录

- 2026-12-31T18:51:45.035Z **通过** by plan — head a53733da (dirty)
  - 依据: git diff --check && echo DIFF_CHECK_OK && shasum -a 256 tests/kline_finalize.rs && echo '--- git diff --stat ---' && git diff --stat && echo '--- frame numstat ---' && git diff --numstat -- src/frame.rs && echo '--- status ---' && git status --porcelain=v1 --untracked-files=all && echo '--- frame diff ---' && git diff -- src/frame.rs (exit 0)
  - 说明: Linus 🟢 好品味：新增 `bar_is_due_for_day`（ts 归属当日 且 period ∈ {M1,M5,M15,M30,M60,D1}），W1/Month1/Unspecified 不再被 finalize_day 早收，保持 active 走既有 feed rollover/finalize_all；closed_days 改为对 self.bars 全部标的打标（不依赖 due 命中），消除「只配 W1/Month1 时不关闭当日」特例；不改 bar_start_for/feed/finalize_all/scheduler。致命问题：无。证据：red E1 exit=101（4F/1P）→ fmt-only drift 已由 plan handoff_note 重接受（sha 0f4009cd→76a47d2d，仅 3 处折行）→ green E7 5/5 exit=0 + E8 原样回归 exit=0 → verify E9 5/5、E10 lib kline 5、E11 原样回归 exit=0、E12 hash 76a47d2d 一致 + scope_check PASS；src/frame.rs 仅 2 行等价 clippy lint（Q-M17-001=1A+2A）。

## 合并记录

- 2027-01-01 main lane_merge（local，scoped 回归命令 exit 0）：lane `stock_a_spider-M17-f12a91` 经 rebase 到 canonical `0054dc2`（去 src/frame.rs 等价 no-op；lane commit 先 `c054fe2e`，rebase 后重提 `ap-myby3g6o-972c20` → commit `0663f6ea64efc2a8393ec862ee96100123a71af6`，5 files: TODO-M17.md / src/kline.rs / tests/kline_finalize.rs / docs/evidence/M17.jsonl / docs/milestones/M17/handoff.md）；merge commit `bea2351e5e7ef307356d4755c1aed6d7b83f391b`（parent `0054dc2` + `0663f6ea`）；lane released；canonical clean；不 push。
- canonical post-merge 复跑（head `92409ad7`，E13 clean）：E13 exit=0（scoped `cargo fmt -p stock_a_spider -- --check` + `cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` + `cargo test -p stock_a_spider --locked --all-targets`）；E14 exit=0（`cargo test -p stock_a_spider --locked --test kline_finalize` 5 passed）。

