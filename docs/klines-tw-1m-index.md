# TW 1m ops 新鲜度：`klines` 索引重评 + 保留清理机制评估（修订 v2，暂缓 CIC）

> 状态：**plan 草案 v2（2026-12-23 13:0x CST，按 `plan@infra` 复核意见修订）**；依据 D173 / Q-root-129（用户批准
> Q-console-030 选项 B）与 `infra/docs/d173-p2-klines-index-review-20261223.md`（root commit 4844035）、
> ops `op-mxzm0mip-0d93b3`（04:07Z）EXPLAIN 实测。
> **重要修订**：旧版「缺 `(market,period,ts)` 索引 → 全表顺扫」结论**撤回**；`CREATE INDEX CONCURRENTLY`
> （P2）**暂缓，本窗口不执行**。先做低 IO 只读实测（真实索引/VM/统计元数据 + console 真实 SQL 的
> `EXPLAIN (ANALYZE, BUFFERS)`），再与 `VACUUM (ANALYZE)`、查询改写/时间窗对比后决定是否还需要索引及如何设计。
> **当前只读/方案阶段：未改 schema、未执行 DDL、未删数据。**

---

## 1. 问题与目标

- console `/api/v2/ops` 的 `freshness[source=tw_intraday]` 用 psycopg 服务端聚合（5 s 预算）：
  ```sql
  SELECT max(ts), count(DISTINCT code) FROM klines
  WHERE market = 'tw' AND period = '1m';
  ```
  2026-12-23 01:57:55Z 自检 P1：`latest=None`、`detail=psql 查询超过 5 s`；leaf 高 IO（P4/历史下载）下
  实测 >20 s 未返回。
- 目标（仍成立）：让 `/api/v2/ops` tw_intraday 在低负载稳定低延迟、高 IO 抖动下不超 5 s；
  同时核实/收口 TW 1m 在线表 7 天保留清理链路。
- 非目标：不改查询语义/console 超时/字段、不加 expected；不改 `retention_days`（7 天）；
  不 VACUUM FULL/重写表；不碰 A 股在线写入链路。

## 2. 只读事实（修订）

| 项 | 值 | 来源 |
|---|---|---|
| 总大小 | `pg_total_relation_size` = **448 MB**（470,163,456 B，含所有索引）；heap 单独大小待只读实测 | `op-mxzix4od` |
| 物理列 | `market, code, period, ts, open, high, low, close, volume, amount, turnover, pre_close`（有 `period` 列） | `op-mxzix4od` |
| TW 1m 切片 | `min(ts)=1797296160000`（12-15 00:56Z）→ `max(ts)=1797917400000`（12-22 05:30Z），**155,548 行**（≈6 交易日、~25.9k/日） | `op-mxzix4od` |
| **ops 基线 EXPLAIN（04:07Z）** | `EXPLAIN SELECT count(*) FROM public.klines WHERE market='tw' AND period='1m' AND ts >= 1797296160000` → `Aggregate (cost=27616.62..27616.63)` → **`Index Only Scan using klines_pkey`** `(cost=0.42..27436.20 rows=72169 width=0)`，`Index Cond: ((market='tw') AND (period='1m') AND (ts >= ...))` | `op-mxzm0mip-0d93b3` |
| 仓内迁移定义（**参考，与线上矛盾待确认**） | `migrations/0001_init.sql`: `PRIMARY KEY (market, code, period, ts)` + `idx_klines_ts (ts)` | 读码 |
| console 真实 SQL | `SELECT max(ts), count(DISTINCT code) FROM klines WHERE market='tw' AND period='1m'`（**无 `ts` 谓词**）；**真实计划尚未实测** | 读码 + plan@infra 复核 |
| TW 1m 写入 | `build_tw_intraday_bars.py` 工作日 06:00 UTC 按日 `DELETE`+`INSERT`（≈26k 行/日），并发布 canonical `tw/bars_1m` | 读码 |
| A 股写入 | `Pipeline` 每轮（≈3.5 s）对 200 只 active/finalized klines `INSERT ... ON CONFLICT DO UPDATE` | 读码 |
| retention | `klines:1m:tw` 7 天、`verify_existing` fail-closed、batch 10000 | policy |

### 2.1 旧解释撤回与修正后的疑点（plan@infra 复核）

