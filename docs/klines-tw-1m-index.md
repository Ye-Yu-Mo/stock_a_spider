# TW 1m ops 新鲜度：`klines` `(market,period,ts)` 覆盖/部分索引 + 保留清理机制评估

> 状态：**plan 草案（2026-12-23 10:5x CST）**；依据 D173 / Q-root-129（用户已批准 Q-console-030 选项 B，
> 原话「从根因上解决，不要治标不治本」）。**当前只读/方案阶段：未改 schema、未执行 DDL、未部署。**
> 角色：`plan@stock_a_spider`；执行：`ops@infra` 走 `ops_request → 用户批准 → ops_apply`；
> 低峰窗口 ≥ 13:35 CST（05:35Z）且 P4 高 IO 结束；不改 console 接口字段/超时语义、不加 expected。
> 关联：`PLAN.md` § M10、`TODO-M10.md`、根仓 `docs/agent-questions.md` Q-root-129、D173。

---

## 1. 问题与目标

- console `https://dash.jasxu.dpdns.org` 的 `/api/v2/ops` → `freshness[source=tw_intraday]` 用 psycopg 服务端聚合：
  ```sql
  SELECT max(ts), count(DISTINCT code) FROM klines
  WHERE market = 'tw' AND period = '1m';
  ```
  5 s 预算（`timeout` 5s）。2026-12-23 01:57:55Z 自检 P1：`latest=None`、`detail=psql 查询超过 5 s`
  （fp 3921340a2f0d9a38）；leaf 高 IO（P4/历史下载）下实测 >20 s 未返回；低负载/无争抢时可返回，
  属**已知会复现的根因**。
- 目标：用**最小、低写放大**的索引让该查询在低负载稳定 < 100 ms、高负载/高 IO 抖动下仍远低于 5 s；
  并同步核实/收口 TW 1m 在线表 7 天保留清理链路（F-tier 根因：表持续增长/膨胀会放大扫描成本）。
- 非目标：不改查询语义、不改 console 超时/字段、不加 expected；不改 retention_days（仍 7 天，D113）；
  不对 `klines` 做 VACUUM FULL / 重写；不碰 A 股在线写入链路。

## 2. 只读事实（2026-12-23，ops `op-mxzix4od-27c461` @ 02:47:40Z + 仓内代码）

| 项 | 值 | 来源 |
|---|---|---|
| 库/表 | `stock_a_spider.public.klines`，postgres:16-alpine（leaf 5432 容器 `stock_a_spider_pg`） | ops |
| 总大小 | `pg_total_relation_size` = **448 MB**（470,163,456 B；**含所有索引**；heap 单独大小未测，见 §7 precheck） | ops |
| 物理列 | `market, code, period, ts, open, high, low, close, volume, amount, turnover, pre_close`（**有 `period` 列**；旧文档里的 `interval` 不适用于线上） | ops |
| TW 1m 切片 | `min(ts)=1797296160000`（2026-12-15T00:56Z / 08:56 CST）→ `max(ts)=1797917400000`（2026-12-22T05:30Z / 13:30 CST），`count=155,548`（约 6 个交易日、~25.9k 行/交易日） | ops |
| 既有索引（triage 结论） | 仅 `PRIMARY KEY (market, code, period, ts)` 与 `idx_klines_ts (ts)`；**无** `(market, period, ts)` 索引 | Q-root-129 只读 triage；ops precheck 再确认 |
| 查询谓词 | `market='tw' AND period='1m'`——选择性约 `155,548 / ≈556k`（reltuples 粗估，可能含死元组/统计滞后）≈ 28% | Q-root-129 + ops |
| TW 1m 写入 | `market_data/scripts/build_tw_intraday_bars.py` 工作日 06:00 UTC：按日 `DELETE FROM klines WHERE market='tw' AND period='1m' AND ts>=? AND ts<?` 后 `INSERT`（幂等重建，约 26k 行/日）；同批发布 canonical `tw/bars_1m` | 读码 |
| A 股写入 | `stock_a_spider` `Pipeline` 每轮（正常 ≈3.5 s）对 200 只标的的 active/finalized klines 做 `INSERT ... ON CONFLICT DO UPDATE`（`persist_cycle` → `upsert_kline_with_conn`） | 读码 `src/db.rs`、`src/pipeline.rs` |
| retention | policy `klines:1m:tw`：`retention_days: 7`、`enabled: true`、`allow_migrating: true`、`batch_size: 10000` | `market_data/docs/retention-policy.yaml` |

