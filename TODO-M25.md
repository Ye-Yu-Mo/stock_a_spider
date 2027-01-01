---
sha: 83f2d45586e2190f97b469f60b8136adc64487d8
tdd: false
phase: P3
status: accepted
---

# TODO-M25: 文档基线收口（docs-only；audit draw `20270101T074029Z-0081fb` FAIL-1）

> 对应 PLAN：`PLAN.md` § M25（v0.25，2027-01-01）
> 来源：audit draw `20270101T074029Z-0081fb` FAIL-1（data-main 自审）；data-main 2027-01-01 派单（plan@stock_a_spider）。
> 事实（git 只读复核）：
> - M24 已合并（lane commit `88e10a9d` → merge `65f72f43` → 收口 `5e1bd53`）；
> - `PLAN.md:3` 已为 v0.24 代码基线 `65f72f43`（M24 merge；`git log --oneline 65f72f43..HEAD -- src tests Cargo.toml Cargo.lock` 为空）；
> - `README.md:3` 已由 main 更新为 `65f72f43`/PLAN v0.24（commit `83f2d45`；
>   `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock` = `65f72f4`，plain `git log -1 --format=%h -- src tests Cargo.toml Cargo.lock` = `88e10a9`，即 lane 内非合并提交）；
> - 但 `docs/index.md:3` 仍写「代码基线 `813de0a`（M18 修复；merge `67437b7`）」与「`PLAN.md` M1–M23 状态」，且三处（README:3/docs/index:3/PLAN:3）缺收口只读 grep 断言。
> 执行者：`plan@stock_a_spider`（docs-only，`tdd: false`）；`README.md` 不在 plan ACL（已由 main 改好 `83f2d45`，勿动）。
> 验收：main@data；`commit_request` → main 批准 → `commit`（不 push）。
> **硬边界：docs-only。** 不改 `src/**`、`tests/**`、`Cargo.toml`、`Cargo.lock`、`config.toml.example`、`migrations/**`、
> `python/**`、`scripts/**`、`deploy/**`；不改 `README.md`；不改冻结 `docs/milestones/**/handoff.md`、既有 `docs/evidence/*` 行、
> `docs/agent-questions.md`；不重写 M21/M23/M24 历史原文（仅加一句 M25 注记）；不 ssh、不部署、不 push；
> 编辑只用 Claude Code `Edit`/`Write`（根 CLAUDE.md §6.15）。
> 开发理论：Linus 工程规范（三问/好品味/零破坏）+ 马列毛方法论（实事求是、以 git 事实为准、反对本本主义）。

## 0. 背景与目标

`docs/index.md:3` 的基线停留在 M23（`813de0a` / M1–M23 状态），与 README:3/PLAN:3（`65f72f43` / M1–M24+）漂移；三处基线没有机器可查的收口断言，导致每次合并后靠手写同步、必然再漂移。