1. **旧结论「无 `(market,period,ts)` 索引 → 全表顺扫」不成立**：实测 planner 选择了
   `Index Only Scan using klines_pkey`，`Index Cond` 同时含 `market`、`period`、`ts>=`；旧版 §2.1/§4.1 的
   「Seq Scan/无索引」预测撤回。
2. **实测 SQL ≠ console 真实 SQL**：ops baseline 是 `count(*)` + 显式 `ts >=`；console 真实 SQL 是
   `max(ts), count(DISTINCT code)` 且**无 `ts` 谓词**——真实计划/是否 index-only/是否回表取 `code` 均未实测，
   是继续评估的第一前置。
3. **线上 `klines_pkey` 列序与 `migrations/0001.sql` 矛盾**：按迁移定义 `(market, code, period, ts)`，
   没有 `code` 等值时 planner 不可能把 `period='1m'`、`ts>=` 作为 pkey 的 `Index Cond`；实测能吃下
   `(market, period, ts>=)` ⇒ 线上 PK 前导列更可能是 `(market, period, ts[, code])`（历史 schema 漂移或另有索引）。
   **必须先由 ops 只读 `pg_get_indexdef` / `indisprimary` / `indisvalid` 确认**再谈 DDL。
   - 若线上 PK 已是 `(market, period, ts[, code])` 前缀：TW 1m 在 pkey 中本来连续，新部分索引只省掉其它
     market/period 的索引页，收益很小；`code` 已在 PK 内时 `count(DISTINCT code)` 也可 index-only（仍受 VM 约束）。
   - 若线上 PK 确为 `(market, code, period, ts)`：才回到原部分覆盖候选重估。
4. **名义 Index Only Scan 可能是大量 Heap Fetches**：cost 差额 `27436.20-0.42≈27435.8` / rows 72169
   ≈ **0.38/行**，形态符合 `relallvisible≈0`（VM 未标全可见）时的回表估计；`rows=72169` 与实际 155,548 差
   ~2 倍 ⇒ **统计滞后**，行数/代价估计不可靠。**新索引不能单独消除 heap fetches**——VM 属于 heap 表，
   与用哪个索引无关；不先把 VM 标可见（`VACUUM`），新索引的 Index Only Scan 一样回表。
5. **慢因排序（假设，待实测）**：① 长期 DELETE+INSERT / 保留删除产生死元组且未 VACUUM → VM 不可见 →
   随机回表；② P4 高 IO 争用；③ 统计过期；④「缺索引」不是已证实根因。

## 3. 候选索引（仅作重评参考，**暂缓执行**）

| 候选 | DDL | 适用前提（实测后） | 预估大小 | 备注 |
|---|---|---|---|---|
| **P-min（若最终仍需索引，优先评估）** | `CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_klines_tw_1m_ts_code ON public.klines (ts) INCLUDE (code) WHERE market='tw' AND period='1m';` | 线上 PK 已是 `(market,period,ts)` 前缀但 `code` 不在 PK 内（真实 SQL 无法 index-only）| ~4–6 MB | 最精准匹配真实 SQL；predicate 常量不需要入 key |
| P-full（原推荐，条件保留） | `... ON public.klines (market, period, ts) INCLUDE (code) WHERE market='tw' AND period='1m';` | 仅当确认线上 PK 确实是 `(market, code, period, ts)` 且需要新索引 | ~7–12 MB | 与批准口径文字一致；比 P-min 多 ~3–4 MB 冗余前缀 |
| F 全覆盖 | `... ON public.klines (market, period, ts) INCLUDE (code);` | 多 market/period 聚合都需要时另评 | ~30–70 MB | A 股每 cycle upsert 持续维护，写放大高；暂不做 |
| N 非覆盖部分 | `... (market, period, ts) WHERE market='tw' AND period='1m';` | 不推荐 | ~6–9 MB | `count(DISTINCT code)` 需回表 |

**任何索引生效前必须先满足**：真实 SQL 的 `Heap Fetches` 低（或先 `VACUUM (ANALYZE)` 后 VM 可见）且实测仍慢；
见 §4/§7 分支。原 `docs/sql/0002_klines_tw_1m_idx.sql` / rollback **保留为草案（暂缓/待重评）**，本窗口不执行。

## 4. EXPLAIN 实测与分支（ops 低 IO 实测；P4 结束 ≈05:00–05:40Z 后）

### 4.1 已实测（baseline，2026-12-23 04:07Z，`op-mxzm0mip`）

