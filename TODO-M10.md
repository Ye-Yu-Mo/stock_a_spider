---
status: planned
tdd: false
phase: P3
---

# TODO-M10: `klines` TW 1m 覆盖/部分索引（ops DDL）+ TW 1m `pg_retention` 清理链路核实

> 对应 PLAN：`PLAN.md` § M10（v0.10，2026-12-23 草案）　状态：**草案（待 main/用户/ops 确认后开工）**
> 决策依据：D173 / Q-root-129（用户已批准 Q-console-030 选项 B：「从根因上解决，不要治标不治本」）；
> 设计/DDL/EXPLAIN/风险/ops 执行单：`docs/klines-tw-1m-index.md`
> 执行：`plan@stock_a_spider`（文档/方案）+ `ops@infra`（所有远端只读/DDL/清理，走 `ops_request → 用户批准 → ops_apply`）
> 边界：**当前只读/方案阶段**；不改 schema、不执行 DDL、不改代码、不部署、不 push；
> 不改 console 接口字段/超时语义、不加 expected；不改 `retention_days`（7 天）；不改 `migrations/0001_init.sql`。
> 窗口：P4 高 IO 结束且 ≥13:35 CST（05:35Z）后的低峰；避开 05:55–06:10Z（TW 1m 重建）、07:00Z（A 股 finalize）、
> 09:40–10:25Z（archive_daily + pg_retention）。

### 影响文件

- **影响文件**:
  - `docs/klines-tw-1m-index.md`
  - `docs/sql/0002_klines_tw_1m_idx.sql`
  - `docs/sql/0002_klines_tw_1m_idx_rollback.sql`
  - `PLAN.md`
  - `TODO-M10.md`

> 本 M 不改 `src/**`、`tests/**`、`Cargo.toml`、`config.toml.example`、`migrations/**`。
> （未来若 ops 应用后补幂等 `migrations/` 守卫，另起小项并由 plan 明确范围后再改。）

## 1. 任务（T 编号）

- [ ] **T1（plan，本次已完成草案）**：DDL 草案 + EXPLAIN 对比（现状 PK/idx_klines_ts vs 候选覆盖/部分索引）
  + 覆盖 vs 部分推荐（推荐部分覆盖 `idx_klines_tw_1m_ts_code` = `(market, period, ts) INCLUDE (code)
  WHERE market='tw' AND period='1m'`）+ 迁移/回滚/锁/耗时/IO 评估 → `docs/klines-tw-1m-index.md`、
  `docs/sql/0002_klines_tw_1m_idx.sql`、`docs/sql/0002_klines_tw_1m_idx_rollback.sql`。
- [ ] **T2（ops，只读 precheck，可先做）**：`docs/klines-tw-1m-index.md` §7.0 的只读 SQL（`pg_indexes`、
  heap/indexes/total size、reltuples/dead、无长事务）+ §7.1 低峰基线 `EXPLAIN (ANALYZE, BUFFERS)`；
  同时读 `~/bin/pg_retention_daily.sh` 实际参数与解析 `pg_retention.log` 中最近 `klines:1m:tw` 的
  `status/skipped_reason/deleted`（§8.1 脚本），回传证据。
- [ ] **T3（ops，DDL 应用 + 验证）**：`ops_request`（target/command/reason/rollback 指向 §7）获批后在低峰窗口
  `psql -X -v ON_ERROR_STOP=1 -d "$PG_DSN" -f docs/sql/0002_klines_tw_1m_idx.sql`；验证 `indisvalid=true`、
  `EXPLAIN` 走 `Index Only Scan using idx_klines_tw_1m_ts_code` 无 Seq Scan、Execution Time 低负载 <0.2 s；
  `/api/v2/ops` 的 `tw_intraday` row `latest` 非空无超时、下一 selfcheck tick `fresh_tw_intraday` ok。
  失败则先跑 §7.5 回滚（清 INVALID 残留）再上报。
- [ ] **T4（ops，TW 1m 保留清理）**：同一低峰窗口先只读
  `pg_retention.py --tables klines:1m:tw --verify-only --json`；全 `verified` 才按 §8.2 清理
  （若日志证明每日 timer 已在正常删则只记录；否则 scoped `--apply --tables klines:1m:tw --start … --end …`
  + 独立 `--status-file`）；复核 `count/min(ts)/max(ts)`。任何 `verify_failed/missing_unit/failed` 停止并上报。
- [ ] **T5（plan，收口）**：回填执行结果与 after EXPLAIN/耗时证据到 `docs/klines-tw-1m-index.md`；
  评估受控定期 apply 加固（§8.3，先方案报批）；如需要，另开守卫迁移小项（此时才允许碰 `migrations/`）。

## 验收标准

- [ ] `scope_check(M10)` PASS（仅 docs/PLAN/TODO 文件；无源码/迁移改动）。
- [ ] ops 证据：索引 `indisvalid=true`、EXPLAIN 对比（before/after 计划与耗时）、`/api/v2/ops` `tw_intraday`
      非空且无 `psql 查询超过 5 s`、下一 selfcheck tick ok、`klines:1m:tw` retention verify/apply 结果。
- [ ] 回滚路径已记录且与正向脚本对称（`DROP INDEX CONCURRENTLY IF EXISTS`）。
- [ ] 若 ops 应用失败/窗口不可用：不改变 schema，保持基线，记录并重新排窗。
