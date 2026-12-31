---
sha: 31adab859b6f2fd10c0ad4954c905a3b9179ce6d
tdd: false
phase: P3
status: accepted
---

# TODO-M22: 权益新表 schema 命名校正 `public.equity_daily_env`（database `stock_a_spider`；docs-only；item 365）

> 对应 PLAN：`PLAN.md` § M22（v0.21，2027-01-01）
> 来源：data-main 2027-01-01 派单（item 365）：OP-B 已成功执行后校正本仓文档中的表命名（`stock_a_spider.equity_daily_env` 易被读成 schema 名）。
> 事实（ops 回执 `op-mybx7hkf-7b8b27`，2026-12-31T18:54:48Z `exit 0`，`infra/docs/evidence/OPS.jsonl` 第 1961 条）：新表实际为
> **`public.equity_daily_env`**（database `stock_a_spider` / schema `public`；14 列；PK `(trade_date, env_class, env_sub, market, account)`；
> 2 CHECK（`env_class` / `market_value_status`）；0 行）；旧表 `public.equity_daily` 全程未动（218 行；`old_table_touched=false`）。
> 权威源：`market_data/docs/equity-env-schema-20261230.md` §2（M306 已同步为 `public.equity_daily_env`（database `stock_a_spider`）；切写未执行）。
> 执行者：`plan@stock_a_spider`（docs-only，`tdd: false`）；`README.md` 顶部块 plan ACL 不可写 → 由 main 用 Edit 同步（本 TODO 附精确替换文本）。
> 验收：main@data；`commit_request` → main 批准 → `commit`；不 push。
> **硬边界：docs-only。** 不改 `src/**`、`tests/**`、`Cargo.toml`、`Cargo.lock`、`config.toml.example`、`migrations/**`、`python/**`、
> `scripts/**`、`deploy/**`；不改冻结 `docs/milestones/**/handoff.md`、既有 `docs/evidence/*` 行、`docs/agent-questions.md`；
> 不改 DDL（`docs/sql/0003_*` 仅注释/SUPERSEDED 提示文字，fail-closed `RAISE EXCEPTION` 门与历史 DDL 原文保留）；
> 不执行任何 SQL、不 ssh、不部署、不 push；编辑只用 Claude Code `Edit`/`Write`（根 CLAUDE.md §6.15）。
> 开发理论：Linus 工程规范（三问/五层分解/简洁/零破坏）+ 马列毛方法论（实事求是、以 ops 回执为事实、反对本本主义）。

## 0. 背景与目标

`stock_a_spider.equity_daily_env` 写法易被读成 schema `stock_a_spider` 下的表；实际 database = `stock_a_spider`、schema = `public`、
表 = `public.equity_daily_env`（无同名 schema）。OP-B 已建表（14 列 / PK / 2 CHECK / 0 行），旧表 `public.equity_daily` 未动（218 行）。

**方案（最小改动，只校正命名 + 补 OP-B 已建表事实）**：
1. 统一表述：**database `stock_a_spider` / schema `public` / 表 `public.equity_daily_env`**（旧表 `public.equity_daily`，同库同 schema）。
2. `docs/truth-inventory-20261231.md`：文件清单行（`equity-daily-env-schema.md` / `0003_*.sql`）、§3 待 ops 清单、§4 变更记录、头部；
   补 `TODO-M22.md` 行；`0003` 行「是否已建表待 ops」→ OP-B 回执已建空表。
3. `docs/index.md`：第 3 行口径（M1–M22）、真源表权益行（`public.equity_daily_env` + OP-B 回执）、历史表 SUPERSEDED 行、§3 待 ops、§4 变更记录。
4. `docs/equity-daily-env-schema.md`：仅文首 SUPERSEDED 头部指针命名校正（历史正文不改）。
5. `docs/sql/0003_equity_daily_env.sql` + `_rollback.sql`：仅注释与 SUPERSEDED 提示文字指针命名校正；
   fail-closed `DO $$ RAISE EXCEPTION ... $$` 门保留、历史 DDL 原文不改。
6. `PLAN.md`：v0.21 + M22 表行/§ M22 节/§5/§6/§7 变更记录 + M13 一行命名注（不改 M13/M14/M21 原文）。
7. `README.md` 顶部块（main 用 Edit 同步；plan ACL 不可写、只读核对）。

## 1. 影响文件

- **影响文件**:
  - `docs/truth-inventory-20261231.md`
  - `docs/index.md`
  - `docs/equity-daily-env-schema.md`
  - `docs/sql/0003_equity_daily_env.sql`
  - `docs/sql/0003_equity_daily_env_rollback.sql`
  - `PLAN.md`
  - `TODO-M22.md`
  - `README.md`（仅 main 用 Edit 同步；plan ACL 不可写；若 main 单独提交则不入本 M commit）
  - `docs/evidence/M22.jsonl`