```text
EXPLAIN SELECT count(*) FROM public.klines
WHERE market='tw' AND period='1m' AND ts >= 1797296160000;
-> Aggregate (cost=27616.62..27616.63 rows=1)
   -> Index Only Scan using klines_pkey (cost=0.42..27436.20 rows=72169 width=0)
        Index Cond: ((market='tw') AND (period='1m') AND (ts >= '1797296160000'))
```
（同脚本 `cn 5m ts>=...` 也走 `Index Only Scan using klines_pkey`；该 EXPLAIN 为**纯 EXPLAIN**，未 ANALYZE，
无 Execution Time/Heap Fetches/Buffers。）

### 4.2 待实测（优先级 1–2，只读）

见 §7.1/§7.2：元数据（真实 `pg_get_indexdef`、`indisprimary`、VM `relallvisible`、`n_dead_tup`、统计时间）
+ console 真实 SQL 与仅 `max(ts)` 的 `EXPLAIN (ANALYZE, BUFFERS, TIMING)`。

### 4.3 判据与分支（plan@infra 复核表）

| 实测结果 | 结论/动作 |
|---|---|
| 真实 SQL `Heap Fetches` ≈ 行数（> 数万）且 `shared read` 大 | 慢因主要是回表 + IO 争用 → **优先评估 `VACUUM (ANALYZE) public.klines`**（独立 `ops_request`，低 IO 窗口执行，**非 DDL**）后再测；可能 Heap Fetches→0、无需建索引 |
| VACUUM 后仍 >5 s / Heap Fetches 低但索引页读多 | 再按真实 PK 设计索引（P-min 或 P-full）提交审批并复测 |
| 真实 SQL 已 <0.5 s（低 IO）但高 IO 下超时 | IO 争用/资源隔离问题（索引解决不了随机回表）；评估查询改写/时间窗或调度避让 |
| 真实 SQL 走 Index Only Scan 且低 IO <0.2 s、VM/统计正常 | 不需要新索引；只需收口 retention/膨胀与监控 |

### 4.4 查询改写/时间窗对比（优先级 4；先方案，需 console 语义/接口批准；不改超时/字段/不加 expected）

- `max(ts)` 可拆为独立单列查询（索引最右叶子，预期 ms 级）；
- `count(DISTINCT code)` 可限定最近时间窗（如 `ts >= max(ts)-窗口`；窗口 ≥ 一交易日并覆盖保留 7 天未清边界），
  或用小表/物化计数；**语义与原全表 `count(DISTINCT code)` 需 main/console 确认**；
- 若 console 可接受只查 `max(ts)` 判新鲜度、code 覆盖另查，则可能无需新索引。

## 5. 迁移文件 / 回滚（草案，暂缓/待重评）

- `docs/sql/0002_klines_tw_1m_idx.sql`（正向草案，**带「暂缓/待重评」标注，本窗口不执行**）：
  `SET statement_timeout=0; SET lock_timeout='5s'; CREATE INDEX CONCURRENTLY IF NOT EXISTS ...; RESET`；
  必须 `psql -X -v ON_ERROR_STOP=1 -f` 且**不得在事务内**（禁止 `BEGIN/COMMIT`/`--single-transaction`）。
- `docs/sql/0002_klines_tw_1m_idx_rollback.sql`：`DROP INDEX CONCURRENTLY IF EXISTS public.idx_klines_tw_1m_ts_code;`
  （同样不得在事务内；可清 INVALID 残留；不动行）。
- 若最终选定 P-min 或其它索引名，需先更新正向/回滚脚本与审批文本，再执行。
- **暂不入 `migrations/`**：`main.rs` 启动即 `db.migrate()`（`sqlx::migrate!()` 编译期嵌入）；sqlx 默认事务内跑
  迁移（普通 `CREATE INDEX` 会阻塞写）；即使 `-- no-transaction` 也把高 IO 构建绑到下次部署/重启，且失败会让
  `db.migrate().await?` 直接退出。执行只能由 ops 在批准的低峰窗口用 `docs/sql/` 脚本直接跑；
  成功后再按需另立幂等守卫迁移小项。**`migrations/0001_init.sql` 绝不修改**（checksum 会破）。

## 6. 锁 / 耗时 / IO 风险评估（仅在未来决定建索引时适用）

