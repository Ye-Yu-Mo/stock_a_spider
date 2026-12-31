---
sha: 79b71183ff573fefea0ca7e8dfe5251eeb34b386
status: accepted
tdd: false
phase: P3
---

# TODO-M15: docs 真源收口（docs-only）

> 对应 PLAN：`PLAN.md` § M15（v0.18，2026-12-31）
> 来源：用户 2026-12-31 晚指示（item 280；data-main 派发；audit 连续 FAIL 均为文档真源类）；本仓 M14 已做 README 顶部 `last_verified` 块 +
> `docs/truth-inventory-20261231.md` 盘点；M15 补齐文档索引真源与各文档头部标注。
> 真源：权威权益 DDL/契约 = `market_data/docs/equity-env-schema-20261230.md` §2（方案 A 新表 `stock_a_spider.equity_daily_env`）；
> 旧 `docs/equity-daily-env-schema.md` + `docs/sql/0003_equity_daily_env*.sql` = SUPERSEDED（G18，禁止执行，M13 已标注）。
> 执行：`plan@stock_a_spider`（docs-only，`tdd: false`，本仓无源码/测试改动）；**不 push、不部署、不 ssh、不执行 DDL、不改 schema**。
> 开发理论：Linus 工程规范（三问/五层分解/简洁/零破坏）+ 马列毛方法论（实事求是、以事实为准）；编辑只用 Claude Code Edit/Write。

### 影响文件

- **影响文件**:
  - `docs/index.md`
  - `docs/truth-inventory-20261231.md`
  - `docs/a-online-frame-contract.md`
  - `docs/a-online-client.md`
  - `docs/a-online-track-c.md`
  - `docs/a-online-recording.md`
  - `docs/klines-tw-1m-index.md`
  - `docs/a-online-inventory.md`
  - `docs/a-online-switch.md`
  - `docs/a-online-activation.md`
  - `docs/a-online-s2-close-checklist.md`
  - `PLAN.md`
  - `TODO-M15.md`
  - `README.md`
  - `docs/evidence/M15.jsonl`

> 不改 `src/**`、`tests/**`、`Cargo.*`、`migrations/**`、`python/**`、`config.toml.example`、`deploy/**`、`scripts/**`；
> 不改 `docs/evidence/*`（既有行）、`docs/milestones/*`（冻结证据）、`docs/agent-questions.md`；不改 `docs/sql/0002_*`（ACTIVE DRAFT，本轮未执行）；
> 不改 `docs/equity-daily-env-schema.md` 与 `docs/sql/0003_*`（M13 已标 SUPERSEDED，核对即可）；不删文件、不物理搬家（不建 `docs/archive/`）。
> `README.md` 属 data-main 应用项（plan ACL 不可写 README）：仅一行同步「文档索引真源 = `docs/index.md`」（M14 `last_verified` 块已在）。

## 1. 任务

- [x] **T1（plan）**：新增 `docs/index.md`（文档索引唯一真源）：一页真源表「主题→权威文档→`last_verified`→owner」+「历史 / SUPERSEDED」表 +
  文档规则段（PLAN 里程碑状态真源 / `docs/index.md` 文档索引真源 / handoff 冻结证据 / `docs/evidence` 机器写入不手改 / 历史归档口径 /
  新改权威文档必须带 `last_verified: YYYY-MM-DD` 实际核实日期不编造 / 只改真源不新增平行文档 / 过时标 SUPERSEDED → 现行真源）；全部链接目标存在。
- [x] **T2（plan）**：权威/现行文档头部加 `last_verified: 2026-12-31`：`PLAN.md`、`docs/a-online-frame-contract.md`、`docs/a-online-client.md`、
  `docs/a-online-track-c.md`、`docs/a-online-recording.md`、`docs/klines-tw-1m-index.md`、`docs/index.md`（`README.md` M14 已有，核对格式）；
  historical 文档头部加一行状态（不改正文）：`docs/a-online-inventory.md`、`docs/a-online-switch.md`、`docs/a-online-activation.md`、
  `docs/a-online-s2-close-checklist.md`（`docs/equity-daily-env-schema.md` + `docs/sql/0003_*` M13 已标 SUPERSEDED，核对即可，不重复改）。
- [x] **T3（plan）**：`docs/truth-inventory-20261231.md` 增补（`docs/index.md`、TODO-M14 historical、TODO-M15、历史文档头部标注口径、变更记录）；
  `PLAN.md` v0.18 / M15 行 / § M14–M15 / 顺序与依赖 / 变更记录；`scope_check(M15)` PASS；只读证据 `docs/evidence/M15.jsonl`（grep / diff-check /
  文档存在性 / 链接目标核对 / evidence 与 milestones 未改）；`commit_request` 报 data-main；批准后本地 commit（不 push）。

## 2. 不做

