---
sha: 64bac232d8041efce05f9d0b78349a24466801dd
status: accepted
tdd: false
phase: P3
---

# TODO-M13: G18 SUPERSEDED 标注 0003 equity DDL 草案与 R-CON-01 方案文档收口（docs-only）

> 对应 PLAN：`PLAN.md` § M13（v0.16，2026-12-31）
> 依据：用户 2026-12-31 item 32 决定（权益生产切换走方案 A：新建 `equity_daily_env` 表 + market_data 新 writer）；
> G18 resolved（data-main 04:30Z 标 SUPERSEDED；infra/ops-main 03:00Z 确认不执行旧 DDL）；data-main item 234。
> 权威 DDL/契约：`market_data/docs/equity-env-schema-20261230.md` §2（`CREATE TABLE stock_a_spider.equity_daily_env`）与
> `market_data/docs/equity-read-interface-20261230.md`；旧表 `equity_daily` 冻结只读、不 ALTER。
> 执行：`plan@stock_a_spider`（docs-only，`tdd: false`，本仓无源码/测试改动）；**不 push、不部署、不 ssh、不执行 DDL、不改 schema**。

### 影响文件

- **影响文件**:
  - `docs/equity-daily-env-schema.md`
  - `docs/sql/0003_equity_daily_env.sql`
  - `docs/sql/0003_equity_daily_env_rollback.sql`
  - `PLAN.md`
  - `TODO-M13.md`
  - `docs/evidence/M13.jsonl`

> 不改 `src/**`、`tests/**`、`Cargo.*`、`migrations/**`、`python/**`、`config.toml.example`；不改 `docs/agent-questions.md`；不碰其它仓。

## 1. 任务

- [x] **T1（plan）**：三份文件按 G18 标 SUPERSEDED（保留历史草案文本），指针指向 market_data 方案 A 新表 DDL
  （`market_data/docs/equity-env-schema-20261230.md` §2）；`equity-daily-env-schema.md` 修正「推荐 S1 / active draft / S2 不推荐」等
  与方案 A 冲突的措辞（最小标注，不改写历史正文）；两个 SQL 草案在 `BEGIN;` 后加 fail-closed 安全门（`RAISE EXCEPTION` 立即中止，
  即使误执行也不跑任何历史 DDL）。
- [x] **T2（plan，只读核验）**：`docs/agent-questions.md` 在本仓为**已跟踪且无改动**（非 untracked；最近改动 `7d4f8c7`），
  仅含历史/关闭问答，且 plan 无写权限 → 保持不动、不纳入本 commit。
- [x] **T3（plan）**：`PLAN.md` v0.16 / `TODO-M13.md` 落盘；`scope_check(M13)` PASS；本地只读证据 `docs/evidence/M13.jsonl`；
  本地 docs-only 提交走 `commit_request`（经 data-main 审；不 push）。

## 2. 不做

- 不执行 DDL / 不改 schema / 不改旧表 / 不删行 / 不删历史文件（`docs/sql/0003_*` 保留为历史参考）；
- 不改 `src/**`、`tests/**`、`migrations/**`、`python/**`、`Cargo.*`；不部署/不 ssh/不 push；
- 不修改 `docs/agent-questions.md`；不碰其它仓。

## 3. 验收标准

- [x] `docs/equity-daily-env-schema.md`、`docs/sql/0003_equity_daily_env.sql`、`docs/sql/0003_equity_daily_env_rollback.sql`
  顶部明确标 SUPERSEDED（G18）并指向 `market_data/docs/equity-env-schema-20261230.md` §2（方案 A 新表 `equity_daily_env`），历史文本保留。
- [x] SQL 草案含 fail-closed 安全门（误执行即 `RAISE EXCEPTION` 中止）；现有离线契约测试 `tests/python/test_equity_contract.py` 仍全绿。
- [x] 无 schema/代码/测试改动；`scope_check(M13)` PASS；证据 `docs/evidence/M13.jsonl` exit 0；不 push。

## 4. 证据要求

```text
evidence_run(command="python3 -m unittest discover -s tests/python -p 'test_*.py' -v", milestone="M13")
evidence_run(command="grep -n \"SUPERSEDED\" docs/equity-daily-env-schema.md docs/sql/0003_equity_daily_env.sql docs/sql/0003_equity_daily_env_rollback.sql && grep -n \"RAISE EXCEPTION\" docs/sql/0003_equity_daily_env.sql docs/sql/0003_equity_daily_env_rollback.sql && git diff --check", milestone="M13")
```

## 5. 兼容性与回滚

- 纯文档/注释变更 + SQL 安全门，不影响运行代码、测试、schema；回滚 = 反向提交本 M13 的文档 diff（不涉及数据/配置）。
- 旧表 `equity_daily` 保持冻结只读；方案 A 新表 `equity_daily_env` 由 market_data 新表 DDL（另走 ops_request）创建。

## 6. 提交与交付

- docs-only 本地 commit（不 push）：`docs/equity-daily-env-schema.md`、`docs/sql/0003_equity_daily_env.sql`、
  `docs/sql/0003_equity_daily_env_rollback.sql`、`PLAN.md`、`TODO-M13.md`、`docs/evidence/M13.jsonl`。
- commit 前检查 `git diff`；`commit_request` 交 data-main 审批；`docs/agent-questions.md` 不在本 commit 范围。

## 验收记录

- 2026-12-31T12:42:02.323Z **通过** by plan — head 64bac232 (dirty) (force)
  - 依据: grep -n "SUPERSEDED" docs/equity-daily-env-schema.md docs/sql/0003_equity_daily_env.sql docs/sql/0003_equity_daily_env_rollback.sql && grep -n "RAISE EXCEPTION" docs/sql/0003_equity_daily_env.sql docs/sql/0003_equity_daily_env_rollback.sql && grep -n "equity-env-schema-20261230.md" docs/equity-daily-env-schema.md docs/sql/0003_equity_daily_env.sql docs/sql/0003_equity_daily_env_rollback.sql PLAN.md TODO-M13.md && git diff --check (exit 0)
  - 说明: M13 docs-only（G18 SUPERSEDED 标注）：plan 直接执行 data-main item 234；无源码/测试改动、无 todo lane（plan 角色不能 milestone_claim，故用 force 跳过 todo claim/complete 状态）；证据 E1（python unittest 73 tests OK）与 E2（SUPERSEDED/RAISE EXCEPTION 指针 + git diff --check）均 exit 0；G18/方案 A 已由用户 item 32 与 data-main/infra-ops 定案；不改 schema/不执行 DDL/不删历史文件/不 push。
  - force: true（跳过状态/证据检查；原因见说明）

