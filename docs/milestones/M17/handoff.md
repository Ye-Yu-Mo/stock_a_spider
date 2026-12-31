# TDD Handoff — M17

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M17
- repo: stock_a_spider
- red evidence: E6
- verify command: `cargo fmt --all -- --check && echo FMT_OK`
- created: 2026-12-31T18:37:20.811Z
- updated: 2026-12-31T18:37:20.811Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| 周一 `finalize_day(周一零点)` 不含 W1 bar，只收 M1/D1 等归属当日 bar；W1 bar 保持 active 且数据未被早收/覆盖。 | M17-A1 | tests/kline_finalize.rs |
| 周二样本更新同一 W1；下周一 rollover 才收上周 W1（`ts=上周一`，含整周数据）。 | M17-A2 | tests/kline_finalize.rs |
| Month1 在 1 号 finalize 不被早收；下月首个样本 rollover 才收上月 Month1。 | M17-A3 | tests/kline_finalize.rs |
| 只配 `[W1]`/`[Month1]` 时 `finalize_day` 返回空且当日 `closed_days` 标记生效（同日样本被忽略）；`finalize_all` 仍收全部。 | M17-A4 | tests/kline_finalize.rs |
| D1 与 intraday 收口语义不变；无其它源码/文档改动；`git diff` 仅影响文件；编辑来源合规（§6.15）。 | M17-A5 | tests/kline_finalize.rs |
| 回归命令 exit 0；`scope_check(M17)` PASS；不 push。 | M17-A6 | tests/kline_finalize.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/kline_finalize.rs | 76a47d2d5b64885a2dd0ad230177a7f47bfff1b22f83fdb9d502a06f6188994d |

## 未决问题

- Q-stock_a_spider-M17-001 [answered]: M17 green 已实现（src/kline.rs 的 finalize_day_with_symbols：due 判据加周期过滤 + closed_days 覆盖 self.bars 全部标的）；E2 `cargo test --locked --test kline_finalize` 5/5 通过（E2 exi

## 已接受的变更

- (none)
