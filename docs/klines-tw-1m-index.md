# TW 1m ops 新鲜度：`klines` 索引实测定论（P2 重开）+ 保留清理链路核实

> **last_verified: 2026-12-31**（M15 docs 真源收口：仅头部标注与索引核对；正文未改，2026-12-24 v4 草案）
>
> 状态：**plan 草案 v4（2026-12-24，P1 babc59555 重开）**；依据 D173 / Q-root-129（用户批准 Q-console-030 选项 B）、
> main 12-24 06:39Z 告警 `msg-20261224-357915-7x7v`（P1 `babc59555` 只读 triage）、
> ops 只读实测 `op-mxzo3ycv-5ffd4f`（12-23 05:12Z）、`op-mxzo4d4l-b0ff65`（12-23 05:14Z）、
> `op-my0xm7hd-f3c3fd`（12-24 02:21Z，retention 状态/日志）、`op-my16l44o-88aa59`（12-24 06:33Z，P1 triage）。
> **v4 结论（2026-12-24）**：12-23 v3 的 P2「撤回/取消」被 12-24 新证据取代——低 IO 下走
> `klines_pkey` 52.010 ms 仍成立，但 12-24 高 IO（leaf PSI full avg10=41.28 / load 6.13）下同一 console SQL
> 实测 **25.2 s**，再次触发 `fresh_tw_intraday` P1。**P2 重开为最小 DDL**：部分覆盖索引
> `idx_klines_tw_1m_ts_code ON public.klines (market, period, ts) INCLUDE (code) WHERE market='tw' AND period='1m'`
> （`CREATE INDEX CONCURRENTLY`，不进 `migrations/`；回滚 `DROP INDEX CONCURRENTLY IF EXISTS`；不删行/不 VACUUM/不改表结构）。
> 执行仍只能由 `ops@infra` 低峰 `ops_request → 批准 → ops_apply`；本文件仅规划/docs。
> TW 1m `pg_retention` 清理链路（§8）：每日 10:20Z timer 已带 `--apply --status-file`；最近 12-23 10:44Z 轮次
> 总体 `exit 3`（3 项 verify_failed，属其它表；具体 3 项与 `klines:1m:tw` 明细需 ops 只读解析）；
> **「TW 1m 已正常删除」目前未经日志证据证实，按 fail-closed 待核实**；受控 scoped apply 只在 verify-only 全 `verified`
> 且确认未删后于同一低峰窗口执行。
> 关联：`PLAN.md` § M10（v4）、`TODO-M10.md`（v4）、根仓 `docs/agent-questions.md` Q-root-129、D173。

---

## 1. 问题与目标

- console `/api/v2/ops` 的 `freshness[source=tw_intraday]` 用 psycopg 服务端聚合（5 s 预算）：
  ```sql
  SELECT max(ts), count(DISTINCT code) FROM klines
  WHERE market = 'tw' AND period = '1m';
  ```
  2026-12-23 01:57:55Z 自检 P1：`latest=None`、`detail=psql 查询超过 5 s`；12-23 05:11Z 低 IO 实测 52.010 ms
  （v3 据此撤回 P2）。**2026-12-24 约 06:2xZ 自检 P1 `babc59555` 复现：同一查询耗时 25.2 s**（数据本身正常，
  05:30Z=台股收盘、200 codes；leaf PSI full avg10=41.28、load 6.13）。06:33Z 只读 triage（`op-my16l44o`）：
  load 6.68/6.70/6.45，PSI some avg10=42.31 / full avg10=32.58，`SELECT 1` 88 ms / 489 ms——连接本身尚可，
  慢在扫描 `klines` 的 TW 1m 切片。
- 目标：
  1. 让 `tw_intraday` 真实 SQL 在高 IO 下也有足够余量（不再 P1）：用 Q-root-129 已批的 `(market,period,ts)`
     覆盖/部分索引把 TW 1m 切片从 158 MB 的 `klines_pkey`（shared hit=1401 页）缩到独立有序小索引
     （预估 7–12 MB），降低磁盘 IO/缓存抖动敏感度；
  2. 核实并收口 TW 1m 在线表 7 天保留清理链路（§8），避免 TW 1m 无界增长放大扫描量。
- 非目标：不改查询语义/console 超时/字段、不加 expected；不改 `retention_days`（7 天）、不绕过 retention 守卫；
  不 VACUUM FULL/重写表；不改 `src/**`/`tests/**`/`migrations/0001_init.sql`；不删行、不手改 DB。

## 2. 只读事实（v4）

