---
status: planned
tdd: false
phase: P3
---

# TODO-M10: `klines` TW 1m P1 根因治理（P2 重开：部分覆盖索引 DDL）+ TW 1m `pg_retention` 清理链路核实

> 对应 PLAN：`PLAN.md` § M10（v0.14 / M10 v4，2026-12-24 草案）
> 决策依据：D173 / Q-root-129（用户批准 Q-console-030 选项 B）；12-24 main 告警 `msg-20261224-357915-7x7v`（P1 `babc59555`）
> 历史实测：`op-mxzo3ycv-5ffd4f`（12-23 05:12Z）、`op-mxzo4d4l-b0ff65`（12-23 05:14Z）、`op-mxzm0mip-0d93b3`（12-23 04:07Z）
> v4 只读证据：`op-my0xm7hd-f3c3fd`（12-24 02:21Z，retention 状态/日志）、`op-my16l44o-88aa59`（12-24 06:33Z，P1 triage）
> 设计/实测/结论：`docs/klines-tw-1m-index.md`（v4）
> 执行：`plan@stock_a_spider`（文档/方案）+ `ops@infra`（只读核实/DDL/清理，走 `ops_request → 用户批准 → ops_apply`）
> 边界：**只读/规划阶段**；不删行、不手改 DB、不 VACUUM；本仓不改 `src/**`/`tests/**`/`Cargo.*`/
> `config.toml.example`/`migrations/**`；不改 console 接口/超时/加 expected；不改 `retention_days`（7 天）、不绕过 retention 守卫。
> v4 结论：12-23 v3「P2 撤回/取消」被 12-24 新证据取代——低 IO 52.010 ms（`klines_pkey` 158 MB / shared hit=1401）
> 仍成立，但 12-24 06:2xZ 高 IO（leaf PSI full avg10=41.28 / load 6.13）下同一 console SQL **25.2 s**（数据正常 200 codes）。
> **P2 重开**：部分覆盖索引 `idx_klines_tw_1m_ts_code ON public.klines (market, period, ts) INCLUDE (code)
> WHERE market='tw' AND period='1m'`（CIC，不进 migrations；回滚 `DROP INDEX CONCURRENTLY IF EXISTS`）。
> TW 1m retention：每日 10:20Z timer 已带 `--apply --status-file`；12-23 10:44Z state `exit 3`
> （summary verified=5/verify_failed=3/migrating=9/within_retention=26/empty=83/no_dataset=21），
> `klines:1m:tw` 明细与 12-15/12-16 是否已删**尚无日志证据，按 fail-closed 待核实**。

### 影响文件

- **影响文件**:
  - `docs/klines-tw-1m-index.md`
  - `docs/sql/0002_klines_tw_1m_idx.sql`
  - `docs/sql/0002_klines_tw_1m_idx_rollback.sql`
  - `PLAN.md`
  - `TODO-M10.md`

> 本 M 不改 `src/**`、`tests/**`、`Cargo.toml`、`config.toml.example`、`migrations/**`。

## 1. 任务（T 编号，v4）

- [x] **T1（plan，v3 历史，已完成）**：`docs/klines-tw-1m-index.md` v3 记录 52.010 ms / Heap Fetches 0 / VM / 元数据
  与 P2 撤回结论（现已被 v4 取代，保留于 §4.1 基线）。
- [x] **T2（ops，只读元数据，v3 历史，已完成）**：`op-mxzo3ycv`/`op-mxzo4d4l` 回传 `pg_get_indexdef` 等；
  `klines_pkey=(market,code,period,ts)` 158 MB、`idx_klines_ts` 34 MB、allvis 0.9741、无进行中 CIC。
- [x] **T3（ops，只读真实 SQL EXPLAIN，v3 历史，已完成）**：低 IO 真实 console SQL → `Index Only Scan using klines_pkey`，
  52.010 ms / Heap Fetches 0 / shared hit=1401（P0 复核 52.838 ms）；`max(ts)` 单查 759.767 ms 更慢。
- [x] **T4（决策，v3 历史，已被 v4 取代）**：v3 曾定 P2 撤回/取消；**v4（12-24）按新 P1 `babc59555` 重开 P2**（Q-root-129 选项 B 仍有效）。
- [x] **T7（plan，v4 文档/DDL 草案；本次完成）**：重写 `docs/klines-tw-1m-index.md` v4（P2 重开理由、最小 DDL + rollback、
  预检/应用/复核/回滚执行单、ops_request 建议、TW 1m retention 链路核实结论与对齐点、ETA）；
  `docs/sql/0002_klines_tw_1m_idx.sql` 恢复 active 草案（无 `IF NOT EXISTS`，避免跳过 INVALID 残留；CIC 事务外；
  不进 migrations）；`docs/sql/0002_klines_tw_1m_idx_rollback.sql` active（`DROP INDEX CONCURRENTLY IF EXISTS`）；
  更新 `PLAN.md` v0.14 / `TODO-M10.md` v4；`scope_check(M10)` PASS；不改 schema/不执行 DDL/不跑写 SQL。