### 2.1 为什么现有索引救不了这条查询

- PK 前导列是 `market`，但第三列才是 `period`：`WHERE market='tw' AND period='1m'` 只能按 `market='tw'`
  前缀扫，`period` 不能作为连续范围；且 `count(DISTINCT code)` 需要读全量匹配行。
- `idx_klines_ts (ts)` 只有 `ts`，无 `market/period` 过滤，且聚合要读 `code`，只能回表。
- 表总大小 448 MB（含膨胀/死元组；build 每日 DELETE+INSERT、retention 批量 DELETE 都是碎片来源），
  高 IO 争抢时顺序扫/大量随机回表直接超 5 s。

## 3. 候选索引与推荐

### 3.1 候选

| 候选 | DDL（psql / CIC） | 匹配查询 | 预估条目/大小 | 构建 IO | 写入维护 |
|---|---|---|---|---|---|
| **P（推荐）覆盖 + 部分** | `CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_klines_tw_1m_ts_code ON public.klines (market, period, ts) INCLUDE (code) WHERE market = 'tw' AND period = '1m';` | 谓词被部分索引 predicate 精确蕴含；`ts` 取 max、`code` 在 INCLUDE，**Index Only Scan** | 155k–208k 条（7–8 个交易日）≈ **7–12 MB** | 两次扫 heap（读为主）+ 小排序（~5–10 MB temp）+ 写 ~10 MB 索引；估计 2–10 s（热）/ 10–60 s（余留 IO 争抢） | 仅 TW 1m 行（每日 06:00Z 重建 + 10:20Z retention 删除）触发；A 股 upsert **完全不受影响** |
| P-min 最小部分 | `... ON public.klines (ts) INCLUDE (code) WHERE market='tw' AND period='1m';` | 同上（market/period 是 predicate 常量） | 同上但少两列 ≈ 5–9 MB | 略小 | 同上 |
| F 全覆盖 | `CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_klines_market_period_ts_code ON public.klines (market, period, ts) INCLUDE (code);` | 任何 market/period 组合；也覆盖 A 股 1m/5m 类似聚合 | 全表 ≈556k+ 条（含膨胀）≈ **30–70 MB** | 扫全 heap + 写大索引，估计 15–90 s+；WAL 30–80 MB | 每次 A 股 cycle（~3.5 s）自身 upsert 也维护该索引（虽热点键 `ts` 不变可 HOT，仍放大写与膨胀风险） |
| N 非覆盖部分（不推荐） | `... ON public.klines (market, period, ts) WHERE market='tw' AND period='1m';` | 只能覆盖 `max(ts)`；`count(DISTINCT code)` 需回表 155k 行（VM 非全可见时随机 heap fetch） | ~6–9 MB | 中 | 低，但高 IO 下仍可能慢 |

> 说明：PG 16 支持 `INCLUDE` 与 `CREATE INDEX CONCURRENTLY`。`(market, period, ts)` 中
> `market/period` 在部分索引里是常量前缀，实际排序等价 `ts`；保留它们是为了与批准口径
> 「(market,period,ts) 覆盖/部分索引」一致、EXPLAIN/审计可读，代价仅 ~3–4 MB。

### 3.2 推荐：**P（部分覆盖索引）**，名字 `idx_klines_tw_1m_ts_code`

理由：

1. **精准命中唯一超时消费者**：console `tw_intraday` 是唯一已知 P1 查询（`market='tw' AND period='1m'`）；
   `WHERE` 谓词与索引 predicate 完全匹配，PG 可证明部分索引可用。
