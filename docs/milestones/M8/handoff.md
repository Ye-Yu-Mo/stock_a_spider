# TDD Handoff — M8

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M8
- repo: stock_a_spider
- red evidence: E2
- verify command: `cargo test --locked --all-targets`
- created: 2026-12-22T03:39:56.563Z
- updated: 2026-12-22T03:39:56.563Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| T1：`CycleProgress`/`TimeoutReport`/`CyclePhase`/`run_cycle_until`/`progress()` + `src/metrics.rs`（`CycleMetrics`/`TimeoutMetrics`/`write_atomic`）+ `metrics_path` 配置/环境变量/热更新 + main 结构化 `cycle 超时` WARN 与每轮写指标文件（fail-open）。 | M8-A1 | tests/config_reload.rs, tests/cycle_metrics.rs, tests/cycle_timeout.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |
| T3：协作停止（标的边界 0 gap）+ 硬取消语义（fetch 0 gap；persist 在途 1 gap，记录 inflight code，不补造/不重放/不双写）；`docs/a-online-frame-contract.md` §5/§8 澄清取消语义（不改已签核字段号）。 | M8-A2 | tests/config_reload.rs, tests/cycle_metrics.rs, tests/cycle_timeout.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |
| T4：`docs/a-online-s2-close-checklist.md` 口径（plan 同步；todo 负责 README/CHANGELOG）。 | M8-A3 | tests/config_reload.rs, tests/cycle_metrics.rs, tests/cycle_timeout.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |
| 文档：`docs/a-online-activation.md` §S2 已知缺陷引用 M8 状态；`docs/a-online-track-c.md` 取消语义；`config.toml.example`、`README.md`、`CHANGELOG.md`（版本号由 todo 按既有惯例，例 0.7.1；不 push、不打 tag 除非 main 指示）。 | M8-A4 | tests/config_reload.rs, tests/cycle_metrics.rs, tests/cycle_timeout.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |
| 证据：`docs/evidence/M8.jsonl`（test 用 `evidence_run` 记录）；`scope_check(M8)` PASS。 | M8-A5 | tests/config_reload.rs, tests/cycle_metrics.rs, tests/cycle_timeout.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/config_reload.rs | b53593e0cd84ae321696090d57a1b207e6fe92c5591092feae327e2b2b5c5737 |
| tests/cycle_metrics.rs | c19101305854b2a04d293ffaf00dea04003e2f1d1d432fe5743f0d68304311d8 |
| tests/cycle_timeout.rs | 79ff05ce38a506fd7ddea51166eb7495753c0ddfed4934db9cbda4af003bfea7 |
| tests/pipeline_integration.rs | edde203f7ec75d531629675d1c8569e7467840a34721d15b0db80b32f907e01d |
| tests/shm_publish_integration.rs | 3974949cfcb8484e8199077735a704848cc4d1a26e04774df168eada3af86df6 |

## 未决问题

- (none)

## 已接受的变更

- (none)
