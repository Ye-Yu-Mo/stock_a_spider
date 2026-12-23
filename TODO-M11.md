---
sha: 53b6ce395e360a9d62a4f3d3dfd4482b75090dac
status: accepted
tdd: false
phase: P3
---

# TODO-M11: CI harness 修复（`__pycache__` 脏树 + macOS PEP 668 duckdb 安装）

> 对应 PLAN：`PLAN.md` § M11（v0.13，2026-12-23）
> 依据：CI run 50806495597（head `fbe0358`，2026-12-21T13:02Z）triage + main 授权（msg-20261223-465511-f1ut，12-23 13:41 CST）。
> 执行者：`todo@stock_a_spider`（lane `stock_a_spider-M11`）→ plan 验收 → commit_request。**不 push、不部署。**
> 边界：只改 `.gitignore` 与 `.github/workflows/ci.yml`（可选 `CHANGELOG.md` 说明）；不改 `src/**`、`tests/**`、
> `Cargo.*`、`migrations/**`、`config.toml.example`；不改任何运行参数/业务逻辑；不改 `release.yml`。

### 影响文件

- **影响文件**:
  - `.gitignore`
  - `.github/workflows/ci.yml`

## 1. 根因（只读 triage，已确认）

1. **ubuntu `Verify package`（exit 101）**：`cargo package --locked`（ci.yml:51）报「3 files in the working directory
   contain changes that were not yet committed」：`python/__pycache__/trade_cn_shm.cpython-314.pyc`、
   `tests/python/__pycache__/test_trade_cn_book_recorder.cpython-314.pyc`、
   `tests/python/__pycache__/test_trade_cn_shm.cpython-314.pyc`。根因：前一步
   `python3 -m unittest discover -s tests/python -p 'test_*.py' -v`（ci.yml:45）生成 `__pycache__`，
   而仓 `.gitignore` 仅有 `/target`、`/config.toml`，未忽略 `__pycache__/`/`*.pyc`。
2. **macos `Install duckdb`（exit 1）**：`python3 -m pip install duckdb`（ci.yml:42）报
   `error: externally-managed-environment`（PEP 668，macOS runner 的 Homebrew Python）；后续步骤全部 skip。
3. `PostgreSQL integration tests` job success；rerun 同一 commit 会复现，需要新 commit 修复。

## 2. 任务（T 编号）

- [ ] **T1**：`.gitignore` 追加 `__pycache__/` 与 `*.pyc`（保留现有 `/target`、`/config.toml`；一行或分组均可）。
- [ ] **T2**：`.github/workflows/ci.yml` 的 Python 测试步骤加 `PYTHONDONTWRITEBYTECODE: 1`（或 `python3 -B`），
  与 T1 双保险；duckdb 安装改用 venv（例如 `python3 -m venv .venv-ci && .venv-ci/bin/python -m pip install duckdb`，
  测试用 `.venv-ci/bin/python`）或 `actions/setup-python`（`python-version` 明确）；**不要**用 `--break-system-packages`。
  Ubuntu 与 macOS 两矩阵运行器都要能装 duckdb 并跑 `tests/python`；`cargo package --locked` 步骤保持不变
  （不得改为 `--allow-dirty`）。
- [ ] **T3（本地验证）**：在干净树（或提交前 clean 拷贝）验证：
  a) 运行 Python unittest 步骤后 `git status --porcelain` 无 `__pycache__`/`.pyc` 残留；
  b) `cargo package --locked` exit 0（干净树）；c) 现有 `cargo test --locked --all-targets` 不回归；
  d) 校验 `ci.yml` YAML 语法（如 `python3 -c "import yaml,sys; yaml.safe_load(open('.github/workflows/ci.yml'))"` 或等价只读检查）。
  证据入 `docs/evidence/M11.jsonl`（evidence_run）。
- [ ] **T4**：`scope_check(M11)` PASS → `milestone_complete` → plan 验收 → todo 提 `commit_request`。

## 验收标准

- [x] `.gitignore` 忽略 `__pycache__/` 与 `*.pyc`；`ci.yml` Python 步骤不写字节码（或等效）且 macOS/ubuntu 均可安装 duckdb；
- [x] 本地验证证据：干净树 `cargo package --locked` exit 0、Python 测试后无未跟踪产物、`cargo test` 不回归；
- [x] 无业务源码/依赖版本/运行参数改动；`scope_check(M11)` PASS；提交经用户/main 批准，**不 push**。

## 验收记录

- 2026-12-23T06:03:53.719Z **通过** by plan — head 53b6ce39 (dirty)
  - 依据: cd /tmp/m11-clean && python3 -m venv .venv-ci && .venv-ci/bin/python -m pip install -q duckdb && PYTHONDONTWRITEBYTECODE=1 .venv-ci/bin/python -m unittest discover -s tests/python -p 'test_*.py' -v && echo CI_PY_VENV_OK (exit 0)
  - 说明: 验收通过：lane diff 仅 .gitignore（__pycache__/、*.pyc、.venv-ci/）与 ci.yml（venv 安装 duckdb、unittest 步骤 PYTHONDONTWRITEBYTECODE=1）；未改 cargo package --locked、无 --allow-dirty/--break-system-packages；YAML 语法已复核；证据 E1–E5 齐全（unittest 28 OK 无残留、干净拷贝 package exit 0、cargo test exit 0、macOS venv CI 同款命令 OK）。请 todo 提交 commit_request。 注意：最新证据之后工作区又发生了变化，建议重新跑 evidence_run。

