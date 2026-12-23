# TW 1m ops 新鲜度：`klines` 索引实测定论（P2 撤回/取消）+ 保留清理机制评估

> 状态：**plan 草案 v3（2026-12-23 13:3x CST，实测收口）**；依据 D173 / Q-root-129（用户批准 Q-console-030 选项 B）、
> `infra/docs/d173-p2-klines-index-review-20261223.md`（root commit 4844035）及 ops 只读实测
> `op-mxzo3ycv-5ffd4f`（05:12Z）、`op-mxzo4d4l-b0ff65`（05:14Z）。
> **v3 结论：P2 `CREATE INDEX` 撤回/取消（非暂缓）——不建 CIC、不 `VACUUM`。** 真实 console SQL
> `SELECT max(ts), count(DISTINCT code) FROM klines WHERE market='tw' AND period='1m'` 实测
> **`Index Only Scan using klines_pkey`，`Index Cond: (market='tw') AND (period='1m')`，Execution Time 52.010 ms，
> Heap Fetches 0，Buffers shared hit=1401**（VM `allvis_frac=0.9741`，autoanalyze 05:01Z 后统计已刷新）。
> 旧版 v1「缺 `(market,period,ts)` 索引 → 全表顺扫」与 v2「暂缓待实测，可能需 CIC/VACUUM」均已被实测取代。
> `docs/sql/0002_klines_tw_1m_idx*.sql` 标为**历史草案（未执行、已取消）**，本仓不改 schema、不执行 DDL。
> 附带留档：`max(ts)` 单查反而较慢（走 `idx_klines_ts` 反向扫 759.767 ms，另作改写评估，不改 console）；
> TW 1m `pg_retention` 清理链路核实（§8）仍待 ops 日志确认，不受 P2 撤回影响。
> 关联：`PLAN.md` § M10、`TODO-M10.md`、根仓 `docs/agent-questions.md` Q-root-129、D173。

---

## 1. 问题与目标

- console `/api/v2/ops` 的 `freshness[source=tw_intraday]` 用 psycopg 服务端聚合（5 s 预算）：
  ```sql
  SELECT max(ts), count(DISTINCT code) FROM klines
  WHERE market = 'tw' AND period = '1m';
  ```
  2026-12-23 01:57:55Z 自检 P1：`latest=None`、`detail=psql 查询超过 5 s`；leaf 高 IO（P4/历史下载）下
  实测 >20 s 未返回。
- 目标（已达成，见 §4）：确认 `/api/v2/ops` tw_intraday 查询在线上现有索引下 < 100 ms 且无需新索引；
  同时核实/收口 TW 1m 在线表 7 天保留清理链路（§8）。
- 非目标：不改查询语义/console 超时/字段、不加 expected；不改 `retention_days`（7 天）；
  不 VACUUM FULL/重写表；不碰 A 股在线写入链路。

## 2. 只读事实（修订）

| 项 | 值 | 来源 |
|---|---|---|
| 总大小 | `pg_total_relation_size` = **448 MB**（470,163,456 B，含所有索引）；heap 单独大小待只读实测 | `op-mxzix4od` |
| 物理列 | `market, code, period, ts, open, high, low, close, volume, amount, turnover, pre_close`（有 `period` 列） | `op-mxzix4od` |
| TW 1m 切片 | `min(ts)=1797296160000`（12-15 00:56Z）→ `max(ts)=1797917400000`（12-22 05:30Z），**155,548 行**（≈6 交易日、~25.9k/日） | `op-mxzix4od` |
| **ops 基线 EXPLAIN（04:07Z）** | `EXPLAIN SELECT count(*) FROM public.klines WHERE market='tw' AND period='1m' AND ts >= 1797296160000` → `Aggregate (cost=27616.62..27616.63)` → **`Index Only Scan using klines_pkey`** `(cost=0.42..27436.20 rows=72169 width=0)`，`Index Cond: ((market='tw') AND (period='1m') AND (ts >= ...))` | `op-mxzm0mip-0d93b3` |
| 仓内迁移定义（**与线上一致，已确认**） | `migrations/0001_init.sql` 与线上一致：`PRIMARY KEY (market, code, period, ts)`（`klines_pkey`，158 MB，valid/ready）；`idx_klines_ts (ts)`（34 MB，valid/ready） | `op-mxzo3ycv-5ffd4f`（M1/M2） |
| 真实 SQL 实测（05:11Z，**已实测**） | `SELECT max(ts), count(DISTINCT code) FROM klines WHERE market='tw' AND period='1m'` → `Index Only Scan using klines_pkey`，`Index Cond: (market='tw') AND (period='1m')`，rows=155548，**Execution Time 52.010 ms，Heap Fetches 0，Buffers shared hit=1401**；P0 复核（`op-mxzo4d4l`）同计划 52.838 ms；`allvis_frac=0.9741`（relpages 32845/relallvisible 31995），dead=5813，autoanalyze 05:01Z；大小 heap 257 MB / indexes 192 MB / total 448 MB；无建索引进行中（M4b=0） | `op-mxzo3ycv-5ffd4f`、`op-mxzo4d4l-b0ff65` |
| TW 1m 写入 | `build_tw_intraday_bars.py` 工作日 06:00 UTC 按日 `DELETE`+`INSERT`（≈26k 行/日），并发布 canonical `tw/bars_1m` | 读码 |
| A 股写入 | `Pipeline` 每轮（≈3.5 s）对 200 只 active/finalized klines `INSERT ... ON CONFLICT DO UPDATE` | 读码 |
| retention | `klines:1m:tw` 7 天、`verify_existing` fail-closed、batch 10000 | policy |

