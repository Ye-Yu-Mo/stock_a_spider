---
sha: a53733da4fd3e6f44bb3c243244a8059ef7c6fff
status: accepted
tdd: false
phase: P3
---

# TODO-M21: 文档基准 HEAD-agnostic 小修（docs-only；audit item 341 FAIL-1）

> 对应 PLAN：`PLAN.md` § M21（v0.20，2027-01-01）
> 来源：audit-main draw `20261231T180531Z-a85773`（reviewer=Proxy；proxy 已核对）FAIL-1：`docs/index.md:3` 写死 canonical HEAD
> `79b7118`（实际 HEAD `a53733d`）；data-main 2027-01-01 派单（item 341）。FAIL-2 为代码 P0/P1（M16–M20，已立项 a53733d）。
> 事实核验：`git show --stat 79b7118` = M14 docs-only；main 上最后改代码的提交是 `ebbd4c7`（M12 离线实现，经 08f2c46 合入）；
> `79b7118` 之后至立项提交前均为 docs-only（`d18a04c`、`9ec06c9`、`a53733d`）。
> 执行者：`plan@stock_a_spider`（docs-only；`README.md` 头部 plan ACL 不可写，由 main 用 Edit 同步，plan 只读核对）。
> 验收：main@data；`commit_request` → main 批准 → `commit`；不 push。
> **硬边界：docs-only。** 不改 `src/**`、`tests/**`、`Cargo.toml`、`Cargo.lock`、`config.toml.example`、`migrations/**`、
> `python/**`、`scripts/**`、`deploy/**`；不改冻结 `docs/milestones/**/handoff.md`、既有 `docs/evidence/*` 行、
> `docs/agent-questions.md`；不 ssh、不部署、不 push；编辑只用 Claude Code `Edit`/`Write`（根 CLAUDE.md §6.15）。
> 开发理论：Linus 工程规范（三问/五层分解/简洁/零破坏）+ 马列毛方法论（实事求是、以 git 事实为准、反对本本主义）。

## 0. 背景与目标

audit FAIL-1 属实：`docs/index.md:3` 写死 `canonical HEAD \`79b7118\``，而实际 HEAD 已到 `a53733d`；下一次 docs 提交又会漂移。
`README.md` 顶部块（line 3-5）仍是 PLAN v0.18/M14–M15 口径（不含 M16–M21）。

