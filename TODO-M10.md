---
status: planned
tdd: false
phase: P3
---

# TODO-M10: `klines` TW 1m 索引实测定论（**P2 撤回/取消**）+ TW 1m `pg_retention` 清理链路核实

> 对应 PLAN：`PLAN.md` § M10（v0.12，2026-12-23 草案 v3，实测收口）
> 决策依据：D173 / Q-root-129（用户批准 Q-console-030 选项 B）；复核：`infra/docs/d173-p2-klines-index-review-20261223.md`
> 实测：`op-mxzo3ycv-5ffd4f`（05:12Z）、`op-mxzo4d4l-b0ff65`（05:14Z）
> 设计/实测/结论：`docs/klines-tw-1m-index.md`（v3）
> 执行：`plan@stock_a_spider`（文档/方案）+ `ops@infra`（只读核实/清理，走 `ops_request → 用户批准 → ops_apply`）
> 边界：**只读/方案阶段**；**P2 撤回/取消：不建 CIC、不 VACUUM、不改 schema**；不改 `src/**`/`tests/**`/`Cargo.*`/
> `config.toml.example`/`migrations/**`；不改 console 接口/超时/加 expected；不改 `retention_days`（7 天）。
> v3 定论：真实 console SQL → `Index Only Scan using klines_pkey`，**52.010 ms、Heap Fetches 0、shared hit=1401**
> （VM `allvis_frac=0.9741`，autoanalyze 05:01Z）；线上 PK 确认 `(market, code, period, ts)` 与 0001 一致；
> `docs/sql/0002_*` 标历史（未执行、已取消）；`max(ts)` 单查 759.767 ms 更慢，不建议改写。

### 影响文件

- **影响文件**:
  - `docs/klines-tw-1m-index.md`
  - `docs/sql/0002_klines_tw_1m_idx.sql`
  - `docs/sql/0002_klines_tw_1m_idx_rollback.sql`
  - `PLAN.md`
  - `TODO-M10.md`

> 本 M 不改 `src/**`、`tests/**`、`Cargo.toml`、`config.toml.example`、`migrations/**`。

## 1. 任务（T 编号，v3）

- [x] **T1（plan，草案 v3 已完成）**：按 ops 实测收口 `docs/klines-tw-1m-index.md`：记录 52.010 ms / Heap Fetches 0 /
  VM / 元数据与 P2 撤回结论；`docs/sql/0002_*` 标「历史/未执行/已取消」；更新 PLAN v0.12 / TODO-M10 v3。
- [x] **T2（ops，只读元数据；已完成）**：`op-mxzo3ycv`/`op-mxzo4d4l` 回传 `pg_get_indexdef/indisprimary/indisvalid`：
  `klines_pkey` = `(market, code, period, ts)` primary/valid/ready 158 MB（与 0001 一致）；`idx_klines_ts` 34 MB；
  `relpages=32845 reltuples=562864 relallvisible=31995 allvis_frac=0.9741`；live 563659 / dead 5813；
  last_autovacuum 12-22 10:51Z / last_autoanalyze 12-23 05:01Z；heap 257 MB / indexes 192 MB / total 448 MB；
  `pg_stat_progress_create_index=0`；TW 1m 155548 行 / 220 codes。
- [x] **T3（ops，只读真实 SQL EXPLAIN；已完成）**：真实 console SQL → `Index Only Scan using klines_pkey`，
  `Index Cond: (market='tw') AND (period='1m')`，**52.010 ms**，Heap Fetches 0，shared hit=1401；P0 复核 52.838 ms；
  对照 `max(ts)` 单查 759.767 ms（`idx_klines_ts` 反向扫 + filter，17919 rows removed）→ 不推荐改写。
- [x] **T4（决策，已完成）**：**P2 撤回/取消（非暂缓）**——不 `CREATE INDEX CONCURRENTLY`、不 `VACUUM (ANALYZE)`；
  01:57Z P1 归因 leaf 高 IO 争用；若再超时先查 IO/PSI 与长事务，不回到建索引方案。
- [ ] **T5（ops，TW 1m 保留清理；仍待完成）**：核实 `~/bin/pg_retention_daily.sh` 实参与日志中最近
  `table=='klines:1m:tw'` 的 `status/skipped_reason/deleted`（`docs/klines-tw-1m-index.md` §8.1 只读 parser）；
  同窗口只读 `pg_retention.py --tables klines:1m:tw --verify-only --json`，全 `verified` 才按 §8.2 scoped `--apply`
  （独立 `--status-file`）；任何 `verify_failed/missing_unit/failed` 停止并上报；不改 7 天、不绕过守卫。
  注：12-22 10:53Z `pg-retention.service` exit 3（verify_failed=2、migrating=8）属 `market_data` 侧，以
  plan@market_data 修复为准。
- [ ] **T6（plan，收口）**：回填 T5 ops 日志证据到 `docs/klines-tw-1m-index.md` §8；如需加固（§8.3）先方案报批。

## 验收标准

- [x] `docs/klines-tw-1m-index.md` v3 含实测证据与 P2 撤回结论；`docs/sql/0002_*` 标历史未执行；
      `scope_check(M10)` PASS；未改 schema / 未执行 DDL / 未 VACUUM / 未跑 cargo。
- [x] ops 证据：§7.1 元数据 + §7.2 真实 SQL 与 `max(ts)` 单查 `EXPLAIN (ANALYZE, BUFFERS, TIMING)` 已回传。
- [ ] `klines:1m:tw` retention verify/apply 日志结果记录（失败 fail-closed，不绕过守卫）。
- [x] 无 schema 改动、无新索引、无 VACUUM 执行。
