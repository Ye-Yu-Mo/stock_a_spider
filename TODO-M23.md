---
sha: edfd1d1de6f3fcde0e49ca9b1a56a369ee8c178b
tdd: false
phase: P3
status: accepted
---

# TODO-M23: 代码基线校正为 `813de0a`（docs-only；audit draw `20261231T223528Z-b03717` FAIL-1）

> 对应 PLAN：`PLAN.md` § M23（v0.22，2027-01-01）
> 来源：console-main 抽检 draw `20261231T223528Z-b03717` FAIL-1（低影响）；data-main 2027-01-01 派单。
> 事实（git 只读复核）：`git log --oneline ebbd4c7..HEAD -- src tests Cargo.toml Cargo.lock` 实有 5 个代码里程碑合并
> （M16 `915224f`/`e8a6a68`、M17 `0663f6e`/`bea2351`、M18 `813de0a`/`67437b7`、M19 `cddd904`/`3af54d4`、M20 `2a27ff9`/`92409ad`）；
> 最新修改代码提交 = `813de0a`（M18 修复，merge `67437b7`）；其后 `31adab8`/`dda4e1b`/`edfd1d1` 为 docs-only；
> `git log --oneline 813de0a..HEAD -- src tests Cargo.toml Cargo.lock` 为空。
> 问题：`README.md:3`、`PLAN.md:3`、`docs/index.md:3` 与 `docs/index.md` §0 规则 6 仍写「代码基线 `ebbd4c7`；其后仅 docs-only 提交」。
> 执行者：`plan@stock_a_spider`（docs-only，`tdd: false`）；`README.md` 顶部块 plan ACL 不可写 → 由 main 用 Edit 同步（本 TODO §6 附精确替换文本）。
> 验收：main@data；`commit_request` → main 批准 → `commit`；不 push。
> **硬边界：docs-only。** 不改 `src/**`、`tests/**`、`Cargo.toml`、`Cargo.lock`、`config.toml.example`、`migrations/**`、
> `python/**`、`scripts/**`、`deploy/**`；不改冻结 `docs/milestones/**/handoff.md`、既有 `docs/evidence/*` 行、
> `docs/agent-questions.md`；不重写 M21 历史原文；不实现 `valid_price` helper 重构（仅 P2 登记）；不 ssh、不部署、不 push；
> 编辑只用 Claude Code `Edit`/`Write`（根 CLAUDE.md §6.15）。
> 开发理论：Linus 工程规范（三问/五层分解/简洁/零破坏）+ 马列毛方法论（实事求是、以 git 事实为准、反对本本主义）。

## 0. 背景与目标

「代码基线 `ebbd4c7`；其后仅 docs-only 提交」在 M16–M20 合入后已失真。核对 `git log ebbd4c7..HEAD -- src tests Cargo.toml Cargo.lock`：
M16–M20 五个代码里程碑均已合并，最新改码提交是 `813de0a`（M18 修复；merge `67437b7`）；之后 `31adab8`/`dda4e1b`/`edfd1d1` 为 docs-only。