| 项 | 值 | 来源 |
|---|---|---|
| 总大小 | `pg_total_relation_size` = **448 MB**（heap 257 MB / indexes 192 MB） | `op-mxzo3ycv`（12-23 05:12Z） |
| 物理列 | `market, code, period, ts, open, high, low, close, volume, amount, turnover, pre_close` | `op-mxzix4od` |
| 线上索引 | `klines_pkey` = `UNIQUE (market, code, period, ts)` primary/valid/ready **158 MB**（与 `migrations/0001` 一致）；`idx_klines_ts (ts)` 34 MB | `op-mxzo3ycv` |
| TW 1m 切片（12-23 05:11Z） | `min(ts)`=12-15 00:56Z → `max(ts)`=12-22 05:30Z，**155,548 行 / 220 codes** | `op-mxzo3ycv` |
| VM/统计（12-23 05:11Z） | `relpages=32845 reltuples=562864 relallvisible=31995 allvis_frac=0.9741`；live 563,659 / dead 5,813；`last_autovacuum` 12-22 10:51:46Z、`last_autoanalyze` 12-23 05:01:22Z | `op-mxzo3ycv` |
| 低 IO 真实 SQL（12-23 05:11Z） | `Index Only Scan using klines_pkey`，`Index Cond: (market='tw') AND (period='1m')`，rows=155548，**52.010 ms**，Heap Fetches 0，Buffers shared hit=1401（P0 复核 52.838 ms） | `op-mxzo3ycv`、`op-mxzo4d4l` |
| 高 IO 复现（12-24 06:2xZ） | 同一 SQL **25.2 s**；leaf PSI full avg10=41.28、load 6.13；数据正常（05:30Z=TW 收盘 200 codes） | main `msg-20261224-357915-7x7v` |
| P1 只读 triage（12-24 06:33Z） | load 6.68/6.70/6.45；PSI some avg10=42.31 avg60=45.17，full avg10=32.58 avg60=35.97；`SELECT 1` 88 ms / 489 ms | `op-my16l44o-88aa59` |
| TW 1m 写入 | `build_tw_intraday_bars.py` 工作日 06:00 UTC 按日 `DELETE`+`INSERT`（≈26k 行/日），并发布 canonical `tw/bars_1m` | 读码 |
| A 股写入 | `Pipeline` 每轮（≈3.5 s）对 200 只 active/finalized klines `INSERT ... ON CONFLICT DO UPDATE` | 读码 |
| retention 策略 | `klines:1m:tw`：7 天、enabled=true、allow_migrating=true、batch 10000、`verify_existing`、canonical `tw/bars_1m`（8 列）；`klines:1m:tw` 物理列按实际表自适应（M62） | `market_data/docs/retention-policy.yaml`、`scripts/pg_retention.py` |

### 2.1 结论演进（v1 → v4）

1. v1（12-23 上午前）称「缺 `(market,period,ts)` 索引 → 全表顺扫」——**已撤回**：planner 实际走
   `klines_pkey` 的 Index Only Scan。
2. v2 暂缓待实测；v3（12-23 13:3x CST）以 12-23 05:11Z 低 IO 实测 52.010 ms / Heap Fetches 0 判**P2 撤回/取消**，
   并归因 12-23 01:57Z P1 为高 IO 争用。
3. **v4（12-24）P2 重开**：12-24 06:2xZ 同一 SQL 在高 IO 下 25.2 s，说明「低 IO 52 ms」不代表高 IO 有足够余量；
   `klines_pkey` 的 TW 切片需读 1401 页且与全表共享 158 MB 索引，IO 压力下退化严重。按 Q-root-129 已批方案建
   **部分覆盖索引**（只含 TW 1m 行，约 7–12 MB），把该查询的页读/缓存占用降一个量级；不 VACUUM、不改统计/查询语义。
4. `max(ts)` 单查反而慢（12-23 05:11Z：`Index Scan Backward using idx_klines_ts` + filter，Rows Removed by Filter 17919，
   759.767 ms）——**不建议**把 console 查询拆成单查；新部分索引带 `(market, period, ts)`，若未来另议只查 `max(ts)`
   也需先实测，不在本 M 改 console。

## 3. 最小 DDL（v4，active 草案；待 ops 低峰执行）

正向：`docs/sql/0002_klines_tw_1m_idx.sql`

```sql
SET statement_timeout = 0;
SET lock_timeout = '5s';

CREATE INDEX CONCURRENTLY idx_klines_tw_1m_ts_code
    ON public.klines (market, period, ts) INCLUDE (code)
    WHERE market = 'tw' AND period = '1m';

RESET lock_timeout;
```

回滚：`docs/sql/0002_klines_tw_1m_idx_rollback.sql`

