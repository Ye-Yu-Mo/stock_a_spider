---
sha: 5cc9d303940dc6155baa2c23a83a19bff8ee07de
status: accepted
tdd: false
phase: P3
---

# TODO-M14: README/归档文档真源盘点第一轮（docs-only）

> 对应 PLAN：`PLAN.md` § M14（v0.17，2026-12-31）
> 来源：用户 2026-12-31 item 242（data-main 派发）；docs-only 真源盘点（README + 归档/历史文档）。
> 真源：权威权益 DDL/契约 = `market_data/docs/equity-env-schema-20261230.md` §2（方案 A 新表 `stock_a_spider.equity_daily_env`）；
> 旧 `docs/equity-daily-env-schema.md` + `docs/sql/0003_equity_daily_env*.sql` 为 SUPERSEDED 历史草案
> （G18，禁止执行，SQL 含 fail-closed `RAISE EXCEPTION` 安全门）。
> 执行：`plan@stock_a_spider`（docs-only，`tdd: false`，本仓无源码/测试改动）；**不 push、不部署、不 ssh、不执行 DDL、不改 schema**。

### 影响文件

- **影响文件**:
  - `README.md`
  - `docs/truth-inventory-20261231.md`
  - `PLAN.md`
  - `TODO-M14.md`
  - `docs/evidence/M14.jsonl`

> 不改 `src/**`、`tests/**`、`Cargo.*`、`migrations/**`、`python/**`、`config.toml.example`；不改 `docs/agent-questions.md`
> （tracked 未改动，plan 无写权限）；不改既有 `docs/evidence/**` / handoff；不删历史文件；不碰其它仓。

## 1. 任务

- [x] **T1（plan）**：`README.md` 顶部加 `last_verified: 2026-12-31（docs-only 盘点；以 PLAN/TODO 与下列真源为准）` 块，
  含当前真源指针：`PLAN.md` v0.17（M1–M8、M11–M13 已验收/提交；M10 planned 只读规划 v4；M12 R-CON-01 契约；
  M13 G18 SUPERSEDED 标注；M14 本轮盘点）；权威权益 DDL/契约 `market_data/docs/equity-env-schema-20261230.md` §2
  （方案 A 新表 `equity_daily_env`）；旧 `docs/equity-daily-env-schema.md` + `docs/sql/0003_equity_daily_env.sql` +
  `_rollback.sql` = SUPERSEDED（禁止执行；fail-closed RAISE gate）；真源清单 `docs/truth-inventory-20261231.md` 与关键文档指针。
  仅最小修正 README 事实缺漏（结构树补 `lib.rs`/`symbol.rs`），不重写全文。
- [x] **T2（plan）**：新增 `docs/truth-inventory-20261231.md`：第一轮清单（file → last_verified → current/historical/SUPERSEDED →
  权威指针），覆盖 README、PLAN、`docs/equity-daily-env-schema.md`、`docs/sql/0003_*`、`docs/klines-tw-1m-index.md`、
  `docs/sql/0002_*`、`docs/agent-questions.md`（tracked 未改动，仅列清单）、Track C `docs/a-online-*.md`、
  TODO/handoff/evidence/`CHANGELOG.md`；生产状态一律标「待 ops 只读确认」，不声称已验证；注明本仓无 `docs/index.md`、无 `docs/archive/`。
- [x] **T3（plan）**：`PLAN.md` v0.17 / `TODO-M14.md` 落盘；`scope_check(M14)` PASS；只读证据 `docs/evidence/M14.jsonl`
  （grep / diff-check / 文档存在性核对）；本地 docs-only 提交走 `commit_request` 经 data-main 批准（不 push）。

## 2. 不做

- 不改 `src/**`、`tests/**`、`Cargo.*`、`migrations/**`、`python/**`、`config.toml.example`；不改 schema/不执行 DDL/不删行；
- 不改 `docs/agent-questions.md`（tracked、本轮无改动）；不改既有证据/handoff；不删历史文件；不重写 README 历史章节；
- 不部署/不 ssh/不 push；不碰其它仓；不主张任何生产状态（全部标「待 ops 只读确认」）。

## 3. 验收标准