2. **体积/构建/IO 最小**：只索引 7–8 个交易日 TW 1m（~16–20 万行，< 12 MB），构建秒级、
   WAL 小；满足「低峰窗口 + 最小 IO 变更」。
3. **写放大最低**：A 股 klines 每 ~3.5 s 被 `persist_cycle` upsert（200 只 × 多周期），全覆盖索引
   会被持续修改；部分索引对 A 股行零开销，只在工作日 06:00Z 的 TW 重建/10:20Z 清理时变动。
4. **覆盖 `count(DISTINCT code)`**：`INCLUDE (code)` 让聚合走 Index Only Scan（`max(ts)` 取最右叶子，
   `count(DISTINCT code)` 只扫 ~1–2 千个索引页）；若 visibility map 未全可见，仅少量新近插入行需
   heap fetch（见 §7 `Heap Fetches`）。
5. **顺带受益**：`pg_retention` 对 `klines:1m:tw` 的按日 DELETE 子查询（`ts` 日窗口 + 同一谓词）可走
   该部分索引缩小查找，减少删除 IO/锁持有时间；不改变任何删除语义。

若以后 console/infra 出现其它 market/period 聚合慢，再评估 F（全覆盖）或第二个部分索引——两者互不冲突，
无需现在为未出现的查询付费。

## 4. EXPLAIN 对比（预期 + 待 ops 只读实测）

> plan 不 ssh，以下为基于 schema/统计的**预测计划**；实际 before/after 由 ops 在低峰窗口用只读
> `EXPLAIN (ANALYZE, BUFFERS)` 采集（命令见 §7），以实际输出为准。

### 4.1 现状（仅 PK + idx_klines_ts）

预测 PG 在 `market='tw'` + `period='1m'`（~28%）下选择以下之一：

```text
-- 可能 A（最常见：顺序扫）
Aggregate
  ->  Seq Scan on klines  (rows≈155548)
        Filter: ((market = 'tw'::text) AND (period = '1m'::text))
        Rows Removed by Filter: ≈400000
-- 可能 B（若 VM 可见性较好且估计选择率低）：
Aggregate
  ->  Index Only Scan using klines_pkey on klines
        Index Cond: (market = 'tw'::text)
        Filter: (period = '1m'::text)
        Heap Fetches: 未知（VM 未全可见时大量回表）
```

高 IO 争抢时，A 要触碰 448 MB 表（含索引/膨胀的 total relation size），B 要扫全部 TW 行 PK 并大量回表
——这正是 >20 s / 5 s 超时的来源。基线 plan 以 ops 实际抓取为准（见 §7.2）。

### 4.2 建索引后（候选 P）

```text
Aggregate  (cost=降低一个数量级)
  ->  Index Only Scan using idx_klines_tw_1m_ts_code on klines
        Index Cond: ((market = 'tw'::text) AND (period = '1m'::text))
        Heap Fetches: 0（或仅最近未 vacuum 的少量行）
```

预期：扫描 ~16–20 万索引条目 / 约 1–2 千索引页（8–12 MB），`Execution Time` 低负载 **< 100 ms**、
高 IO 余量下 < 1 s（5 s 预算内 5× 以上余量）；`Buffers: shared hit≈… read 很小`（仅索引页）。
验收判据（ops 记录）：计划含 `Index Only Scan using idx_klines_tw_1m_ts_code`、无 `Seq Scan on klines`、
`Execution Time` 低负载 < 0.2 s，且 `/api/v2/ops` 的 `tw_intraday` 行 `latest` 非空、无 timeout detail，
下一 selfcheck tick `fresh_tw_intraday` ok。

## 5. 迁移文件 / 回滚 / 为什么暂不入 `migrations/`

