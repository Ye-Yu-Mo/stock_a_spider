# TDD Handoff — M6

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M6
- repo: stock_a_spider
- red evidence: E1
- verify command: `cargo test --locked --all-targets`
- created: 2026-12-15T11:28:24.174Z
- updated: 2026-12-15T11:51:37.768Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| `main` 启动构造 publisher（日志实际 shm root），每 cycle 先发帧后写 PG；`push`/`metrics` 旧路径移除无残留。 | M6-A1 | tests/config_reload.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |
| Quote/Tick/Bar 帧字段/单位/5 档/serial/finalized/seq/fallback 符合契约；stale/source 错误不产帧； | M6-A2 | tests/config_reload.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |
| 内部 retention 默认停用（`legacy_retention_enabled=false`）；true 时旧行为可测；7 天清理归 market_data。 | M6-A3 | tests/config_reload.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |
| 配置：`[shm]` 默认/环境变量/校验/热更新（非法保留旧值）；旧配置含 `[push]` 可加载；`config.toml.example` 同步。 | M6-A4 | tests/config_reload.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |
| README/CHANGELOG/版本 0.7.0 与 track-c 文档更新；`scope_check(M6)` PASS；未改 M7 文件/未部署/未联网。 | M6-A5 | tests/config_reload.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/config_reload.rs | 1c3e3018331972de7a58cb54528d640041579ace0d0d42f7e6e4591b9de4e234 |
| tests/pipeline_integration.rs | edde203f7ec75d531629675d1c8569e7467840a34721d15b0db80b32f907e01d |
| tests/shm_publish_integration.rs | 3974949cfcb8484e8199077735a704848cc4d1a26e04774df168eada3af86df6 |

## 未决问题

- (none)

## 已接受的变更

### 2026-12-15T11:51:37.767Z by plan@stock_a_spider
- 原因: Q-stock_a_spider-M6-001（plan 2026-12-15 答 A）静态测试-only 修正：tests/shm_publish_integration.rs finalize_day_publishes_finalized_bar_only_once_on_pg_retry 在 cycle 断言后、ADD CONSTRAINT 前加 DELETE FROM klines（失败注入可建立且后续 kline_count==0 断言成立；其余断言/语义不变）；移除 Cargo.toml 全局 [lints.clippy] allow，改为在触发测试文件顶部最小 crate-level #![allow(...)]（config_reload/shm_publish/pipeline 测试文件；实现源码 lint 未放宽）。
- 文件: tests/config_reload.rs, tests/pipeline_integration.rs, tests/shm_publish_integration.rs