- [ ] **T8（ops@infra，索引 DDL 低峰条件窗口；待 main 转达 + ops 自己发 ops_request）**：
  a) 只读预检（§7.1）：无同名/INVALID 索引、`pg_stat_progress_create_index=0`、无长事务（`oldest_xact` 尽量 <30s）、
     leaf PSI full avg10 < 15% 且 load 回落；记录 TW 1m 行数/codes/min/max 与表大小；
  b) 执行前基线 `EXPLAIN (ANALYZE, BUFFERS, TIMING)` 真实 console SQL（§7.2）留档；
  c) 低峰条件窗口（**首选 2026-12-24 11:00–12:30Z / 19:00–20:30 CST**；备选 12-25 00:30–01:15Z 或周末；
     避开 05:55–06:15Z TW 重建、07:00Z A 股 finalize、09:40–10:40Z archive/export/retention；不与 VACUUM/retention 并发）
     `timeout 240 docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider -X -v ON_ERROR_STOP=1 < docs/sql/0002_klines_tw_1m_idx.sql`；
  d) 只读复核（§7.4）：`indisvalid=true/indisready=true`、实际大小、行数/范围不变；真实 SQL 计划走新索引、
     `Heap Fetches` 接近 0、`shared hit` 显著 <1401、低负载 `Execution Time <0.2 s`（目标 <100 ms）；
     `/api/v2/ops` 200 且 `tw_intraday.latest` 非空；
  e) 失败/超时：先跑 §7.5 回滚（只删索引、不动行）再查原因并上报，不立刻重试；证据回报 main/plan。
- [ ] **T5（ops，TW 1m 保留清理链路；待完成）**：
  a) 只读解析 `~/data/offline/logs/pg_retention.log` JSON 行 + `~/data/state/pg_retention_status.json` 中
     `table=="klines:1m:tw"` 的 `status/skipped_reason/deleted/pg_rows/detail`（§8.2 命令，最近 ≥12-15 起）；
  b) 只读当前切片水位（`count(*), count(DISTINCT code), min(ts), max(ts)`）与是否仍含 12-15/12-16；
  c) 同窗口只读 `pg_retention.py --tables klines:1m:tw --verify-only --json`（§8.2）；
  d) 仅当所有过期日（按执行日 `today-7` 计；12-24 为 ≤12-16）全部 `verified` 且日志显示未删，才按 §8.3 scoped `--apply`
     （`--start 2026-12-15 --end 2026-12-16 --apply --status-file /home/jas/data/state/pg_retention_tw_apply_20261224.json --json`，
     独立 status 文件；按执行日重算日期）；任何 `verify_failed/missing_unit/failed` 停止并上报，不改 7 天、不绕过守卫。
     若日志已证明 timer 正常删，只记录结果，无需手动 apply。
- [ ] **T9（ops/plan，收口与高 IO 复验）**：apply 后 1h 内记录只读复核与 `/api/v2/ops`；下一 selfcheck tick `fresh_tw_intraday` ok；
  12-25 06:00Z TW 重建后或下一个高 IO 时段复测同一 SQL（目标仍 <1 s；若仍慢记录实测并回报 main 按 Q-root-129 重新评估，
  不改 console 超时/字段/不加 expected）；回填 T5/T8 证据到 `docs/klines-tw-1m-index.md` §4/§7/§8。
- [ ] **T10（plan/main，与 plan@market_data 对齐；待 main 转达，plan 不能跨仓直发）**：按 §8.5 对齐
  TW 1m retention 现状/待修项/同窗口动作/ES/文档漂移（`period` vs `interval`）/owner ETA；答复回写本文件与 PLAN。

## 验收标准

- [x] `docs/klines-tw-1m-index.md` v4 含：P1 `babc59555` 25.2 s 与 PSI/load 证据、低 IO 52.010 ms 基线、P2 重开理由、
     最小 DDL + rollback、锁/IO/失败残留评估、ops 执行单（预检/基线/应用/复核/回滚）与 `ops_request` 建议
     （target/command/reason/rollback）、TW 1m retention 链路核实结论与未证实缺口、与 plan@market_data 对齐点、ETA/分工。
- [x] `docs/sql/0002_klines_tw_1m_idx.sql`（active，无 `IF NOT EXISTS`，CIC 事务外、不进 migrations）与
     `docs/sql/0002_klines_tw_1m_idx_rollback.sql`（`DROP INDEX CONCURRENTLY IF EXISTS`，只删索引不动行）一致；
     `PLAN.md` v0.14 / `TODO-M10.md` v4 一致；`scope_check(M10)` PASS。
- [x] 本仓未改 schema、未执行 DDL、未跑写 SQL、未 VACUUM、未改 `src/**`/`tests/**`/`migrations/**`、未部署/未 push。
- [ ] ops T8 证据：预检/基线 EXPLAIN/DDL exit0/索引 valid+size/行数不变/复核 EXPLAIN + `/api/v2/ops`。
- [ ] ops T5 证据：`klines:1m:tw` 日志/状态明细 + 水位 + verify-only 结果；scoped apply 仅在全部 `verified` 时执行；
      失败 fail-closed 保留并上报，不绕过守卫。
- [ ] T9 只读收口与高 IO 复验结果记录；T10 与 plan@market_data 对齐答复回写。