- [x] `README.md` 顶部 `last_verified: 2026-12-31` 块含 PLAN 指针、权威权益 DDL 指针（`market_data/docs/equity-env-schema-20261230.md` §2 方案 A 新表 `equity_daily_env`；旧表冻结只读）、SUPERSEDED 警示（禁止执行；fail-closed RAISE gate）、真源清单与关键文档指针；仅最小事实修正。
- [x] `docs/truth-inventory-20261231.md` 覆盖指定文件，逐行含 `last_verified` / 状态 / 权威指针；生产状态标「待 ops 只读确认」；`docs/agent-questions.md` 仅列清单未改动。
- [x] 无代码/测试/schema/DDL 改动；`scope_check(M14)` PASS；`docs/evidence/M14.jsonl` exit 0；不 push。

## 4. 证据要求

```text
evidence_run(command="grep -n \"last_verified\" README.md docs/truth-inventory-20261231.md && grep -n \"SUPERSEDED\\|equity-env-schema-20261230.md\\|equity_daily_env\" README.md docs/truth-inventory-20261231.md && grep -n \"M14\\|truth-inventory-20261231\" PLAN.md TODO-M14.md && git diff --check", milestone="M14")
evidence_run(command="test -f README.md && test -f docs/truth-inventory-20261231.md && test -f docs/equity-daily-env-schema.md && test -f docs/sql/0003_equity_daily_env.sql && test -f docs/sql/0003_equity_daily_env_rollback.sql && test -f docs/klines-tw-1m-index.md && test -f docs/sql/0002_klines_tw_1m_idx.sql && test -f docs/sql/0002_klines_tw_1m_idx_rollback.sql && test -f docs/agent-questions.md && test -f ../market_data/docs/equity-env-schema-20261230.md && grep -q equity_daily_env ../market_data/docs/equity-env-schema-20261230.md && git diff --quiet -- docs/agent-questions.md && git status --porcelain && git diff --stat", milestone="M14")
```

## 5. 兼容性与回滚

- 纯文档变更（README 顶部块/结构树两行、新增真源清单、PLAN/TODO）；不影响运行代码、测试、schema、配置。
- 回滚 = 反向提交本 M14 文档 diff（不涉及数据/配置/部署）。

## 6. 提交与交付

- docs-only 本地 commit（不 push）：`README.md`、`docs/truth-inventory-20261231.md`、`PLAN.md`、`TODO-M14.md`、`docs/evidence/M14.jsonl`。
- commit 前检查 `git diff`；`commit_request` 交 data-main 审批；`docs/agent-questions.md` 不在本 commit 范围。

## 验收记录

- 2026-12-31T13:58:27.935Z **通过** by plan — head 5cc9d303 (dirty) (force)
  - 依据: test -f README.md && test -f docs/truth-inventory-20261231.md && test -f docs/equity-daily-env-schema.md && test -f docs/sql/0003_equity_daily_env.sql && test -f docs/sql/0003_equity_daily_env_rollback.sql && test -f docs/klines-tw-1m-index.md && test -f docs/sql/0002_klines_tw_1m_idx.sql && test -f docs/sql/0002_klines_tw_1m_idx_rollback.sql && test -f docs/agent-questions.md && test -f ../market_data/docs/equity-env-schema-20261230.md && grep -q equity_daily_env ../market_data/docs/equity-env-schema-20261230.md && git diff --quiet -- docs/agent-questions.md && git status --porcelain && git diff --stat (exit 0)
  - 说明: M14 docs-only（item 242 真源盘点第一轮）：README 顶部 last_verified 块 + 结构树补 lib.rs/symbol.rs（README 由 data-main 按 plan 提议应用，plan ACL 不可写 README）；新增 docs/truth-inventory-20261231.md；PLAN v0.17 / TODO-M14；无代码/测试/schema/DDL 改动；无 todo lane（plan 角色不能 milestone_claim，故用 force 跳过 todo claim/complete 状态）；证据 E1（last_verified/SUPERSEDED/权威指针 grep + git diff --check）与 E2（文档存在性/权威 DDL 指针/agent-questions 未改/git status/diff --stat）均 exit 0；不 push/不部署/不 ssh。
  - force: true（跳过状态/证据检查；原因见说明）