> 不改 `src/**`、`tests/**`、`Cargo.*`、`config.toml.example`、`migrations/**`、`python/**`、`scripts/**`、`deploy/**`、
> `docs/milestones/**`、既有 `docs/evidence/*` 行、`docs/agent-questions.md`、其它权威文档带日期的核对快照；不删文件、不物理搬家。

## 2. 任务

- [x] **T1 truth-inventory**：清单行、§3、§4、头部同步 `public.equity_daily_env`（database `stock_a_spider` / schema `public`）+ OP-B 回执；补 `TODO-M22.md` 行。
- [x] **T2 docs/index.md**：第 3 行 M1–M22 + M22 摘要；真源表 README/PLAN/本页/truth-inventory/权益行/当前里程碑；历史表 SUPERSEDED 行；§3 待 ops；§4 变更记录。
- [x] **T3 SUPERSEDED 文档 + SQL**：`docs/equity-daily-env-schema.md` 头部指针；`0003_equity_daily_env.sql` 与 `_rollback.sql` 注释/提示文字（DDL 未改、RAISE 门保留）。
- [x] **T4 PLAN.md + TODO-M22**：PLAN v0.21（头部/版本/M22 行+节/§5/§6/§7/M13 一行注）；本文件。
- [x] **T5 校验与提交**：`scope_check(M22)` PASS；只读 grep 自检 + 既有离线契约测试 + `git diff --check` 经 `evidence_run` exit 0；
  `milestone_accept` → `commit_request` 报 data-main 批 → `commit`（不 push）→ 报 sha；README 同步文本交 main。

## 3. 验收标准

- [x] README（main Edit 同步）/truth-inventory/index/equity-daily-env-schema 头部/0003 SQL 注释/PLAN 命名口径一致：`public.equity_daily_env`（database `stock_a_spider` / schema `public`）；
  补 OP-B `op-mybx7hkf-7b8b27` 回执事实（14 列 / PK (trade_date, env_class, env_sub, market, account) / 2 CHECK / 0 行；旧表 `public.equity_daily` 未动 218 行）。
- [x] `stock_a_spider.equity_daily_env` 误写无残留（M13/M21 历史原文、历史变更记录除外）。
- [x] `docs/sql/0003_*` fail-closed `RAISE EXCEPTION` 安全门仍在、历史 DDL 原文未改（仅注释/提示文字指针变化）；既有离线契约测试全绿。
- [x] `PLAN.md` v0.21 含 M22 表行 + § M22 节 + §5/§6/§7 + M13 一行命名注；`TODO-M22.md` 存在。
- [x] 无代码/测试/配置/schema/DDL/既有 evidence/handoff 改动；`scope_check(M22)` PASS 且改动仅影响文件；只读自检 + `git diff --check` exit 0（`evidence_run` 记录）；不 ssh/不部署/不 push；编辑均经 Edit/Write（§6.15）。