```sql
SET statement_timeout = 0;
SET lock_timeout = '5s';

DROP INDEX CONCURRENTLY IF EXISTS public.idx_klines_tw_1m_ts_code;

RESET lock_timeout;
```

设计说明：

- **为何是覆盖 + 部分**：查询只需 `max(ts)`、`count(DISTINCT code)`，过滤条件恰为 `market='tw' AND period='1m'`；
  部分谓词与查询 WHERE 完全匹配，planner 可匹配该部分索引；`INCLUDE (code)` 使聚合可 index-only；
  btree 键 `(market, period, ts)` 与 Q-root-129 / D173 §5 已批形状一致。
- **为何不用 `IF NOT EXISTS`**：`CREATE INDEX CONCURRENTLY` 中止/失败会留下同名 `indisvalid=false` 索引，`IF NOT EXISTS`
  会静默跳过而不重建；预检必须先查 `pg_index`，若有 INVALID 残留先跑回滚脚本再重试。
- **不进 `migrations/`**：`main.rs` 启动即 `db.migrate()`（`sqlx::migrate!()` 编译期嵌入，默认事务内跑迁移）；
  普通 `CREATE INDEX` 会阻塞写，且构建 IO 会绑到下次部署/重启；`migrations/0001_init.sql` 绝不修改（checksum）。
- **执行方式**：真实 psql、**不在事务块内**（禁止 `BEGIN/COMMIT`/`--single-transaction`）；脚本 `SET lock_timeout='5s'`
  快速失败；ops 外层加 `timeout 240`。
- **不删行/不手改 DB/不 VACUUM**：索引只是新增对象；失败/回滚只删该索引。

历史候选对照（仅留档，不采用）：

| 候选 | DDL | 结论 |
|---|---|---|
| **P-full（v4 采用）** | `(market, period, ts) INCLUDE (code) WHERE market='tw' AND period='1m'` | **active 草案**（~7–12 MB） |
| P-min | `(ts) INCLUDE (code) WHERE market='tw' AND period='1m'` | 不采用（非 Q-root-129 已批形状） |
| F 全覆盖 | `(market, period, ts) INCLUDE (code)` | 不做（写放大，A 股写入持续） |
| N 非覆盖部分 | `(market, period, ts) WHERE ...` | 不做（`INCLUDE (code)` 才能 index-only） |

## 4. EXPLAIN 实测与验收判据

### 4.1 变更前基线（只读，已实测；v4 复用）

12-23 05:11Z `op-mxzo3ycv-5ffd4f`（低 IO）：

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

12-24 06:2xZ 高 IO（PSI full avg10=41.28 / load 6.13）：同查询 **25.2 s**（main P1 triage；尚未重跑 EXPLAIN）。
说明低 IO 下 52 ms 的余量在高 IO 争用下不足。**要求 ops 执行前在低峰窗口重跑一次基线 EXPLAIN（§7.2）留档**。

### 4.2 变更后验收判据（ops 只读复核）

- 索引存在且 `indisvalid=true`、`indisready=true`；大小符合预期（约 7–12 MB，记录实际值）；
- 真实 console SQL 的 `EXPLAIN (ANALYZE, BUFFERS, TIMING)` 计划含 `Index Only Scan using idx_klines_tw_1m_ts_code`
  （或等价走新索引的 Index Only Scan），无 `Seq Scan`；`Heap Fetches` 接近 0（TW 最新一日构建后少量可接受，记录值）；
  `Buffers` 共享命中显著小于 1401（目标 <~300 页，仅作观察口径）；低负载 `Execution Time < 0.2 s`（目标 <100 ms）；
- `/api/v2/ops` 200，`freshness[source=tw_intraday]` 的 `latest` 非空、无 `psql 查询超过 5 s`；
  下一次 selfcheck tick `fresh_tw_intraday` ok；
- 表行数/`min(ts)`/`max(ts)` 在 DDL 前后一致（只加索引，不动数据）；`pg_stat_progress_create_index` 无进行中；
- **高 IO 复验**：若执行后 leaf PSI full avg10 仍高（或下一个高 IO 时段），同 SQL 耗时应明显低于 25.2 s
  （目标仍 <1 s）；否则记录实测并回报 main/plan 再评估（不改 console 超时/不加 expected）。

## 5. 迁移文件 / 回滚

- `docs/sql/0002_klines_tw_1m_idx.sql`：**v4 active**（v3 曾标历史/未执行/已取消；现按 12-24 P1 重开）。
- `docs/sql/0002_klines_tw_1m_idx_rollback.sql`：**v4 active**；`DROP INDEX CONCURRENTLY IF EXISTS public.idx_klines_tw_1m_ts_code;`
  同样不得在事务内；可清理 INVALID 残留；不动行。
