---
status: planned
tdd: false
phase: P3
---

# TODO-M10: `klines` TW 1m 索引重评（**P2 暂缓**）+ TW 1m `pg_retention` 清理链路核实

> 对应 PLAN：`PLAN.md` § M10（v0.11，2026-12-23 草案 v2，按 plan@infra 复核修订）
> 决策依据：D173 / Q-root-129（用户批准 Q-console-030 选项 B）；复核：`infra/docs/d173-p2-klines-index-review-20261223.md`
> 设计/实测/分支/ops 执行单：`docs/klines-tw-1m-index.md`
> 执行：`plan@stock_a_spider`（文档/方案）+ `ops@infra`（所有远端只读/未来 DDL/清理，走 `ops_request → 用户批准 → ops_apply`）
> 边界：**只读/方案阶段**；**本窗口不执行 P2 `CREATE INDEX`/DDL**；不改 schema、不改 `src/**`/`tests/**`/`Cargo.*`/
> `config.toml.example`/`migrations/**`；不改 console 接口/超时/加 expected；不改 `retention_days`（7 天）。
> v2 关键修正：旧「无索引全表扫」撤回（`op-mxzm0mip` 实测 `Index Only Scan using klines_pkey`）；真实 console SQL
> 未实测；线上 PK 列序疑点（与 0001 矛盾）；Heap Fetches/VM/统计过期；先只读实测，再评估 `VACUUM (ANALYZE)`（非 DDL）。

### 影响文件

- **影响文件**:
  - `docs/klines-tw-1m-index.md`
  - `docs/sql/0002_klines_tw_1m_idx.sql`
  - `docs/sql/0002_klines_tw_1m_idx_rollback.sql`
  - `PLAN.md`
  - `TODO-M10.md`

> 本 M 不改 `src/**`、`tests/**`、`Cargo.toml`、`config.toml.example`、`migrations/**`。

## 1. 任务（T 编号，v2）

- [x] **T1（plan，草案 v2 已完成）**：按 plan@infra 复核修订设计文档：撤回旧 EXPLAIN 预测；记录 ops 实测
  `count(*)+ts>=` → `Index Only Scan using klines_pkey`（rows 72169 / cost 27616.62）；列出 PK 列序疑点、
  真实 SQL 未实测、Heap Fetches/VM/统计假设；`docs/sql/0002_*` 标注**暂缓/待重评**；分支决策表（§4.3）。
- [ ] **T2（ops，只读，优先级 1；现在即可）**：执行 `docs/klines-tw-1m-index.md` §7.1：
  `pg_get_indexdef/indisprimary/indisvalid`（确认真实线上 `klines_pkey` 列序是否 `(market,period,ts[,code])`）、
  `relpages/reltuples/relallvisible/allvis_frac`、`n_live_tup/n_dead_tup/last_autovacuum/last_autoanalyze/autovacuum_count/autoanalyze_count`、
  heap/indexes/total 大小、无长事务；回传证据。
- [ ] **T3（ops，只读，优先级 2；P4 结束低 IO 窗口）**：执行 §7.2 真实 console SQL 与仅 `max(ts)` 的
  `EXPLAIN (ANALYZE, BUFFERS, TIMING)`（`SET statement_timeout='60s'`），记录计划/Heap Fetches/Buffers/Execution Time。
- [ ] **T4（分支决策，plan+main/用户）**：按 §4.3 判据：若 `Heap Fetches≈行数` 且随机读大 → 评估独立
  `ops_request` 的 `VACUUM (ANALYZE) public.klines`（**非 DDL**，低 IO 窗口）后再测；VACUUM 后仍慢 →
  按真实 PK 重评索引（PK 已 `(market,period,ts[,code])` 且 code 在 PK → 可能无需索引；需补 code →
  更小 `(ts) INCLUDE (code) WHERE market='tw' AND period='1m'`；仅线上 PK 确为 `(market,code,period,ts)`
  才重估原 `(market,period,ts) INCLUDE (code)`）；低 IO 已快但高 IO 超时 → IO 争用/查询改写评估
  （`max(ts)` 拆分、时间窗 count 需 main/console 批准，不改超时/字段/不加 expected）。
- [ ] **T5（ops，TW 1m 保留清理）**：核实 `~/bin/pg_retention_daily.sh` 实参与日志中最近
  `table=='klines:1m:tw'` 的 `status/skipped_reason/deleted`（§8.1 只读 parser）；同窗口只读
  `pg_retention.py --tables klines:1m:tw --verify-only --json`，全 `verified` 才按 §8.2 scoped `--apply`
  （独立 `--status-file`）；任何 `verify_failed/missing_unit/failed` 停止并上报；不改 7 天。
- [ ] **T6（plan，收口/重提 DDL 仅在实测支持时）**：回填实测证据与分支结论；如需要索引，按真实 PK 更新
  `docs/sql/0002_*`（P-min 或 P-full）与回滚，重新提交 docs commit_request + `ops_request → 用户批准 → ops_apply`；
  失败先 `DROP INDEX CONCURRENTLY IF EXISTS` 清 INVALID 再重试；`migrations/` 守卫另起小项。

## 验收标准

- [ ] 文档/脚本标明 v2 修订与 P2 暂缓；`scope_check(M10)` PASS；未改 schema/未执行 DDL/未跑 cargo。
- [ ] ops 证据：§7.1 元数据（真实 PK 列序、VM、统计、大小）+ §7.2 真实 SQL 与仅 max(ts) 的 EXPLAIN ANALYZE；
      按 §4.3 记录分支结论（VACUUM 评估/索引重评/无需索引/改写方案，均待相应批准）。
- [ ] `klines:1m:tw` retention verify/apply 日志结果记录（失败 fail-closed，不绕过守卫）。
- [ ] 仅当实测支持且用户批准后，才执行 DDL 并按 §7.4/§7.5 验收：`indisvalid=true`、Index Only Scan +
      Heap Fetches≈0、低负载 <0.2 s、`/api/v2/ops` `tw_intraday` 非空无超时、下一 selfcheck tick ok。