- 正向脚本（已写好、未执行）：`docs/sql/0002_klines_tw_1m_idx.sql`
  - `SET statement_timeout=0; SET lock_timeout='5s';` + `CREATE INDEX CONCURRENTLY IF NOT EXISTS ...` + `RESET`。
  - 运行方式：`psql -X -v ON_ERROR_STOP=1 -d "$PG_DSN" -f docs/sql/0002_klines_tw_1m_idx.sql`
    （**禁止** `BEGIN/COMMIT`、`--single-transaction`；CIC 不得在事务内）。
- 回滚脚本：`docs/sql/0002_klines_tw_1m_idx_rollback.sql`
  - `DROP INDEX CONCURRENTLY IF EXISTS public.idx_klines_tw_1m_ts_code;`（同样不得在事务内；
    可清掉 CIC 失败残留的 INVALID 索引；不动任何行、不丢数据）。
- **为什么现在不放进 `migrations/`**：`stock_a_spider` 启动时 `main.rs` 调 `db.migrate()`
  （`sqlx::migrate!()` 编译期嵌入 `migrations/`）。sqlx 默认把每个迁移包在事务里；
  若把普通 `CREATE INDEX` 放进迁移，下次 spider 启动会**在任意时刻阻塞写**（ShareLock）并可能拖慢启动；
  即使加 `-- no-transaction` 让 `CONCURRENTLY` 可跑，也会把高 IO 构建绑到「下次部署/重启」而非批准的
  低峰窗口，且迁移失败会让 `db.migrate().await?` 直接退出（spider 不可用）。因此：
  1. 本次由 ops 在批准窗口用 `docs/sql/` 脚本直接执行；
  2. ops 确认索引有效存在后，后续代码里程碑才可考虑补一个幂等守卫迁移（例如
     `DO $$ BEGIN IF NOT EXISTS (SELECT 1 FROM pg_indexes WHERE indexname='idx_klines_tw_1m_ts_code') THEN EXECUTE 'CREATE INDEX ...'; END IF; END $$;`），
     生产上命中已存在即跳过；**在 ops 应用前不提交任何 `migrations/` 改动**（列入 TODO-M10 T5，可选）。
- `migrations/0001_init.sql` **绝不修改**（已应用迁移的 checksum 变化会让 sqlx 启动报 VersionMismatch）。

## 6. 锁 / 耗时 / IO 风险与窗口

| 风险 | 评估 | 缓解 |
|---|---|---|
| 锁 | `CIC` 持 `SHARE UPDATE EXCLUSIVE`：**不阻塞** SELECT/INSERT/UPDATE/DELETE；阻塞 VACUUM/ANALYZE/DDL/其它 CIC。开始时等待旧快照事务结束（长查询/长事务会拖延 CIC 完成） | 低峰窗口；`lock_timeout=5s` 快速失败；执行前查 `pg_stat_activity` 无长事务；不并发跑 VACUUM/ANALYZE/pg_retention |
| 耗时 | 部分索引估计 2–10 s（热）/ 10–60 s（余留 IO 争抢）；CIC 等待快照可能额外拉长但不阻塞业务写 | 窗口内盯 `pg_stat_progress_create_index`（phase/rows） |
| IO | 读：两次 heap 扫（actual heap 大小待 precheck 实测；total 448 MB 含索引/膨胀）+ 小排序；写：~10 MB 索引 + ~10–15 MB WAL；**远小于**全表 VACUUM/全覆盖索引 | 在 P4 高 IO 结束之后；避免 05:55–06:10Z（TW 1m 重建 DELETE+INSERT）与 09:40–10:25Z（archive_daily + pg_retention） |
| 失败残留 | CIC 被取消/失败会留下 `indisvalid=false` 的索引（planner 忽略，但占空间；重跑 `IF NOT EXISTS` 会直接跳过！） | 失败后先查 `indisvalid`，**先跑回滚 `DROP INDEX CONCURRENTLY IF EXISTS` 再重试**；验收必须确认 `indisvalid=true` |
| 可见性 | Index Only Scan 的 `Heap Fetches` 若偏高（新插入/删除后 VM 未全可见），仍会回表 | VM 由 autovacuum 维护；`Heap Fetches` 仅影响少量新行；低峰可选 `ANALYZE public.klines`（轻，ShareUpdateExclusive，采样 ~3 万行）更新统计（不作为必做项） |
| 对 A 股在线的影响 | 不阻塞写；仅共享 IO/CPU（~秒级） | 窗口避开 A 股收盘 finalize（07:00Z）；不改 spider 配置/二进制 |