- **暂不入 `migrations/`**：成功执行后如需防重启丢失，另立幂等守卫迁移小项（先方案报批）；`migrations/0001_init.sql` 绝不修改。
- 若未来改名/改形状，必须同步更新两个脚本与审批文本后再执行，不得直接套用旧脚本。

## 6. 锁 / 耗时 / IO 风险评估

| 风险 | 评估 | 缓解 |
|---|---|---|
| 锁 | CIC 持 `SHARE UPDATE EXCLUSIVE`：不阻塞 SELECT/INSERT/UPDATE/DELETE；阻塞 DDL/VACUUM/其它 CIC；开始/结束阶段等旧快照长事务 | 低峰；预检 `pg_stat_activity` 无长事务（`oldest_xact` 尽量 <30s）；`lock_timeout='5s'` 快速失败；不与 VACUUM/ANALYZE/pg_retention 并发 |
| 耗时/IO | 部分索引读 heap 两次（~155–207k TW 1m 行，heap 257 MB 中分散页）+ 小排序 + 写 ~7–12 MB 索引；低 IO 预期秒级到数十秒；高 IO 下可能更慢 | 等 leaf PSI full avg10 <15%、load 回落；避开 05:55–06:15Z（TW 1m DELETE+INSERT 重建）、07:00Z A 股 finalize、09:40–10:40Z（archive/export/retention）、01:30–07:00Z 高频写盘主要时段；外层 `timeout 240`；监控 `pg_stat_progress_create_index` |
| 失败残留 | CIC 取消/失败留 `indisvalid=false` 同名索引（planner 忽略但占空间；本脚本无 IF NOT EXISTS 会报重复名） | 失败先跑回滚 `DROP INDEX CONCURRENTLY IF EXISTS` 确认无 INVALID，再重试；回滚只删索引不动数据 |
| 数据一致性 | 只加索引；TW 重建（DELETE+INSERT）期间建索引会有并发写，CIC 处理并发写安全但可能更慢/失败 | 避开 05:55–06:15Z；执行后核对行数/`min(ts)`/`max(ts)` 与前后一致 |
| 统计/planner 不选新索引 | 统计未更新；新索引极小，planner 可能因代价/统计选 pkey（尤其 `rows` 估计偏差） | 执行后 `EXPLAIN` 验证；若未选用，只读记录计划与 `EXPLAIN (ANALYZE, BUFFERS)` 实测，另报 plan（必要时独立 `ANALYZE public.klines` 非 DDL 方案先报批，不在本 op 内做） |
| 回滚 | 回滚只删索引；删后回到 v3 行为（低 IO 52 ms，高 IO 仍可能慢） | 保留 P1 监控；若回滚则回报 main，按 Q-root-129 重新评估（如 console 查询改写） |

## 7. 给 `ops@infra` 的执行单（低峰条件窗口；只读预检→应用→只读复核）

> 由 `ops@infra` 自行发起 `ops_request → 用户/main 批准 → ops_apply`；plan 不 ssh、不代发、不代批。
> 全部用容器内 psql：`docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider -X -v ON_ERROR_STOP=1`。
> 不打印 DSN/密钥；不删行；不手改 DB。**前置条件不满足就顺延，不硬闯。**

### 7.1 只读预检（可在窗口前任何时间做，0 副作用）

```sql
-- (a) 无同名/INVALID 索引、无进行中的 CIC
SELECT c.relname, i.indisvalid, i.indisready, i.indisprimary,
       pg_get_indexdef(i.indexrelid) AS def,
       pg_size_pretty(pg_relation_size(i.indexrelid)) AS size
FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
WHERE i.indrelid = 'public.klines'::regclass ORDER BY 1;
SELECT count(*) AS cic_in_progress FROM pg_stat_progress_create_index;

-- (b) 无长事务（oldest_xact 尽量 <30s）
SELECT state, count(*) FROM pg_stat_activity
WHERE datname = 'stock_a_spider' GROUP BY 1 ORDER BY 2 DESC;
SELECT pid, state, now() - xact_start AS age, left(query, 80) AS q
FROM pg_stat_activity
WHERE datname = 'stock_a_spider' AND state <> 'idle'
ORDER BY age DESC NULLS LAST LIMIT 5;

-- (c) 基线数据/大小（记录）
SELECT count(*) AS tw_1m_rows, count(DISTINCT code) AS codes, min(ts), max(ts)
FROM public.klines WHERE market = 'tw' AND period = '1m';
SELECT pg_size_pretty(pg_relation_size('public.klines')) AS heap,
       pg_size_pretty(pg_indexes_size('public.klines')) AS indexes,
       pg_size_pretty(pg_total_relation_size('public.klines')) AS total;
```