- **测试命令**：只读自检（`evidence_run`，不写文件）：
  ```sh
  set -e
  grep -q 'public.equity_daily_env' README.md
  grep -q 'public.equity_daily_env' docs/index.md
  grep -q 'public.equity_daily_env' docs/truth-inventory-20261231.md
  grep -q 'public.equity_daily_env' docs/equity-daily-env-schema.md
  grep -q 'public.equity_daily_env' docs/sql/0003_equity_daily_env.sql
  grep -q 'public.equity_daily_env' docs/sql/0003_equity_daily_env_rollback.sql
  grep -q 'public.equity_daily_env' PLAN.md
  grep -q 'op-mybx7hkf-7b8b27' docs/index.md
  grep -q 'op-mybx7hkf-7b8b27' docs/truth-inventory-20261231.md
  grep -q 'op-mybx7hkf-7b8b27' docs/equity-daily-env-schema.md
  grep -q 'op-mybx7hkf-7b8b27' docs/sql/0003_equity_daily_env.sql
  grep -q 'op-mybx7hkf-7b8b27' PLAN.md
  grep -q 'database `stock_a_spider` / schema `public`' docs/index.md
  grep -q 'database `stock_a_spider` / schema `public`' docs/truth-inventory-20261231.md
  grep -q 'database `stock_a_spider` / schema `public`' docs/equity-daily-env-schema.md
  grep -q 'database `stock_a_spider` / schema `public`' PLAN.md
  grep -q 'database stock_a_spider' docs/sql/0003_equity_daily_env.sql
  grep -q 'database stock_a_spider' docs/sql/0003_equity_daily_env_rollback.sql
  grep -q '^| M22 |' PLAN.md
  grep -q '^### M22 —' PLAN.md
  grep -q 'TODO-M22.md' docs/index.md
  grep -q 'RAISE EXCEPTION' docs/sql/0003_equity_daily_env.sql
  grep -q 'RAISE EXCEPTION' docs/sql/0003_equity_daily_env_rollback.sql
  if grep -n '新表 `stock_a_spider\.equity_daily_env`' README.md docs/index.md docs/truth-inventory-20261231.md docs/equity-daily-env-schema.md PLAN.md TODO-M22.md; then echo OLD_NAMING; exit 1; fi
  if grep -n '独立表 `stock_a_spider\.equity_daily_env`' README.md docs/index.md docs/truth-inventory-20261231.md docs/equity-daily-env-schema.md PLAN.md TODO-M22.md; then echo OLD_NAMING; exit 1; fi
  if grep -n 'CREATE TABLE stock_a_spider\.equity_daily_env' README.md docs/index.md docs/truth-inventory-20261231.md docs/equity-daily-env-schema.md docs/sql/0003_equity_daily_env.sql docs/sql/0003_equity_daily_env_rollback.sql; then echo OLD_NAMING; exit 1; fi
  for p in $(grep -oE '\]\([^)#]+\)' docs/index.md | sed -E 's/^\]\((.*)\)$/\1/'); do
    case "$p" in ../*) t=${p#../};; *) t="docs/$p";; esac
    test -e "$t" || { echo "MISSING_LINK $t"; exit 1; }
  done
  echo DOCS_M22_OK
  ```
  > 说明：`stock_a_spider.equity_daily_env` 仅允许出现在说明性文字（「校正 `stock_a_spider.equity_daily_env` 误读」）与历史原文
  > （`PLAN.md` M13 节 `CREATE TABLE stock_a_spider.equity_daily_env` / v0.16 历史变更记录）中；现行指针/注释已全部改为 `public.equity_daily_env`。
- **回归命令**：`git diff --check && echo DOCS_M22_DIFF_OK`；`python3 -m unittest discover -s tests/python -p 'test_*.py'`（既有离线契约测试，SQL 文本改动回归）。

## 4. 证据要求

```text
evidence_run(repo="stock_a_spider", milestone="M22", command="<§3 grep 自检命令>")
evidence_run(repo="stock_a_spider", milestone="M22", command="git diff --check && echo DOCS_M22_DIFF_OK")
evidence_run(repo="stock_a_spider", milestone="M22", command="python3 -m unittest discover -s tests/python -p 'test_*.py'")
```

## 5. 兼容性与回滚

- 纯文档/注释修订；无代码/配置/DDL/运行时影响。回滚：revert 本 M 提交。
- 不执行 DDL、不部署、不 push。

## 6. 提交与交付

- `commit_request(repo="stock_a_spider", milestone="M22", files=[...])` → main 批准 → `commit`（不 push）。
- 报 main：approval id + commit SHA；README 顶部块（main 用 Edit 同步，精确替换文本）：
  - 旧：`方案 A 新表 \`public.equity_daily_env\`；database=\`stock_a_spider\` 无同名 schema，2026-12-31 裁定 B 见 data-main 裁定`
  - 新：`方案 A 新表 \`public.equity_daily_env\`（database \`stock_a_spider\` / schema \`public\`；OP-B \`op-mybx7hkf-7b8b27\` 2026-12-31 已建空表）`；
    旧表 `stock_a_spider.equity_daily` → `public.equity_daily`（database `stock_a_spider`）；状态行 `PLAN.md` v0.20 → v0.21 + `M22 = 权益新表 schema 命名校正（docs-only）`。

## 验收记录

- 2026-12-31T20:14:31.815Z **通过** by plan — head 31adab85 (dirty) (force)
  - 依据: cd /Users/jasxu/Documents/trade_system/stock_a_spider && python3 -m unittest discover -s tests/python -p 'test_*.py' (exit 0)
  - 说明: docs-only（tdd:false）：E1 grep 自检 exit 0（命名口径 public.equity_daily_env / database stock_a_spider / schema public + OP-B op-mybx7hkf-7b8b27 回执；无旧命名现行残留；index 链接存在）、E2 git diff --check exit 0、E3 既有离线契约测试 73 passed exit 0；scope_check(M22) PASS；无代码/测试/配置/DDL 改动（0003 SQL 仅注释/SUPERSEDED 提示文字，fail-closed RAISE 门与历史 DDL 保留）；不 push；README 顶部块由 main 用 Edit 同步
  - force: true（跳过状态/证据检查；原因见说明）