| 风险 | 评估 | 缓解 |
|---|---|---|
| 锁 | CIC 持 `SHARE UPDATE EXCLUSIVE`：不阻塞 SELECT/INSERT/UPDATE/DELETE；阻塞 DDL/VACUUM/其它 CIC；开始会等旧快照长事务 | 低峰、先查 `pg_stat_activity` 无长事务；`lock_timeout='5s'` 快速失败；不与 VACUUM/ANALYZE/pg_retention 并发 |
| 耗时/IO | 部分索引（P-min/P-full）读 2 次 heap（实际 heap 大小待实测）+ 小排序 + 写 4–12 MB 索引、WAL 小；秒级（热）到数十秒（余留 IO） | P4 结束后低峰；避开 05:55–06:10Z（TW 1m 重建 DELETE+INSERT）、07:00Z A 股 finalize、09:40–10:25Z（archive_daily + pg_retention）；监控 `pg_stat_progress_create_index` |
| 失败残留 | CIC 取消/失败留 `indisvalid=false` 索引（planner 忽略但占空间；`IF NOT EXISTS` 会跳过重试！） | 失败先跑回滚 `DROP INDEX CONCURRENTLY IF EXISTS` 确认无 INVALID 再重试 |
| Heap fetches / VM | 新索引不改变 VM；`relallvisible≈0` 时仍回表 | 先测真实 `Heap Fetches`；必要时独立 `ops_request` 做 `VACUUM (ANALYZE) public.klines`（低 IO 窗口，非 DDL）后再测 |
| 统计 | `rows=72169` vs 实际 155,548（~2× 滞后） | `VACUUM (ANALYZE)` 或独立 `ANALYZE` 更新统计后再评估计划 |

**本窗口结论：P2 `CREATE INDEX` 暂缓，不执行；等待 §7.1–7.2 只读实测结果。**
P3 `pg_retention --apply`（仅 verify 通过且 canonical 完整项）仍按 D173 原方案，与本暂缓不冲突（见 §8）。

## 7. 给 ops 的只读实测执行单（替代原 apply 执行单；全部只读，不改任何对象）

> 由 `ops@infra` 在低 IO 窗口执行（P4 结束 ≈05:00–05:40Z 后）；plan 不 ssh、不代发。DSN 用
> `~/.config/market_data/env` 的 `$PG_DSN`（不打印 DSN）；psql 走
> `docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider`。

### 7.1 优先级 1：元数据（只读；现在即可）

```sql
-- (a) 线上真实索引列序/有效性（核实线上 PK 列序与 0001 迁移的矛盾）
SELECT c.relname, i.indisprimary, i.indisvalid, i.indisready,
       pg_get_indexdef(i.indexrelid) AS def,
       pg_size_pretty(pg_relation_size(i.indexrelid)) AS size
FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
WHERE i.indrelid = 'public.klines'::regclass ORDER BY 1;

-- (b) 表/索引/heap 大小、膨胀/统计/VM
SELECT relpages, reltuples, relallvisible,
       CASE WHEN relpages > 0 THEN round(relallvisible::numeric / relpages, 4) END AS allvis_frac
FROM pg_class WHERE oid = 'public.klines'::regclass;
SELECT n_live_tup, n_dead_tup, last_autovacuum, last_autoanalyze,
       autovacuum_count, autoanalyze_count
FROM pg_stat_user_tables WHERE relid = 'public.klines'::regclass;
SELECT pg_size_pretty(pg_relation_size('public.klines')) AS heap,
       pg_size_pretty(pg_indexes_size('public.klines')) AS indexes,
       pg_size_pretty(pg_total_relation_size('public.klines')) AS total;
SELECT count(*) FILTER (WHERE state <> 'idle') AS active,
       max(now() - xact_start) AS oldest_xact
FROM pg_stat_activity WHERE datname = 'stock_a_spider';
```

### 7.2 优先级 2：真实 SQL 的只读实测（P4 结束后低 IO 窗口）

```sql
SET statement_timeout = '60s';
-- console 真实 SQL（无 ts 谓词）
EXPLAIN (ANALYZE, BUFFERS, TIMING)
SELECT max(ts), count(DISTINCT code) FROM public.klines
WHERE market = 'tw' AND period = '1m';
-- 对照：仅 max(ts)
EXPLAIN (ANALYZE, BUFFERS, TIMING)
SELECT max(ts) FROM public.klines WHERE market = 'tw' AND period = '1m';
```
记录：计划节点、`Index Cond`、`Heap Fetches`、`Buffers`（shared hit/read）、`Execution Time`。
**不要**在当前窗口执行 `CREATE INDEX`；若判据显示需先清 VM/更新统计，由 ops 另起
`ops_request`（非 DDL）：低 IO 窗口 `VACUUM (ANALYZE) public.klines;`（可先记录耗时/大小变化），之后**重测 §7.2**；
只有重测仍慢才按 §4.3 走索引 DDL 重新提交审批（届时才 `ops_request → 用户批准 → ops_apply`）。