Leaf IO/PSI/负荷只读：`cat /proc/loadavg; head -2 /proc/pressure/io`（**执行门槛：PSI full avg10 < 15% 且 load 明显回落**；
12-24 06:33Z 实测 full avg10=32.58、load 6.68，仍偏高，不达标不顺延不执行）。

索引名 `idx_klines_tw_1m_ts_code` 已存在且 valid → **停止并上报**（不重复建）；存在但 `indisvalid=false` → 先跑 §7.5 回滚再回到 §7.2 重新申请/执行。
`cic_in_progress > 0` 或存在长事务 → 等待/顺延。

### 7.2 执行前基线 EXPLAIN（只读，低峰窗口；留档）

```sql
SET statement_timeout = '60s';
EXPLAIN (ANALYZE, BUFFERS, TIMING)
SELECT max(ts), count(DISTINCT code) FROM public.klines
WHERE market = 'tw' AND period = '1m';
```

记录：计划节点、`Index Cond`、`Heap Fetches`、`Buffers`（shared hit/read）、`Execution Time`。
若此时已经比 12-24 06:2xZ 快但 PSI 达标，仍按计划执行（根因治理目标不是只看一次实测）。

### 7.3 应用 DDL（低峰条件窗口；需独立 `ops_request` 批准）

执行窗口建议（条件窗口，非硬钟点）：**首选 2026-12-24 11:00–12:30Z（19:00–20:30 CST）**；备选 2026-12-25 00:30–01:15Z 或周末低峰。
避开：05:55–06:15Z（TW 1m 重建）、07:00Z 前后（A 股 finalize）、09:40–10:40Z（archive/export/retention）、01:30–07:00Z 高频写盘主要时段；
不与 `pg_retention --apply`、VACUUM/ANALYZE 并发。执行前再查一次 PSI/load 与 §7.1 (a)(b)。

```sh
timeout 240 docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider \
  -X -v ON_ERROR_STOP=1 < docs/sql/0002_klines_tw_1m_idx.sql
echo "DDL_RC=$?"
```

（脚本内无 `BEGIN/COMMIT`，CIC 在事务块外运行；ops 按自己流程把脚本拷到 leaf 临时路径再喂给 psql。）
失败/超时：不要立刻重试；先跑 §7.5 回滚，查 `pg_stat_progress_create_index` / `pg_stat_activity` / 日志错误，回报 main/plan。

### 7.4 执行后只读复核 + 端到端

```sql
-- (a) 索引有效/大小/定义
SELECT c.relname, i.indisvalid, i.indisready, pg_get_indexdef(i.indexrelid) AS def,
       pg_size_pretty(pg_relation_size(i.indexrelid)) AS size
FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
WHERE i.indrelid = 'public.klines'::regclass ORDER BY 1;

-- (b) 行数/范围不变（只加索引，不动数据）
SELECT count(*) AS tw_1m_rows, count(DISTINCT code) AS codes, min(ts), max(ts)
FROM public.klines WHERE market = 'tw' AND period = '1m';

-- (c) 真实 console SQL 计划与耗时
SET statement_timeout = '60s';
EXPLAIN (ANALYZE, BUFFERS, TIMING)
SELECT max(ts), count(DISTINCT code) FROM public.klines
WHERE market = 'tw' AND period = '1m';
```

```sh
ssh leaf 'curl -s http://127.0.0.1:8501/api/v2/ops | jq "{overall, tw: (.freshness[]|select(.source==\"tw_intraday\"))}"'
```

判据见 §4.2；下一 selfcheck tick 观察 `fresh_tw_intraday` ok；将结果（含 EXPLAIN 文本、索引大小、前后行数）回报 main/plan 供 T6 收口。

### 7.5 回滚（只删索引，不动行）

```sh
timeout 120 docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider \
  -X -v ON_ERROR_STOP=1 < docs/sql/0002_klines_tw_1m_idx_rollback.sql
echo "ROLLBACK_RC=$?"
```

回滚后复核：§7.4 (a) 中 `idx_klines_tw_1m_ts_code` 不存在；行数/范围不变；`/api/v2/ops` 200。

### 7.6 给 `ops@infra` 的 `ops_request` 建议（由 ops 自行发起并执行）