### 2.1 疑点已实测澄清（v3 定论；v1 旧解释仍为撤回状态）

1. **旧结论「无 `(market,period,ts)` 索引 → 全表顺扫」不成立**（v1 已撤回）：线上真实 SQL 走
   `Index Only Scan using klines_pkey`，无 Seq Scan。
2. **线上 `klines_pkey` 列序已确认 = `(market, code, period, ts)`，与 `migrations/0001.sql` 一致**
   （`pg_get_indexdef` + `indisprimary=true` + 158 MB）。v2 的「线上列序可能是 `(market,period,ts[,code])`」
   疑点**排除**：`Index Cond: (market='tw') AND (period='1m')` 是 planner 用 pkey 前导 `market` 限定范围、
   并在索引元组上过滤 `period`/`ts`（无需新索引）；PK 内的 `code` 使 `count(DISTINCT code)` 也可 index-only。
3. **真实 SQL 已实测**：`SELECT max(ts), count(DISTINCT code) ... WHERE market='tw' AND period='1m'`
   （无 `ts` 谓词）→ `Index Only Scan using klines_pkey`，**52.010 ms**，**Heap Fetches 0**，`shared hit=1401`。
4. **Heap Fetches/VM 疑点已澄清**：VM `allvis_frac=0.9741`（relallvisible 31995 / relpages 32845），
   autoanalyze 05:01Z 已刷新统计（reltuples 562864；planner `rows=99942` vs 实际 155548 仍有偏差，但计划正确）；
   dead=5813 可忽略。**不需要 `VACUUM (ANALYZE)` 来救这条查询**。
5. **慢因回溯**：01:57Z 超时属当时 leaf 高 IO（P4 历史下载）争用 + 可能尚未 autoanalyze 的统计/计划偏差叠加；
   低 IO 下在现有索引上 52 ms、高 IO 下仍有 5 s 预算 100× 余量前提下观察（若再现超时先看 IO/PSI，而非建索引）。
6. 附：`max(ts)` 单查反而更慢（走 `idx_klines_ts` Index Scan Backward，`Rows Removed by Filter: 17919`，
   759.767 ms）——**不建议**把 console 查询拆成 `max(ts)` 单查；如需改写另议（不改接口/超时语义）。

## 3. 候选索引（**已撤回/取消——不执行**；仅作历史参考）

> **v3 结论：不建 CIC、不 VACUUM。** 现有 `klines_pkey` 已满足真实 SQL（52 ms / Heap Fetches 0）；
> 以下候选及 `docs/sql/0002_klines_tw_1m_idx*.sql` 仅作历史草案留档（**未执行、已取消**），不是为了未来复用。
> 若未来出现新证据（例如 TW 1m 行数/保留量显著增长致 >1 s），再按当时实测重开评估，不得直接套用旧脚本。

| 候选（历史） | DDL | 结论 | 预估大小 |
|---|---|---|---|
| P-min | `CREATE INDEX CONCURRENTLY ... ON public.klines (ts) INCLUDE (code) WHERE market='tw' AND period='1m';` | 取消（无需新索引） | ~4–6 MB |
| P-full | `... ON public.klines (market, period, ts) INCLUDE (code) WHERE market='tw' AND period='1m';` | 取消（原推荐 v1，已过期） | ~7–12 MB |
| F 全覆盖 | `... ON public.klines (market, period, ts) INCLUDE (code);` | 不做（写放大） | ~30–70 MB |
| N 非覆盖部分 | `... (market, period, ts) WHERE market='tw' AND period='1m';` | 取消 | ~6–9 MB |

## 4. EXPLAIN 实测与最终结论（v3）

### 4.1 真实 console SQL 实测（2026-12-23 05:11Z，`op-mxzo3ycv-5ffd4f`，exit 0）

```text
EXPLAIN (ANALYZE, BUFFERS, TIMING)
SELECT max(ts), count(DISTINCT code) FROM public.klines
WHERE market = 'tw' AND period = '1m';

Aggregate  (cost=27769.82..27769.83 rows=1 width=16) (actual time=51.953..51.954 rows=1 loops=1)
  Buffers: shared hit=1401
  ->  Index Only Scan using klines_pkey on klines
        (cost=0.42..27270.11 rows=99942 width=14) (actual time=0.049..32.073 rows=155548 loops=1)
        Index Cond: ((market = 'tw'::text) AND (period = '1m'::text))
        Heap Fetches: 0
        Buffers: shared hit=1401
Planning Time: 0.707 ms
Execution Time: 52.010 ms
```