**建议窗口**：≥ 13:35 CST（05:35Z）且 ops 确认 P4 高 IO 已结束；首选 **05:40–05:55Z（13:40–13:55 CST）**
（在 06:00Z TW 重建之前）；若错过则 06:10–06:50Z（TW 重建完成、A 股尚未收盘 finalize）或下一个低峰；
避开 05:55–06:10Z、07:00Z 前后 finalize、09:40–10:25Z 导出/清理。
所有远端写操作只走 `ops_request → 用户批准 → ops_apply`。

## 7. 给 ops 的执行单（只读 precheck → apply → 验证 → 回滚）

> 每一步都由 `ops@infra` 通过 `ops_request` 发起并获批后执行；plan 不 ssh、不代发。命令里 DSN 用
> `~/.config/market_data/env` 的 `$PG_DSN`（不要打印 DSN）。psql 走 `docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider`。

### 7.0 只读 precheck（窗口前，可在当前只读阶段做）

```sql
-- 表/索引现状与统计
SELECT relpages, reltuples, n_live_tup, n_dead_tup, last_autovacuum, last_autoanalyze
FROM pg_class c LEFT JOIN pg_stat_user_tables s ON s.relid = c.oid
WHERE c.oid = 'public.klines'::regclass;
SELECT pg_size_pretty(pg_relation_size('public.klines')) AS heap,
       pg_size_pretty(pg_indexes_size('public.klines')) AS indexes,
       pg_size_pretty(pg_total_relation_size('public.klines')) AS total;
SELECT c.relname, i.indisvalid, i.indisready, pg_get_indexdef(i.indexrelid) AS def,
       pg_size_pretty(pg_relation_size(i.indexrelid)) AS size
FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
WHERE i.indrelid = 'public.klines'::regclass ORDER BY 1;
SELECT count(*) FILTER (WHERE state <> 'idle') AS active,
       max(now() - xact_start) AS oldest_xact
FROM pg_stat_activity WHERE datname = 'stock_a_spider';
```
并确认无 `idx_klines_tw_1m_ts_code`（或上次失败 INVALID 残留）。

### 7.1 基线 EXPLAIN（只读，低峰窗口；可能 >5 s，加超时保护）

```sql
SET statement_timeout = '60s';
EXPLAIN (ANALYZE, BUFFERS, TIMING) SELECT max(ts), count(DISTINCT code) FROM klines
WHERE market = 'tw' AND period = '1m';
```
记录 JSON/文本输出（plan、Execution Time、Buffers）作为对比基线。

### 7.2 应用（批准后，低峰窗口）

```sh
psql -X -v ON_ERROR_STOP=1 -d "$PG_DSN" -f docs/sql/0002_klines_tw_1m_idx.sql
```
（脚本不带 `BEGIN`；执行后若报错/超时：先跑 7.5 回滚确认无 INVALID 残留，再决定重试或上报。）

### 7.3 只读验证

```sql
-- 索引有效（必须 indisvalid=true）
SELECT c.relname, i.indisvalid, i.indisready, pg_get_indexdef(i.indexrelid),
       pg_size_pretty(pg_relation_size(i.indexrelid))
FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
WHERE i.indrelid = 'public.klines'::regclass ORDER BY 1;

SET statement_timeout = '30s';
EXPLAIN (ANALYZE, BUFFERS, TIMING) SELECT max(ts), count(DISTINCT code) FROM klines
WHERE market = 'tw' AND period = '1m';
```
验收：`Index Only Scan using idx_klines_tw_1m_ts_code`、无 `Seq Scan on klines`、Execution Time 低负载
< 0.2 s、Heap Fetches 低（0 或仅少量新行）。可选（低 IO，同一窗口）：`ANALYZE public.klines;` 后再 EXPLAIN。