- **target**：leaf（192.168.0.109）→ Docker 容器 `stock_a_spider_pg`，数据库 `stock_a_spider`（PostgreSQL 16，superuser `postgres`）；
  脚本 `stock_a_spider/docs/sql/0002_klines_tw_1m_idx.sql`（sha256 由 ops 在 apply 前记录）。
- **command**（建议形态，ops 可包装为 bounded 脚本并记录 artifact sha）：
  1. 只读预检 §7.1 + 基线 EXPLAIN §7.2 + leaf PSI/load（不达标 aborts 并报告）；
  2. `timeout 240 docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider -X -v ON_ERROR_STOP=1 < 0002_klines_tw_1m_idx.sql`；
  3. 只读复核 §7.4（含 `EXPLAIN (ANALYZE, BUFFERS, TIMING)` 与 `/api/v2/ops`）。
- **reason**：2026-12-24 自检 P1 `babc59555`：console `tw_intraday` 真实 SQL 在高 IO（PSI full avg10=41.28 / load 6.13）
  下耗时 25.2 s；低 IO 虽 52 ms 但依赖 158 MB `klines_pkey` 读 1401 页。Q-root-129 选项 B 已批
  `(market,period,ts)` 覆盖/部分索引；新索引 ~7–12 MB、只含 TW 1m，降低高 IO 敏感度。不删行、不改表结构、不改 console。
- **rollback**：同一 psql 执行 `docs/sql/0002_klines_tw_1m_idx_rollback.sql`（`DROP INDEX CONCURRENTLY IF EXISTS public.idx_klines_tw_1m_ts_code;`），
  只删索引、不动行；失败/中止残留的 INVALID 索引也用同一回滚清理后再重试。回滚后复核 §7.5。

## 8. TW 1m 在线表 `pg_retention` 清理链路核实（v4 结论）

### 8.1 已核实（代码/文档/ops 只读证据）

- **策略**：`market_data/docs/retention-policy.yaml` 的 `klines:1m:tw`：`retention_days: 7`、`enabled: true`、
  `allow_migrating: true`、`batch_size: 10000`；`TABLES["klines:1m:tw"]` → `dataset_id=tw/bars_1m`（8 列：`symbol/date/ts/open/high/low/close/volume`），
  `timezone=Asia/Taipei`，模式 `verify_existing`（PG 行 ⊆ canonical 且预期单元完整才删；失败 fail-closed 保留 + 告警）。
- **调度链路（现行）**：`pg-retention.timer`（`OnCalendar=*-*-* 10:20:00 UTC`，`Persistent=true`，enabled+active）
  → `pg-retention.service` → `/home/jas/bin/pg_retention_daily.sh` →
  `scripts/pg_retention.py --config docs/retention-policy.yaml --json --start "$S" --end "$E" --apply --status-file /home/jas/data/state/pg_retention_status.json`
  （日志追加 `~/data/offline/logs/pg_retention.log`；rc≠0 走 alerts）。`S`=21 天前、`E`=昨天（UTC）；leaf 时区 UTC。
  **现行 timer 是 `--apply`，不是 dry-run**（Q-root-129 早期「仅 dry-run」说法已被 D173 11:05 CST 纠正）。
  10:30Z `retention-status-check.timer` 巡检状态文件并 `--alert`。
- **删除实现**：M68 起删除走真实 `psql DELETE`（分批、可重入）；历史 `Binder Error: ctid not found`（11-30..12-04）为 M68 前
  DuckDB DELETE 旧日志，非现行路径。M62 表级错误隔离：单表异常只记 `failed` 不删，其它表继续；M63 `--verify-only` 只读校验。
- **最近状态（ops `op-my0xm7hd-f3c3fd`，12-24 02:21Z 只读）**：`pg_retention_status.json` 生成于 **2026-12-23T10:44:46Z**，
  `mode=apply`、`ok=false`、`exit_code=3`、`results=147`、`summary={empty:83, migrating:9, no_dataset:21, verified:5, verify_failed:3, within_retention:26}`；
  前一轮（12-22T10:53:05Z）`exit 3`（`verify_failed=2, migrating=8`）。整体 exit 3 来自其它表的已知 verify 缺口
  （历史已知：`equity_daily 12-21/12-22` no common columns/pg 5 行；`quote_samples 12-16` 缺 2200 行；`klines:5m:cn 12-14` 等，明细以 plan@market_data 为准）。
- **12-23 05:11Z 数据观察**：TW 1m 155,548 行覆盖 12-15 00:56Z..12-22 05:30Z；按 7 天保留，12-23 的过期日为 ≤12-15。
  05:11Z 时 12-15 行仍在，但那是 12-23 10:20Z apply 轮次**之前**的读数，**不能**据此判定清理失败。