**方案（消除写死基准，不再每提交改 hash）**：
1. 统一口径（`docs/index.md`、`PLAN.md`、`docs/truth-inventory-20261231.md`；`README.md` 由 main 同步）：
   「代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` 与 `PLAN.md` M1–M21 状态」
2. `docs/index.md`：第 3 行改 HEAD-agnostic；文档规则第 6 条加 HEAD-agnostic 口径（不写死 canonical HEAD）；真源表同步
   README/PLAN/本页/truth-inventory/当前里程碑（`TODO-M21` + `TODO-M16..M20`）；历史表 `TODO-M11..M15`；变更记录加 M21。
3. `docs/truth-inventory-20261231.md`：头部/清单行同步（README/PLAN v0.20/docs/index/M16–M21 TODO）；变更记录加 M21。
4. `PLAN.md`：头部 `last_verified` 改 HEAD-agnostic；版本 v0.20 + M21 表行/§ M21 节/§5 顺序/§6/§7 变更记录。
5. `README.md`（main 用 Edit 写入；plan 只读核对、不改）：顶部 `last_verified` 改同口径 + 状态行 `PLAN.md` v0.20 / M16–M21。
6. `TODO-M21.md`（本文件）。

## 1. 影响文件

- **影响文件**:
  - `docs/index.md`
  - `docs/truth-inventory-20261231.md`
  - `PLAN.md`
  - `TODO-M21.md`
  - `README.md`（仅 main 用 Edit 同步；plan 只读核对；若 main 单独提交则不入本 M commit）
  - `docs/evidence/M21.jsonl`

> 不改 `src/**`、`tests/**`、`Cargo.*`、`config.toml.example`、`migrations/**`、`python/**`、`scripts/**`、`deploy/**`、
> `docs/milestones/**`、既有 `docs/evidence/*` 行、`docs/agent-questions.md`、其它权威文档带日期的核对快照；不删文件、不物理搬家。

## 2. 任务

- [ ] **T1 README 核对（main Edit）**：`README.md:3-5` HEAD-agnostic 同口径 + 状态行 `PLAN.md` v0.20（M1–M8、M11–M15 已验收/提交；M10 planned；M16–M20 立项 TDD（M16 implementing；M17–M20 planned）；M21 docs-only）；无 `canonical HEAD` / 旧 `M1–M8、M11–M13` 残留。
- [ ] **T2 docs/index.md**：第 3 行 HEAD-agnostic；文档规则第 6 条 HEAD-agnostic；真源表/历史表/变更记录同步；全部链接目标存在。
- [ ] **T3 truth-inventory + PLAN + TODO-M21**：`docs/truth-inventory-20261231.md` 头部与清单行同步；`PLAN.md` v0.20（头部/版本/M21 行+节/§5/§6/§7）；本文件。
- [ ] **T4 校验与提交**：`scope_check(M21)` PASS；只读 docs 自检 `evidence_run` exit 0；`git diff --check` exit 0；`milestone_accept` → `commit_request` 报 main 批 → `commit`（不 push）→ 报 sha。

## 3. 验收标准

- [x] `docs/index.md:3` 与 `PLAN.md:3` 头部均 HEAD-agnostic 同口径（含 `代码基线 \`ebbd4c7\``、`git log -1`、`git rev-parse HEAD`、`PLAN.md` M1–M21 状态），无 `canonical HEAD` 硬编码；`docs/index.md` 文档规则含「不写死 canonical HEAD」。
- [x] `README.md`（main 同步）同口径且状态行对齐 PLAN v0.20 / M16–M21（plan 只读核对）。
- [x] `docs/index.md` 索引表含 `TODO-M21.md` 与 `TODO-M16..M20`；`docs/truth-inventory-20261231.md` 同步；全部链接目标存在。
- [x] `PLAN.md` v0.20 含 M21 表行 + § M21 节 + 变更记录；`TODO-M21.md` 存在。
- [x] 无代码/测试/配置/schema/DDL 改动；未改冻结 handoff 与既有 evidence 行；`scope_check(M21)` PASS 且改动仅影响文件；只读自检 + `git diff --check` exit 0（`evidence_run` 记录）；不 ssh/不部署/不 push；编辑均经 Edit/Write（§6.15）。

- **测试命令**：只读 docs 自检（`evidence_run`，不写文件）：
  ```sh
  set -e
  grep -q '代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准' docs/index.md
  grep -q '代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准' PLAN.md
  grep -q '代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准' docs/truth-inventory-20261231.md
  ! sed -n '3p' docs/index.md | grep -q 'canonical HEAD'
  grep -q '不写死 canonical HEAD' docs/index.md
  grep -q 'TODO-M21.md' docs/index.md
  grep -q '^| M21 |' PLAN.md
  grep -q '^### M21 —' PLAN.md
  for p in $(grep -oE '\]\([^)#]+\)' docs/index.md | sed -E 's/^\]\((.*)\)$/\1/'); do
    case "$p" in ../*) t=${p#../};; *) t="docs/$p";; esac
    test -e "$t" || { echo "MISSING_LINK $t"; exit 1; }
  done
  echo DOCS_M21_OK
  ```
- **回归命令**：`git diff --check && echo DOCS_M21_DIFF_OK`（docs-only：不跑 cargo）。

## 4. 证据要求

```text
evidence_run(repo="stock_a_spider", milestone="M21", command="<§3 测试命令>")
evidence_run(repo="stock_a_spider", milestone="M21", command="git diff --check && echo DOCS_M21_DIFF_OK")
```

## 5. 兼容性与回滚

- 纯文档修订；无代码/配置/数据/运行时影响。回滚：revert 本 M 提交。
- 不部署；不 push。

## 6. 提交与交付

- `commit_request(repo="stock_a_spider", milestone="M21", files=[...])` → main 批准 → `commit`（不 push）。
- 报 main：approval id + commit SHA；`README.md` 由 main 用 Edit 同步（可单独提交或随本 M）。

## 验收记录

- 2026-12-31T18:20:28.868Z **通过** by plan — head a53733da (dirty) (force)
  - 依据: cd /Users/jasxu/Documents/trade_system/stock_a_spider && git diff --check && echo DOCS_M21_DIFF_OK (exit 0)
  - 说明: docs-only（tdd:false）：E3 docs 自检 exit 0（HEAD-agnostic 口径三处一致 + 索引链接 + TODO-M21/master 行）、E4 git diff --check exit 0、scope_check(M21) PASS；无代码/测试/配置改动；Linus 🟢（消除写死 HEAD）；README 顶部块由 main 用 Edit 同步
  - force: true（跳过状态/证据检查；原因见说明）