**方案（Linus：单一基线真源 + 可复跑断言，消除三处手写漂移）**：
1. `docs/index.md:3` 改：
   「代码基线 `65f72f43`（M24 merge；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` M1–M25 状态）」。
2. `docs/index.md` §0 规则 6 加 M24 注记；新增规则 10「收口自检只读 grep 断言」：
   三处（`README.md:3`/`docs/index.md:3`/`PLAN.md:3`）代码基线一致且等于 main 第一父链上最近非 docs-only 提交 sha
   （`git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`；经 lane merge 合入的代码，plain `git log -1 --format=%h -- src tests Cargo.toml Cargo.lock`
   会取到 lane 内非合并提交 `88e10a9`，main 代码基线是 merge `65f72f43`，故必须带 `--first-parent`）；收口时 grep 核验，不一致阻断/回填；evidence 落一条真实 grep 断言命令 exit 0。
3. `docs/truth-inventory-20261231.md`：头部/清单行同步（README/PLAN/docs/index/TODO-M24/TODO-M25）+ §4 变更记录。
4. `PLAN.md`：v0.25 头/版本块 + M25 表行/§ M25 节 + §5/§6/§7 + M24 一行 M25 注记；`TODO-M25.md`（本文件）；`docs/evidence/M25.jsonl`。

## 1. 影响文件

- **影响文件**:
  - `docs/index.md`
  - `docs/truth-inventory-20261231.md`
  - `PLAN.md`
  - `TODO-M25.md`
  - `docs/evidence/M25.jsonl`

> 不改 `README.md`（不在 plan ACL；main 已改好 `83f2d45`，plan 只读核对）、`src/**`、`tests/**`、`Cargo.*`、`config.toml.example`、
> `migrations/**`、`python/**`、`scripts/**`、`deploy/**`、`docs/milestones/**`、既有 `docs/evidence/*` 行、`docs/agent-questions.md`；
> 不删文件、不物理搬家。

## 2. 任务

- [x] **T1 docs/index.md**：第 3 行基线同步为 `65f72f43`（M24 merge）+ `PLAN.md` M1–M25 状态；§0 规则 6 加 M24 注记；新增 §0 规则 10「收口自检只读 grep 断言」；真源表同步 README/PLAN/本页/truth-inventory/`TODO-M25.md`/`TODO-M24.md`；§4 变更记录 + M25。
- [x] **T2 truth-inventory**：头部 last_verified/执行行同步；清单行 README/PLAN/docs/index 更新 + 新增 `TODO-M24.md`/`TODO-M25.md` 行；§4 变更记录 + M24 收口/M25。
- [x] **T3 PLAN + TODO-M25**：v0.25 头（line 3）+ v0.25 版本块；M25 表行 + § M25 节；§5 第 17 条、§6 第 15 条、§7 v0.25 行；M24 节加一行 M25 注记；本文件。
- [x] **T4 校验与提交**：只读 grep 断言 `evidence_run` exit 0（E1）+ `git diff --check` exit 0（E2）+ 无代码改动断言（E3）；`scope_check(M25)` PASS；`milestone_accept` → `commit_request` 报 main 批 → `commit`（不 push）→ 报 sha + clean。

## 3. 验收标准

- [x] 三处（`README.md:3`/`docs/index.md:3`/`PLAN.md:3`）代码基线一致（`65f72f43`）且前缀等值于 `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`（`65f72f4`）。
- [x] `git log --oneline 65f72f43..HEAD -- src tests Cargo.toml Cargo.lock` 为空。
- [x] `docs/index.md` §0 规则 10 存在并含断言命令 `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`；§0 规则 6 含 M24 注记；索引表含 `TODO-M25.md`、`TODO-M24.md`，全部链接目标存在。
- [x] `PLAN.md` 含 v0.25 / `| M25 |` 行 / `### M25 —` 节 / §5 第 17 条 / §6 第 15 条 / §7 v0.25 行 / M24 节 M25 注记；`TODO-M25.md` 存在（`tdd: false`）。
- [x] M21/M23/M24 历史原文未改（仅加 M25 注记：M24 合并后基线 `65f72f43`）；`README.md` 未改（main 83f2d45 已同步）。
- [x] 无代码/测试/配置/schema/DDL 改动；未动冻结 handoff 与既有 evidence 行；`scope_check(M25)` PASS 且改动仅影响文件；只读 grep 断言 + `git diff --check` exit 0（`evidence_run` 记录）；不 ssh/不部署/不 push；编辑均经 Edit/Write（§6.15）。

- **测试命令**（只读 grep 断言；`evidence_run` 记录命令与输出）：
  ```sh
  set -e
  BASE=$(git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock)
  test -n "$BASE"
  extract() { sed -n '3p' "$1" | grep -oE '(代码基线|baseline 更新为) `[0-9a-f]{7,40}`' | head -1 | grep -oE '[0-9a-f]{7,40}'; }
  R=$(extract README.md); I=$(extract docs/index.md); P=$(extract PLAN.md)
  echo "base_git=$BASE readme=$R index=$I plan=$P"
  test -n "$R" && test "$R" = "$I" && test "$R" = "$P"
  case "$R" in "$BASE"*) ;; *) echo "BASELINE_MISMATCH"; exit 1;; esac
  grep -q '收口自检只读 grep 断言' docs/index.md
  grep -q 'git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock' docs/index.md
  grep -q 'TODO-M25.md' docs/index.md
  grep -q 'TODO-M24.md' docs/index.md
  grep -q '^| M25 |' PLAN.md
  grep -q '^### M25 —' PLAN.md
  grep -q 'v0.25' PLAN.md
  test -z "$(git log --oneline "$BASE..HEAD" -- src tests Cargo.toml Cargo.lock)"
  for p in $(grep -oE '\]\([^)#]+\)' docs/index.md | sed -E 's/^\]\((.*)\)$/\1/'); do
    case "$p" in ../*) t=${p#../};; *) t="docs/$p";; esac
    test -e "$t" || { echo "MISSING_LINK $t"; exit 1; }
  done
  echo DOCS_M25_OK
  ```
- **回归命令**：`git diff --check && echo DOCS_M25_DIFF_OK`（docs-only：不跑 cargo）；`test -z "$(git diff --name-only -- src tests Cargo.toml Cargo.lock config.toml.example migrations python scripts deploy)" && echo NO_CODE_CHANGES`。

## 4. 证据要求

```text
evidence_run(repo="stock_a_spider", milestone="M25", command="<§3 测试命令>")
evidence_run(repo="stock_a_spider", milestone="M25", command="git diff --check && echo DOCS_M25_DIFF_OK")
evidence_run(repo="stock_a_spider", milestone="M25", command="test -z \"$(git diff --name-only -- src tests Cargo.toml Cargo.lock config.toml.example migrations python scripts deploy)\" && echo NO_CODE_CHANGES")
```

## 5. 兼容性与回滚

- 纯文档修订；无代码/配置/数据/运行时影响。回滚：revert 本 M 提交。
- 不部署；不 push。

## 6. 提交与交付

- `commit_request(repo="stock_a_spider", milestone="M25", files=["docs/index.md", "docs/truth-inventory-20261231.md", "PLAN.md", "TODO-M25.md", "docs/evidence/M25.jsonl"])` → main 批准 → `commit`（不 push）。
- 报 main：approval id + commit SHA + 工作区 clean；`README.md` 未改（main 已于 83f2d45 同步 `65f72f43`/PLAN v0.24，plan 只读核对通过）。
- 注记：收口断言命令采用 `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`（= `65f72f4`）；plain 命令（无 `--first-parent`）在 lane merge 后返回 lane 内非合并提交 `88e10a9`，与三处文档的 `65f72f43` 不同，不能直接等值比较；已在 `docs/index.md` §0 规则 10 与本 TODO 写明原因。

## 验收记录

- 2027-01-01T07:47:30.151Z **通过** by plan — head 83f2d455 (dirty) (force)
  - 依据: test -z "$(git diff --name-only -- src tests Cargo.toml Cargo.lock config.toml.example migrations python scripts deploy)" && test -z "$(git diff --name-only -- README.md docs/milestones)" && echo NO_CODE_CHANGES (exit 0)
  - 说明: docs-only（tdd:false；force 沿用 M21/M22/M23 docs-only 流程：plan 直接写文档无 claim/complete）。E1 真实 grep 断言 exit 0（base_git=65f72f4/readme=65f72f43/index=65f72f43/plan=65f72f43 + DOCS_M25_OK；git log 65f72f43..HEAD -- src tests Cargo.toml Cargo.lock 为空；docs/index 链接全部存在）、E2 git diff --check exit 0、E3 无代码/README/milestones 改动 exit 0；scope_check(M25) PASS；仅改 docs/index.md、docs/truth-inventory-20261231.md、PLAN.md、TODO-M25.md、docs/evidence/M25.jsonl；M21/M23/M24 历史原文保留（仅加 M25 注记 M24 合并后基线 65f72f43）；README.md 未改（main 已于 83f2d45 同步）；不 push/不 ssh。
  - force: true（跳过状态/证据检查；原因见说明）