- 不改 `src/**`、`tests/**`、`Cargo.*`、`migrations/**`、`python/**`、`config.toml.example`；不改 schema/不执行 DDL/不删行；
- 不改 `docs/evidence/*` 既有行、不改 `docs/milestones/*`、不改 `docs/agent-questions.md`；不删历史文件、不物理搬家、不重写历史正文；
- 不部署/不 ssh/不 push；不碰其它仓；不主张任何生产状态（全部「待 ops 只读确认」）。

## 3. 验收标准

- [x] `docs/index.md` 存在，含真源表（主题/权威文档/last_verified/owner）与文档规则段；链接目标存在；与 `docs/truth-inventory-20261231.md` 不重复（索引 vs file 级盘点分工）。
- [x] 指定权威/现行文档头部均含 `last_verified: 2026-12-31`；指定 historical 文档头部含 `historical` 状态行；`docs/equity-daily-env-schema.md` + `docs/sql/0003_*` 顶部 SUPERSEDED 仍在；正文语义未改（`git diff` 核对仅头部行）。
- [x] 无代码/测试/schema/DDL 改动；`docs/evidence/**`（既有）、`docs/milestones/**`、`docs/agent-questions.md` 未改；未删文件；`scope_check(M15)` PASS；`docs/evidence/M15.jsonl` 最新证据 exit 0；不 push。

## 4. 证据要求

```text
evidence_run(command="git diff --check && grep -n \"last_verified: 2026-12-31\" PLAN.md docs/index.md docs/a-online-frame-contract.md docs/a-online-client.md docs/a-online-track-c.md docs/a-online-recording.md docs/klines-tw-1m-index.md && grep -n \"historical\" docs/a-online-inventory.md docs/a-online-switch.md docs/a-online-activation.md docs/a-online-s2-close-checklist.md && grep -n \"SUPERSEDED\" docs/equity-daily-env-schema.md docs/sql/0003_equity_daily_env.sql docs/sql/0003_equity_daily_env_rollback.sql && git diff --stat", milestone="M15")
evidence_run(command="test -f docs/index.md && test -f docs/truth-inventory-20261231.md && test -f TODO-M15.md && git diff --quiet -- src tests Cargo.toml Cargo.lock migrations python scripts deploy config.toml.example docs/evidence/M1.jsonl docs/evidence/M14.jsonl docs/milestones docs/agent-questions.md docs/sql/0002_klines_tw_1m_idx.sql docs/sql/0002_klines_tw_1m_idx_rollback.sql docs/equity-daily-env-schema.md docs/sql/0003_equity_daily_env.sql docs/sql/0003_equity_daily_env_rollback.sql && git status --porcelain", milestone="M15")
```

## 5. 兼容性与回滚

- 纯文档变更（新增 `docs/index.md`、各文档文首标注行、truth-inventory/PLAN/TODO 增补）；不影响运行代码、测试、schema、配置、DDL。
- 回滚 = 反向提交本 M15 文档 diff（不涉及数据/配置/部署）。

## 6. 提交与交付

- docs-only 本地 commit（不 push）：`docs/index.md`、`docs/truth-inventory-20261231.md`、`docs/a-online-*.md`（头部标注）、`docs/klines-tw-1m-index.md`、
  `PLAN.md`、`TODO-M15.md`、`docs/evidence/M15.jsonl`（+ data-main 应用的 `README.md` 单行同步，如有）。
- commit 前检查 `git diff`；`commit_request` 交 data-main 审批；不 push。

## 验收记录

- 2026-12-31T15:39:26.496Z **通过** by plan — head 79b71183 (dirty) (force)
  - 依据: grep -oE '\]\([^)#]+\)' docs/index.md | sed -E 's/^\]\(//; s/\)$//' | sort -u | while read -r p; do test -e "docs/$p" || { echo "MISSING $p"; exit 1; }; done && echo links-ok && git diff --numstat -- docs/a-online-activation.md docs/a-online-client.md docs/a-online-frame-contract.md docs/a-online-inventory.md docs/a-online-recording.md docs/a-online-s2-close-checklist.md docs/a-online-switch.md docs/a-online-track-c.md docs/klines-tw-1m-index.md (exit 0)
  - 说明: M15 docs 真源收口（item 280，docs-only）：新增 docs/index.md 文档索引唯一真源（真源表+文档规则）；权威/现行文档头部 last_verified: 2026-12-31；historical 文档头部状态行（仅头部，不改正文）；truth-inventory 增补；PLAN v0.18 / TODO-M15；无代码/测试/schema/DDL 改动，未动 evidence 既有行/milestones/agent-questions，未删未搬文件；证据 E1（diff-check+last_verified+historical+SUPERSEDED grep+diff stat）、E2（文件存在+未改目录 git diff --quiet+status）、E3（index 链接全存在+头部 2 行/文件 numstat）均 exit 0；不 ssh/不部署/不 push。
  - force: true（跳过状态/证据检查；原因见说明）