- P0 复核（`op-mxzo4d4l-b0ff65`，05:13Z）：同计划 `Index Only Scan using klines_pkey`，Execution Time **52.838 ms**，
  Heap Fetches 0，`shared hit=1401`（load avg 4.27，PSI some avg10 30.87）；`cn 5m 12-14` 0.086 ms。
- 元数据（同 ops）：`klines_pkey` = `(market, code, period, ts)` primary/valid/ready **158 MB**；
  `idx_klines_ts (ts)` **34 MB**；heap **257 MB** / indexes **192 MB** / total **448 MB**；
  `relpages=32845 reltuples=562864 relallvisible=31995 allvis_frac=0.9741`；live 563659 / dead 5813；
  `last_autovacuum=2026-12-22 10:51:46Z`、`last_autoanalyze=2026-12-23 05:01:22Z`；
  `pg_stat_progress_create_index=0`；TW 1m rows 155548 / distinct_code 220。

### 4.2 对照：`max(ts)` 单查（不推荐改写，仅留档）

`SELECT max(ts) FROM klines WHERE market='tw' AND period='1m'` → `Index Scan Backward using idx_klines_ts`
+ `Filter: market/period`（`Rows Removed by Filter: 17919`），Buffers `hit=977 read=637`，**Execution Time 759.767 ms**
（比组合查询慢 14×）。结论：不要为性能把 console 查询拆成单查；如未来要改查询语义需 main/console 单独批准。

### 4.3 最终结论（v3，取代 v2 分支表）

1. **P2 撤回/取消**：不 `CREATE INDEX CONCURRENTLY`；`docs/sql/0002_*` 仅历史留档。
2. **不 `VACUUM (ANALYZE)`**：VM 已 97.4% 可见、Heap Fetches 0、autoanalyze 05:01Z 已运行，无死元组问题（dead 5813）。
3. console `tw_intraday` 真实 SQL 在低 IO 下 52 ms（5 s 预算的 ~1%）；无需 console 改写/接口变更。
4. 01:57Z 超时归因于当时高 IO 争用（与 P4 历史下载重叠），不是缺索引；若再发 P1，先查 leaf IO/PSI 与
   `pg_stat_activity` 长事务，再决定是否调资源/调度——不回到建索引方案。
5. 观察项（非行动）：`pg-retention.service` 12-22 10:53Z state `exit 3`（verify_failed=2、migrating=8）属
   `market_data` 侧（§8），与本仓 P2 无关。

## 5. 迁移文件 / 回滚（**历史草案：未执行、P2 撤回后已取消**）

- `docs/sql/0002_klines_tw_1m_idx.sql`（历史正向草案，**已标「未执行/已取消」**，不执行）：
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

**v3 最终结论：P2 `CREATE INDEX` 撤回/取消，不执行；不 `VACUUM (ANALYZE)`；不改 schema。**
§7 只读实测已由 ops 完成（`op-mxzo3ycv`/`op-mxzo4d4l`），结果见 §4；P3 `pg_retention --apply`（仅 verify 通过
且 canonical 完整项）仍按 D173 原方案，与 P2 撤回不冲突（见 §8）。

## 7. 给 ops 的只读实测执行单（**已执行完毕，历史留档**）

> **已由 ops 于 05:11–05:14Z 执行**（`op-mxzo3ycv-5ffd4f`、`op-mxzo4d4l-b0ff65`，均 exit 0），结果见 §4；
> 以下内容仅作留档，不再需要运行。原说明：由 `ops@infra` 在低 IO 窗口执行；plan 不 ssh、不代发。DSN 用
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

### 8.2 同窗口动作（受控，先验证后清理；P3 仍按 D173，与 P2 撤回不冲突）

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

## 9. 待 main / ops 确认事项（v3）

1. **P2 撤回/取消**：不建 CIC、不 `VACUUM`、不改 schema；`docs/sql/0002_*` 仅历史留档（已标注未执行/已取消）。
2. 实测已收口（§4）：真实 SQL 52.010 ms / Heap Fetches 0 / shared hit 1401；无需索引或 VACUUM。
3. 若未来再出现 `tw_intraday` 超时：先查 leaf IO/PSI 与长事务（01:57Z P1 归因高 IO 争用），不回到建索引。
4. P3 `pg_retention` 清理链路（§8）仍待 ops 日志核实；`pg-retention.service` 12-22 10:53Z exit 3
   （verify_failed=2/migrating=8）属 `market_data` 侧（plan@market_data 修复为准），不绕过守卫、不改 7 天。
5. `max(ts)` 单查改写（759.767 ms，更慢）**不建议**；如未来要改 console 查询语义另走 main/console 批准
   （不改超时/字段/不加 expected）。