### 7.3 优先级 3：索引设计重评（仅实测支持时）

- 线上 PK 已以 `(market, period, ts[, code])` 开头且 `code` 在 PK 内 → 不需要新索引；
- 线上 PK 以 `(market, period, ts)` 开头但 `code` 不在 PK → 评估 **P-min** `(ts) INCLUDE (code) WHERE market='tw' AND period='1m'`（~4–6 MB）；
- 线上 PK 确为 `(market, code, period, ts)` → 重估 P-full `(market, period, ts) INCLUDE (code) WHERE ...`；
- 任何方案必须配合 VM/统计（先测/`VACUUM`），CIC 不进 `migrations/`，失败/回滚走 `DROP INDEX CONCURRENTLY`。

### 7.4 端到端只读复核（任何变更后）

```sh
ssh leaf 'curl -s http://127.0.0.1:8501/api/v2/ops | jq "{overall, tw: (.freshness[]|select(.source==\"tw_intraday\"))}"'
```
确认 `tw_intraday` 行 `latest` 非空、无 `psql 查询超过 5 s`；下一 selfcheck tick `fresh_tw_intraday` ok。
验收判据（若最终建索引）：计划含 `Index Only Scan using <新索引>`、无 `Seq Scan`、`Heap Fetches` 接近 0；
低负载 Execution Time <0.2 s（目标 <100 ms）；记录 CIC 耗时/大小/WAL。

### 7.5 回滚（仅在将来执行过 DDL 时）

```sh
psql -X -v ON_ERROR_STOP=1 -d "$PG_DSN" -f docs/sql/0002_klines_tw_1m_idx_rollback.sql
```
（索引名若变更需同步更新脚本；只删索引不动数据。）

## 8. TW 1m 在线表 `pg_retention` 清理链路评估（本 M 另一条根因）

### 8.1 现状（读仓内代码/证据；待 ops 完整日志确认）

- 策略：`klines:1m:tw` 7 天、`enabled: true`、`allow_migrating: true`、batch 10000；canonical `tw/bars_1m`
  由 `build_tw_intraday_bars.py` 工作日 06:00 UTC 写完 PG 后发布；守卫 `verify_existing` fail-closed
  （单元完整 + PG ⊆ canonical 才删；失败保留并告警）。
- **现行定时链路**（`infra/inventory/services.yaml` 412–416 + `op-mxtnz9rg` 12-19 实测）：
  `pg-retention.timer`（daily **10:20 UTC**）→ `pg-retention.service` → `/home/jas/bin/pg_retention_daily.sh`
  → `pg_retention.py --config docs/retention-policy.yaml --json --start "$(date -u -d '21 days ago' +%F)"
  --end "$(date -u -d '1 day ago' +%F)" --apply --status-file /home/jas/data/state/pg_retention_status.json`
  （失败 rc≠0 告警；10:30 UTC `retention-status-check.timer` 校验状态文件并 `--alert`）。
  **现行 timer 已是受控 `--apply`（不是 dry-run）**；Q-root-129 / 10:50 纠正中「仅 dry-run」及
  `pg-retention.service active=failed` 需按线上实况与最新 ops 证据修正（12-19 起 wrapper 已带 `--apply --status-file`）。
- **日志注意**：旧 `klines:1m:tw ... Binder Error: ctid`（`op-mxzix4od` 的 grep）是 **M68 前** DuckDB DELETE
  的旧日志；M68 后删除改走真实 `psql` 客户端。`mode: apply` 单行 JSON 被 `cut` 截断，grep 看不到
  `klines:1m:tw` 结果字段。请 ops 用 python 解析日志 JSON 行：
  ```sh
  ssh leaf 'python3 - <<'"'"'PY'"'"'
  import json
  p="/home/jas/data/offline/logs/pg_retention.log"
  for i,l in enumerate(open(p,errors="replace"),1):
      l=l.strip()
      if l.startswith("{"):
          try: d=json.loads(l)
          except Exception: continue
          for r in d.get("results",[]):
              if r.get("table")=="klines:1m:tw":
                  print(i, d.get("mode"), r.get("day"), r.get("status"), r.get("skipped_reason"), r.get("pg_rows"), r.get("deleted"), str(r.get("detail"))[:80])
  PY'
  ```