### 7.4 端到端只读复核（ops 执行；console 主机 leaf）

```sh
ssh leaf 'curl -s http://127.0.0.1:8501/api/v2/ops | jq "{overall, tw: (.freshness[]|select(.source==\"tw_intraday\"))}"'
```
确认 `tw_intraday` 行 `latest` 非空、无 `psql 查询超过 5 s`；等待/查看下一 selfcheck tick
`fresh_tw_intraday` ok；记录耗时（/api/v2/ops 总耗时与 CIC 耗时/大小/WAL 见 `pg_stat_progress_create_index` 或日志）。

### 7.5 回滚

```sh
psql -X -v ON_ERROR_STOP=1 -d "$PG_DSN" -f docs/sql/0002_klines_tw_1m_idx_rollback.sql
```
只删索引、不动数据；确认 `pg_index` 无该索引后，console 查询退回基线（不会更差）。

## 8. TW 1m 在线表 `pg_retention` 清理链路评估

### 8.1 现状（读仓内代码/证据；待 ops op-mxzix4od 完整日志确认）

- **策略**：`klines:1m:tw` `retention_days: 7`、`enabled: true`、`allow_migrating: true`、`batch_size: 10000`；
  canonical `tw/bars_1m` 由 `build_tw_intraday_bars.py`（工作日 06:00 UTC，写完 PG 后）发布；守卫 `verify_existing`
  fail-closed（单元完整 + PG ⊆ canonical 才删；失败保留并告警）。
- **当前定时链路**（`infra/inventory/services.yaml` 412–416 行；M126 `op-mxtnz9rg` 12-19 实测）：
  - `pg-retention.timer`（systemd --user，daily **10:20 UTC**，enabled/active）
    → `pg-retention.service` → `/home/jas/bin/pg_retention_daily.sh`
    → `pg_retention.py --config docs/retention-policy.yaml --json --start "$(date -u -d '21 days ago' +%F)" --end "$(date -u -d '1 day ago' +%F)" --apply --status-file /home/jas/data/state/pg_retention_status.json`
    失败（rc≠0）发飞书告警；10:30 UTC `retention-status-check.timer` 再只读校验状态文件并 `--alert`。
  - **结论：现行 timer 已是受控 `--apply`（不是 dry-run）**。Q-root-129 中「pg-retention.timer 当前仅 dry-run、
    过期天未实际删除」应修正为 12-11 初始部署时的形态；12-19 M126 之前 wrapper 已带 `--apply`，12-19 又追加了
    `--status-file`（证据 `op-mxtnz9rg-e6a585` 输出含 wrapper 全文与 `--apply`）。**请 ops 以线上
    `cat ~/bin/pg_retention_daily.sh` + 最近日志为准最终确认。**
- **日志注意**：`op-mxzix4od` 输出被截为末 4000 字符，grep 到 `klines:1m:tw ... Binder Error: ctid`
  （日志 501–521 行）是 **M68 前** DuckDB DELETE 的旧行（历史无害、当次 0 删除）；`mode: apply` 行（553+）
  的 JSON 单行被 `cut -c1-260` 截断，grep 看不到 `klines:1m:tw` 的结果字段。**不能据此判断 TW 切片当前
  是否成功清理**——需用 python 解析日志 JSON 行提取 `table=="klines:1m:tw"` 的 `status/skipped_reason/deleted`：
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
- **数据范围旁证**：TW 1m 现存 `12-15 00:56Z .. 12-22 05:30Z`（155,548 行 ≈ 6 个交易日，~25.9k/日）。
  若 12-22 10:20Z 的 `--apply` 成功执行，`today=12-22` → cutoff `12-15`，删除 `≤12-14`，留下的最早日
  恰为 12-15——与「清理正常工作」一致；但若日志显示 TW 切片 `verify_failed/missing_unit` 或历史本就
  从 12-15 开始，则需要下一步核实。两者都用同一只读命令区分。