**方案（Linus：消除陈旧基准 + 给可复跑校验）**：
1. 统一口径（`docs/index.md`、`PLAN.md`、`docs/truth-inventory-20261231.md`；`README.md` 由 main 同步）：
   「代码基线 `813de0a`（M18 修复；merge `67437b7`）；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；
   校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` 状态」
2. `docs/index.md`：第 3 行改基线 + 校验命令；§0 规则 6 加示例 + 一句「M16–M20 合并后基线更新为 `813de0a`，见 M22/M23 注记」；索引表同步 README/PLAN/本页/truth-inventory/`TODO-M23.md`；§4 变更记录加 M23。
3. `docs/truth-inventory-20261231.md`：头部/清单行同步（README/PLAN v0.22/docs/index/`TODO-M23.md`）；§4 加 M23。
4. `PLAN.md`：头部 `last_verified` 改 `813de0a` 口径；v0.22 版本块 + M23 表行/§ M23 节 + M22 一行注记 + §5/§6/§7 + P2 观察项注记（`valid_price` helper，不实现）；M21 历史原文保留不改。
5. `README.md`（main 用 Edit 写入；plan 只读核对、不改）：顶部 `last_verified` 改同口径 + 状态行 `PLAN.md` v0.22 / M23。
6. `TODO-M23.md`（本文件）。

## 1. 影响文件

- **影响文件**:
  - `docs/index.md`
  - `docs/truth-inventory-20261231.md`
  - `PLAN.md`
  - `TODO-M23.md`
  - `README.md`（仅 main 用 Edit 同步；plan 只读核对；若 main 单独提交则不入本 M commit）
  - `docs/evidence/M23.jsonl`

> 不改 `src/**`、`tests/**`、`Cargo.*`、`config.toml.example`、`migrations/**`、`python/**`、`scripts/**`、`deploy/**`、
> `docs/milestones/**`、既有 `docs/evidence/*` 行、`docs/agent-questions.md`、其它权威文档带日期的核对快照；不删文件、不物理搬家。

## 2. 任务

- [ ] **T1 README 核对（main Edit）**：`README.md:3` 基线改 `813de0a`（M18 修复；merge `67437b7`）+ 校验命令；状态行 `PLAN.md` v0.22 + `M23 = 代码基线校正（docs-only）`；无 `ebbd4c7` 现行口径残留。
- [ ] **T2 docs/index.md**：第 3 行基线 + §0 规则 6 示例 + 真源表/变更记录同步；全部链接目标存在。
- [ ] **T3 truth-inventory + PLAN + TODO-M23**：`docs/truth-inventory-20261231.md` 头部与清单行同步；`PLAN.md` v0.22（头部/版本/M23 行+节/§5/§6/§7/P2 注记/M22 注记）；本文件。
- [ ] **T4 校验与提交**：`scope_check(M23)` PASS；只读 docs 自检 `evidence_run` exit 0；`git diff --check` exit 0；`milestone_accept` → `commit_request` 报 main 批 → `commit`（不 push）→ 报 sha。

## 3. 验收标准

- [x] `PLAN.md:3` 与 `docs/index.md:3` 均含「代码基线 `813de0a`（M18 修复；merge `67437b7`）；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准」；校验含 `git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` 状态；`docs/index.md` §0 规则 6 含示例与「M16–M20 合并后基线更新为 `813de0a`，见 M22/M23 注记」。
- [x] `git log --oneline 813de0a..HEAD -- src tests Cargo.toml Cargo.lock` 为空；M21 历史原文（`PLAN.md` M21 节/§6 第 10 条/§7 v0.20 行等）未改。
- [x] `docs/index.md` 索引表含 `TODO-M23.md`；`docs/truth-inventory-20261231.md` 同步；全部链接目标存在。
- [x] `PLAN.md` v0.22 含 M23 表行 + § M23 节 + 变更记录 + P2 观察项注记（`valid_price` helper，不实现）；`TODO-M23.md` 存在。
- [x] 无代码/测试/配置/schema/DDL 改动；未改冻结 handoff 与既有 evidence 行；`scope_check(M23)` PASS 且改动仅影响文件；只读自检 + `git diff --check` exit 0（`evidence_run` 记录）；不 ssh/不部署/不 push；编辑均经 Edit/Write（§6.15）。

- **测试命令**：只读 docs 自检（`evidence_run`，不写文件）：
  ```sh
  set -e
  grep -q '代码基线 `813de0a`（M18 修复；merge `67437b7`）；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准' PLAN.md
  grep -q '代码基线 `813de0a`（M18 修复；merge `67437b7`）；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准' docs/index.md
  grep -q '代码基线 `813de0a`（M18 修复；merge `67437b7`）；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准' docs/truth-inventory-20261231.md
  grep -q 'git log --oneline <base>\.\.HEAD -- src tests Cargo\.toml Cargo\.lock' PLAN.md
  grep -q 'git log --oneline <base>\.\.HEAD -- src tests Cargo\.toml Cargo\.lock' docs/index.md
  grep -q 'M16–M20 合并后基线更新为 `813de0a`，见 M22/M23 注记' docs/index.md
  test -z "$(git log --oneline 813de0a..HEAD -- src tests Cargo.toml Cargo.lock)"
  grep -q 'TODO-M23.md' docs/index.md
  grep -q '^| M23 |' PLAN.md
  grep -q '^### M23 —' PLAN.md
  grep -q 'valid_price' PLAN.md
  for p in $(grep -oE '\]\([^)#]+\)' docs/index.md | sed -E 's/^\]\((.*)\)$/\1/'); do
    case "$p" in ../*) t=${p#../};; *) t="docs/$p";; esac
    test -e "$t" || { echo "MISSING_LINK $t"; exit 1; }
  done
  echo DOCS_M23_OK
  ```
- **回归命令**：`git diff --check && echo DOCS_M23_DIFF_OK`（docs-only：不跑 cargo）。

## 4. 证据要求

```text
evidence_run(repo="stock_a_spider", milestone="M23", command="<§3 测试命令>")
evidence_run(repo="stock_a_spider", milestone="M23", command="git diff --check && echo DOCS_M23_DIFF_OK")
```

## 5. 兼容性与回滚

- 纯文档修订；无代码/配置/数据/运行时影响。回滚：revert 本 M 提交。
- 不部署；不 push。

## 6. 提交与交付

- `commit_request(repo="stock_a_spider", milestone="M23", files=[...])` → main 批准 → `commit`（不 push）。
- 报 main：approval id + commit SHA；`README.md` 由 main 用 Edit 同步（精确替换文本）：
  - `README.md:3` 旧：`> **last_verified: 2027-01-01（代码基线 \`ebbd4c7\`；其后仅 docs-only 提交，HEAD 以 \`git log -1\` 为准；校验：\`git rev-parse HEAD\` + \`PLAN.md\` 状态；本块 main 侧按 M21 HEAD-agnostic 口径同步）**`
  - `README.md:3` 新：`> **last_verified: 2027-01-01（代码基线 \`813de0a\`（M18 修复；merge \`67437b7\`）；其后仅 docs-only 提交，HEAD 以 \`git log -1\` 为准；校验：\`git rev-parse HEAD\` + \`git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock\`（应为空）+ \`PLAN.md\` 状态；本块 main 侧按 M21/M23 HEAD-agnostic 口径同步）**`
  - `README.md:5` 状态行最小同步：`PLAN.md` v0.21 → v0.22；`M16–M20 = 代码自审 P0/P1 修复（TDD；M16 SHM epoch 已合入，其余按 PLAN 状态）` → `M16–M20 = 代码自审 P0/P1 修复（TDD；已提交/合并，最新改码 813de0a / merge 67437b7）`；末尾追加 `M23 = 代码基线校正（docs-only）。`

## 验收记录

- 2026-12-31T22:40:07.076Z **通过** by plan — head edfd1d1d (dirty) (force)
  - 依据: cd /Users/jasxu/Documents/trade_system/stock_a_spider && git diff --check && echo DOCS_M23_DIFF_OK (exit 0)
  - 说明: docs-only（tdd:false；force 沿用 M21/M22 docs-only 流程：plan 直接写文档无 claim/complete）：E1 docs 自检 exit 0（PLAN/docs/index/truth-inventory 基线统一为 813de0a（M18 修复；merge 67437b7）+ 校验命令 + index §0 规则 6 示例；git log 813de0a..HEAD -- src tests Cargo.toml Cargo.lock 为空；index 链接全部存在；M23 行/节 + valid_price P2 注记）、E2 git diff --check exit 0；scope_check(M23) PASS；仅 docs-only 改动（PLAN.md/docs/index.md/docs/truth-inventory-20261231.md/TODO-M23.md/docs/evidence/M23.jsonl），无代码/测试/配置/DDL；M21 历史原文保留；README.md 顶部块因 plan ACL 不可写，待 main 用 Edit 同步（精确文本见 TODO-M23.md §6）；不 push/不 ssh。
  - force: true（跳过状态/证据检查；原因见说明）