- **数据范围旁证**：TW 1m 现存 12-15 00:56Z..12-22 05:30Z（155,548 行 ≈6 交易日、~25.9k/日）。若 12-22
  10:20Z 的 `--apply` 正常执行，cutoff=12-15，留下的最早日恰为 12-15；与日志对照可确认当前是否在正常清理。
- **同批 retentions/verify 事实（来自 main 12:12 转达，供 §8.2 判断，细目以 plan@market_data 为准）**：
  `quote_samples` 12-16 缺 2200 行是 canonical parquet 本身少（`by_ts=by_recv=133200`、`ts_in_recv_out=0`），
  不是日界；`equity_daily` 12-21 canonical 缺；`5m:cn` 12-14 现 PG=0。三者均属 verify fail/保留范围，
  不在本仓修复；`verify-only` 若报 `missing_unit`/`verify_failed` 时按 fail-closed 保留并上报。

### 8.2 同窗口动作（受控，先验证后清理；P3 仍按 D173，与本暂缓不冲突）

1. 只读 verify：`cd /home/jas/apps/market_data && set -a; . "$HOME/.config/market_data/env"; set +a; .venv/bin/python scripts/pg_retention.py --tables klines:1m:tw --verify-only --json`；
   仅当所有过期日（当前 ≤2026-12-15）全部 `verified`、0 `verify_failed/missing_unit/failed` 才进入下一步，否则停止并上报
   （canonical 缺口先由 `market_data`/plan@market_data 修；**绝不绕过守卫**）。
2. 若日志已证明 timer 在自动删 `klines:1m:tw`：只记录最近 7 天 `deleted` 与剩余最早日，无需手动 apply。
3. 若确认过期日仍未删除（且 verify-only 全 verified），ops 在同一低峰窗口手动：
   ```sh
   .venv/bin/python scripts/pg_retention.py --tables klines:1m:tw --start 2026-12-01 --end 2026-12-15 \
       --apply --status-file /home/jas/data/state/pg_retention_tw_apply_20261223.json --json
   ```
   （独立 status 文件，不覆盖 timer 状态；`--start/--end` 按 verify-only 实际过期日；失败 fail-closed 可重入）。
4. 只读复核：`SELECT count(*), min(ts), max(ts) FROM klines WHERE market='tw' AND period='1m';`。

### 8.3 受控定期 apply 机制评估（先方案报批）

- 现状已有受控机制：每日 10:20 UTC（晚于 06:00Z TW 构建、09:50Z archive_daily）`--apply` + fail-closed 守卫 +
  失败告警 + 10:30Z 状态巡检；窗口 `--start 21 天前 --end 昨天`；`equity_daily` 仍 `allow_migrating:false` 只验不删；
  `quotes` `no_dataset` 跳过。**建议保持该机制不变，不改 7 天、不扩大自动删除范围。**
- 可选加固（仅方案，另行批准）：wrapper `--tables` 显式白名单；失败告警标题带 verify 计数；为 TW 1m 最早日增加
  增长监控（>8 天前 alert）。
- 若日志显示 12-19 以来 `klines:1m:tw` 一直未删：先查 canonical `tw/bars_1m` 缺口/生产者，再恢复自动删除。

## 9. 待 main / ops 确认事项（修订）

1. **P2 暂缓**：本窗口不执行 `0002_klines_tw_1m_idx.sql`；等 P4 后低 IO 只读实测。
2. ops 低 IO 窗口执行 §7.1（修复索引/VM/统计元数据）+ §7.2（真实 SQL EXPLAIN ANALYZE + 仅 max(ts)）。
3. 按 §4.3 分支决定是否先做独立 `ops_request` 的 `VACUUM (ANALYZE) public.klines`（非 DDL）并复测；
   只有仍慢才重新提交索引 DDL 审批（并按 §7.3 依真实 PK 选 P-min/P-full）。
4. P3 `pg_retention` 清理链路：ops 核实 wrapper 实参 + 最近 `klines:1m:tw` 日志；verify-only 通过后按 §8.2 处理；
   plan@market_data 侧修复（删除 bug/verify 缺口）按其最新结论为准。
5. 查询改写/时间窗（§4.4）如需推进，另问 main/console（不改超时/字段/不加 expected）。