### 8.2 同窗口动作（受控，先验证后清理）

1. **只读 verify**（窗口内、任何删除前）：
   ```sh
   cd /home/jas/apps/market_data && set -a; . "$HOME/.config/market_data/env"; set +a
   .venv/bin/python scripts/pg_retention.py --tables klines:1m:tw --verify-only --json
   ```
   记录每过期日（当前应为 `≤2026-12-15`）的 `status` 与 `detail`；**只有全部
   `verified`、0 `verify_failed`/`missing_unit`/`failed`** 才进入下一步；否则停止清理并上报（canonical
   `tw/bars_1m` 缺口需先由 `market_data` 侧补齐，绝不能绕过守卫）。
2. **若日常 timer 日志已证明 `klines:1m:tw` 在自动删除**：无需重复手动 apply；只记录最近 7 天
   `deleted` 行数与剩余最早日即可。
3. **若确认过期日仍未删除**（且 verify-only 全 verified），ops 在同一低峰窗口手动：
   ```sh
   .venv/bin/python scripts/pg_retention.py --tables klines:1m:tw --start 2026-12-01 --end 2026-12-15 \
       --apply --status-file /home/jas/data/state/pg_retention_tw_apply_20261223.json --json
   ```
   （用独立的 status 文件，避免覆盖 timer 的 `pg_retention_status.json`；`--end` 取昨天；实际 `--start`
   按 verify-only 列出的最早过期日；失败 fail-closed、剩余行保留，可重入）。
4. 清理后只读复核：`SELECT count(*), min(ts), max(ts) FROM klines WHERE market='tw' AND period='1m';`
   与索引大小（部分索引会随删除变小/有死项，autovacuum 回收）。

### 8.3 受控定期 apply 机制评估（先方案报批）

- 现状已有受控机制：**每日 10:20 UTC（晚于 06:00Z TW 构建、09:50Z archive_daily）定时 `--apply` +
  fail-closed 守卫 + 失败告警 + 10:30Z 状态巡检**；`--start 21 天前 --end 昨天` 只处理每天窗口内过期日；
  每次只删 `day < today-7` 且 `PG ⊆ canonical` 验证通过的日子；`equity_daily` `allow_migrating:false`
  仍只验不删；`quotes` `no_dataset` 跳过。**建议：保持该机制不变（不新增自动删除范围、不改 7 天）。**
- 可选加固（只列方案，另行批准）：
  - 在 wrapper 失败分支已有告警之外，把 `--apply` 结果里 `klines:1m:tw` 的 `verify_failed/missing_unit`
    计数纳入告警标题（当前 rc=3 已触发 `PG retention rc=3`，基本覆盖）；
  - 把 wrapper 的 `--tables` 显式收窄为白名单（当前按 policy 全表；风险低，非必须）；
  - 在 `retention-status-check` 增加「TW 1m 最早日 > 8 天前则 alert」的增长监控（避免静默积累）。
- 若 ops 日志显示 12-19 以来 `klines:1m:tw` 一直未删（verify 失败/未进入结果），则根因是 canonical
  `tw/bars_1m` 缺口或旧脚本残留，先修生产者/补齐 canonical，再恢复自动删除——**不改守卫、不删未验证行**。

## 9. 待 main/ops 确认事项

1. ops 确认：线上 wrapper 实际参数、最近 `klines:1m:tw` apply 日志、`pg_indexes`/heap 大小/preclean 结果。
2. 窗口：P4 结束后 ≥13:35 CST；按 §7 执行 `ops_request → 批准 → ops_apply`。
3. 用户/ main 批准本 DDL 草案（推荐 P 部分覆盖索引）与 §8.2 的清理动作；`migrations/` 后续改动另行评估。