- **未核实（关键缺口）**：12-23 10:44Z 轮次（及更早轮次）中 `klines:1m:tw` 每条的 `status/skipped_reason/deleted/pg_rows`
  尚未被解析；12-24 10:20Z 轮次运行后最新状态/水位也未读取。因此 **「TW 1m 当前是否正常删除」尚无日志证据，按未证实处理**。

### 8.2 待 ops 只读核实（可立即做；不写/不删）

1. 解析最近日志 JSON 里 `table=="klines:1m:tw"` 的结果（只读）：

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
            if r.get("table")=="klines:1m:tw" and r.get("day","")>="2026-12-15":
                print(i, d.get("mode"), d.get("exit_code"), r.get("day"), r.get("status"), r.get("skipped_reason"), r.get("pg_rows"), r.get("deleted"), str(r.get("detail"))[:100])
PY'
```

2. 读取状态文件中 `klines:1m:tw` 分项（同上字段）与最新 `generated_at/exit_code/summary`；
3. 只读当前切片水位：`SELECT count(*), count(DISTINCT code), min(ts), max(ts) FROM klines WHERE market='tw' AND period='1m';`
   并核对是否仍含 12-15 / 12-16（若 12-24 10:20Z 轮次已跑，过期日应为 ≤12-16）；
4. 只读 verify-only（不删）：
   ```sh
   cd /home/jas/apps/market_data && set -a && . "$HOME/.config/market_data/env" && set +a
   .venv/bin/python scripts/pg_retention.py --tables klines:1m:tw --verify-only --json
   ```
   记录每个过期日（按执行日 `today-7` 计）的 `status`、`pg_rows`、`detail`；任何 `verify_failed/missing_unit/failed` → 停止并上报，
   先由 plan@market_data 查 canonical `tw/bars_1m` 对应日单元完整性/行对齐；**绝不绕过守卫**。

### 8.3 同窗口受控清理（仅当前置全部满足；独立 `ops_request`）

前提：§8.2 显示过期日（12-24 为 2026-12-15、2026-12-16）仍未被 timer 自动删除，**且** verify-only 对所有这些过期日全部 `verified`、
0 `verify_failed/missing_unit/failed`。若日志已证明 timer 正常删除，只记录结果，无需手动 apply。

```sh
cd /home/jas/apps/market_data && set -a && . "$HOME/.config/market_data/env" && set +a
.venv/bin/python scripts/pg_retention.py --tables klines:1m:tw \
  --start 2026-12-15 --end 2026-12-16 \
  --apply --status-file /home/jas/data/state/pg_retention_tw_apply_20261224.json --json
```

（独立 status 文件，不覆盖 timer 状态；`--start/--end` 按执行日实际过期日重算；失败 fail-closed 可重入；不改 7 天、不改 timer/自动删除。）
随后只读复核：`SELECT count(*), min(ts), max(ts) FROM klines WHERE market='tw' AND period='1m';` 及 `/api/v2/ops`。

- **ops_request 建议（retention 项，独立于索引 DDL）**：
  - target：leaf `/home/jas/apps/market_data`（用户 `jas`，market_data venv；只读解析 + 条件 scoped apply）。
  - command：§8.2 只读解析/verify-only；仅当全 `verified` 才 §8.3 scoped apply；末尾只读水位复核。
  - reason：Q-root-129 / D173 要求根因一并闭环；TW 1m 在线表 7 天保留链路需日志证据并清理过期日；不删行（除非 verified），不手改 DB。
  - rollback：数据删除类无回滚（canonical `tw/bars_1m` 保留全历史，必要时由 plan@market_data 另行批准重导）；本 op 前只读解析/verify-only 零副作用；
    若 apply 中任何异常停止，不重试，记录状态文件并上报。

### 8.4 受控定期 apply 机制评估（维持现状；加固另报批）

- 现行机制已是受控定期 apply：每日 10:20 UTC `--apply` + `--status-file` + fail-closed 守卫 + 10:30Z 状态巡检告警；
  窗口 21 天前→昨天；`equity_daily` 仍 `allow_migrating:false` 只验不删；`quotes` `no_dataset` 保行。
- **建议保持机制不变**：不改 7 天、不扩大自动删除范围、不擅改 timer。可选加固（另行批准）：失败告警标题带 verify 计数；
  TW 1m 最早日水位增长监控（>8 天前 alert）；`--tables` 显式白名单。若日志显示 12-19 以来 TW 1m 从未删除：先查 canonical `tw/bars_1m`
  生产者/缺口（归 plan@market_data），再恢复自动删除。

### 8.5 与 `plan@market_data` 的对齐点（需 main 转达；plan 不能跨仓直发消息）

> 按严格阶梯，`plan@stock_a_spider` 不能直接给 `plan@market_data` 发消息（ACL 拒绝）；以下请 main 转达并汇总答复。

1. **TW 1m retention 现状**：确认 10:20Z wrapper 实参（S=21 天前 / E=昨天 / `--apply --status-file`）与现行部署 sha；
   `klines:1m:tw` 在 12-23 10:44Z 轮次及更早轮次的 `status/deleted/skipped_reason`；12-15/12-16 过期日是否仍保留；
   canonical `tw/bars_1m` 对应日是否完整（有无已知缺口）。
2. **待修项**：M62/M63/M68 之后是否还有与 `klines:1m:tw` 相关的 pg_retention 代码/配置待修或待部署会阻塞 apply。
3. **同窗口动作**：是否同意 ops 先只读解析 + verify-only，全 `verified` 且确认未删才做 scoped apply（独立 status 文件、不改 7 天/timer）；
   顺序建议先索引 DDL 后 retention apply（互不依赖）。
4. **文档漂移**：`market_data/docs/pg-retention.md` 写「TW 切片没有 `period` 列（周期列叫 `interval`）」，但
   `stock_a_spider/migrations/0001_init.sql` 及 12-23 ops 实测 EXPLAIN 的 `Index Cond` 都是 `period`（`public.klines.period`）；
   M62 自适应按实际物理列过滤不受影响。请确认是文档滞后还是另有表/环境差异并校正文档。
5. **ETA/owner**：plan@market_data 侧 owner 与能否赶上今日 11:00–12:30Z 低峰窗口；若不能，给出最早 ETA。

## 9. 里程碑 / ETA / 分工（M10 v4）

| 项 | owner | 状态 / ETA（UTC） |
|---|---|---|
| DDL/回滚脚本 + 本文档 v4 + TODO/PLAN 更新（只读/规划，无写入生产） | plan@stock_a_spider | **完成**：2026-12-24 ~07:00Z 交 main（本文件） |
| 与 plan@market_data 对齐（§8.5） | main 转达 → plan@market_data 答复 | 请求今日 08:00Z 前答复；最迟不晚于低峰窗口前 |
| 只读预检（§7.1/§7.2 基线 + §8.2 日志解析/verify-only） | ops@infra（独立 ops_request） | 可立即做；ETA 0.5–1h（今日 08:00Z 前） |
| 索引 DDL 低峰执行（§7.3）+ 复核（§7.4） | ops@infra（ops_request → 批准 → ops_apply） | 前置 PSI full avg10<15% + 无长事务；**首选今日 11:00–12:30Z（19:00–20:30 CST）**；备选 12-25 00:30–01:15Z 或周末 |
| TW 1m scoped retention apply（仅条件满足，§8.3） | ops@infra（独立 ops_request） | 与索引同窗口，索引后 15–30min；verify 不通过则停并转 plan@market_data |
| 只读收口（下一 selfcheck tick + 次日 06:00Z TW 重建后复测） | ops@infra / plan@stock_a_spider | apply 后 1h 内 + 12-25 上午；T6 回填本文档 |

- 本 M **docs/ops-only**，`tdd: false`，无需 spawn todo/test 写代码；`migrations/`、`src/**`、`tests/**`、Cargo/config 均不改。
- 若低峰条件不满足、或 ops 预检发现 INVALID 残留/长事务/异常，顺延到下一个满足条件的低峰窗口，不硬闯、不跳过预检。
- 若索引建成后仍在高 IO 出现 P1，则 T6 记录实测并回报 main，按 Q-root-129 重新评估（不改 console 超时/字段、不加 expected）。

## 10. 待确认 / 风险

1. **索引效果上限**：新索引仍依赖 VM（Index Only Scan 非 all-visible 页会回表）；若高 IO 下仍慢，需另评估（如独立 `ANALYZE`、
   查询改写或资源调度），本 M 先交付已批的最小 DDL。
2. **CIC 与 A 股在线写并发**：CIC 不阻塞 DML，但高并发 upsert 下更慢/可能失败；低峰+避开高峰+失败即回滚。
3. **retention 未证实**：在 ops 日志解析/verify-only 回来前，不宣称 TW 1m 清理正常，也不宣称失败；按 fail-closed 处理。
4. **`period` vs `interval` 文档差异**：以线上实测 `period` 为准；DDL 谓词用 `period`（与 console SQL、0001 一致），请 plan@market_data 校正文档。
5. **`max(ts)` 单查**：759.767 ms 更慢，不建议改写为单查；如需改查询语义另走 main/console 批准。
