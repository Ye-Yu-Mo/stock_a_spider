# Track C · 2026-12-16 收盘后验收清单（ops 执行，main 批）

> 状态：**historical**（2026-12-16 收盘后验收清单，已执行通过）；last_verified: 2026-12-31（M15 仅头部状态标注，正文未改）。验收记录见 `docs/a-online-activation.md` §5（W1/W1b/W2 通过）。
>
> 2026-12-16 · plan@stock_a_spider。依据 `docs/a-online-activation.md` §2/§6（OP-S2）、`docs/a-online-switch.md`、
> `market_data/docs/online-export-retention.md`（M80）。**plan 不 ssh/不执行；ops 发 ops_request，main 批，ops_apply 执行。**
> 交易日：**2026-12-16（周三）**；A 股收盘 **07:00 UTC / 15:00 CST**；台北自然日 `2026-12-16`。
> 目标：确认 C 轨切换当日（M6 单写 PG/SHM + M7 录制 + M80 每日导出）闭环；**不回滚、不改配置/服务**（除 W1b 的 recorder
> finalize 写 `_SUCCESS` 外全部只读）。所有输出写 `infra/docs/evidence/OPS.jsonl`；**不得 `|| true` 吞错**。

## 0. 时间窗与动作边界

| 窗口 | 时间（UTC / CST） | 内容 | 读/写 |
|---|---|---|---|
| **W1** 收盘后 | 07:05–07:20 UTC / 15:05–15:20 | spider finalize 日志、SHM 收盘状态、PG 当日覆盖/停止增长、recorder 当日文件；下游只读 | **只读** |
| **W1b** recorder finalize | W1 读取通过后 | `trade_cn_book_recorder.py --finalize-date 2026-12-16` 写 `_SUCCESS`（幂等） | **唯一写动作**：仅写 recorder 输出目录 `manifest.json`/`_SUCCESS`（不写 PG/SHM、不改服务；单独 ops_request 批准） |
| **W2** 日导后 | 09:55–10:10 UTC / 17:55–18:10 | 09:50 UTC 自动 `archive_daily --export-only` 结果、canonical 校验、`pg_retention --verify-only` | **只读** |

- 硬门失败：不自行回滚/不重启/不改配置，保留输出立即回报 main/plan；是否回滚由 main 定（回滚门见 activation §2）。
- **已知源差异不是失败**：`in_vol + out_vol ≠ total_vol`（腾讯源 `f6≠f7+f8`）与同秒相邻 cycle 竞态按
  `docs/a-online-frame-contract.md` §8 归类记录，**不触发 ALERT 回滚门**；但 raw ↔ SHM ↔ PG 逐值一致性仍须成立。
- 交接：`infra/scripts/observe_online_track_c_m6_s2.sh` 的实时新鲜度阈值（latest age ≤30s、write_count 递增）
  **不适用于收盘后**（收盘后无新帧是正常）；W1 用下面的收盘专用命令。

## 1. W1 收盘后只读检查（07:05–07:20 UTC）

### 1.1 进程 / 版本 / 端口 / 日志（single writer）

```sh
date -u
pgrep -af stock_a_spider
sha256sum /home/jas/apps/stock_a_spider/stock_a_spider
ss -ltnp | grep -E ':(8080)\b'; echo ss_8080_rc=$?
ss -ltnp | grep -i stock_a_spider; echo ss_spider_rc=$?
tail -100 /home/jas/apps/stock_a_spider/spider.log
grep -nE 'ERROR|panic|PoolTimedOut' /home/jas/apps/stock_a_spider/spider.log | tail -5; echo log_err_rc=$?
```

**判据（硬门）**：
- `pgrep -x` 恰 1 个 pid（预期 2265557 或重启后新 pid；全窗口不变）；盘上/`/proc/<pid>/exe` sha =
  `93f9e2218469eaf879638f227f2e581e0d3cbc2773484b1da5d56f24d1d1eb6c`；
- 无 8080 监听、无新增 A 股监听；`ss -ltnp` 无新监听端口；
- `spider.log` 出现 **`收盘 finalize 完成`** 且 `finalized=` 计数 >0（记录数值；预期 ≈200 标的 × 活跃 1m/5m/1d bar，
  约数百；允许 1m/5m 收盘边界 bar 数略小于 200×3）；
- 日志无 `ERROR`/`panic`/`PoolTimedOut`；无 WS 推送/旧 retention 行为（默认停用 warning 可记录）。

### 1.2 SHM 收盘状态（两次采样间隔 ≥60s，均在 07:05 UTC 后）

```sh
cd /home/jas/apps/stock_a_spider
python3 python/trade_cn_shm.py --selftest /dev/shm/trade-cn
PYTHONPATH=python python3 - <<'PY'
import json, time
from trade_cn_shm import ShmReader
root = "/dev/shm/trade-cn"
now = int(time.time() * 1000)
out = {"now_ms": now, "kinds": {}}
for kind in ("quote", "tick", "bar"):
    with ShmReader(root, kind) as r:
        h = r.header()
        frames = r.retained_frames()
        fin = sum(1 for f in frames if (f.get("payload") or {}).get("finalized") is True)
        latest = frames[-1] if frames else None
        out["kinds"][kind] = {
            "header": h,
            "retained_frames": len(frames),
            "finalized_frames": fin,
            "latest_ts_exchange_ms": (latest or {}).get("header", {}).get("ts_exchange_ms"),
            "latest_ts_recv_ms": (latest or {}).get("header", {}).get("ts_recv_ms"),
            "sample_payload": (latest or {}).get("payload"),
        }
print("CLOSE_SHM_JSON=" + json.dumps(out, separators=(",", ":"), default=str))
PY
# 60 秒后重复上面 PYTHONPATH 段（保存为 sample2）
ls -l --time-style=long-iso /dev/shm/trade-cn
stat -c '%a %n' /dev/shm/trade-cn /dev/shm/trade-cn/*
```

**判据（硬门）**：
- `--selftest` `{"ok":true,...}`；symbols=200；kinds=bar/quote/tick；文件 0700/0600。
- 三次采样（sample1/sample2）间：`epoch` 不变；`dropped=0`；`--selftest` 仍 ok；**quote/tick 的 `write_count` 增量 = 0**
  （收盘后无新帧；允许 sample1 在最后 finalize 批次落完前采集时 bar 有 finalize 增量，须在 sample2–sample3 归零；
  若 quote/tick 收盘后仍持续增长 → 异常，回报）。
- `bar` 的 finalized 帧存在（`finalized_frames >= 200` 或 `bar` 帧含 `finalized=true`，记录实际值；ring 只保留最近 4096 帧，
  不以流数=200 为硬判据）。
- 结构：sample payload `market ∈ {3,4}`；`bids`/`asks` 档数 ≤5；`total_vol`/`in_vol`/`out_vol`/五档字段存在；
  **`in_vol+out_vol == total_vol` 不作为硬门**（已知源差异，§8）：记录 `sum_gap` 非零数供归档，不判失败。
- seq/gap：抽样最近帧 seq 连续（可用 reader 的 `read_since` 或沿用 S2 脚本的 gap 统计；记录 gaps 数，
  收盘后若 ring 未覆盖应 gaps=0）。

### 1.3 PG 当日覆盖 / finalize / 停止增长

```sh
# 当日汇总（交易日 2026-12-16，Asia/Taipei）
docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -At -F '|' -c "
SELECT 'ticks', count(*), count(DISTINCT code), min(ts), max(ts)
FROM ticks WHERE market='A'
  AND (to_timestamp(ts/1000) AT TIME ZONE 'Asia/Taipei')::date = DATE '2026-12-16'
UNION ALL
SELECT 'quotes', count(*), count(DISTINCT code), min(ts), max(ts)
FROM quotes WHERE market='A'
UNION ALL
SELECT 'klines', count(*), count(DISTINCT code), min(ts), max(ts)
FROM klines WHERE market='A'
  AND (to_timestamp(ts/1000) AT TIME ZONE 'Asia/Taipei')::date = DATE '2026-12-16';"

docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -At -F '|' -c "
SELECT period, count(*), count(DISTINCT code), min(ts), max(ts)
FROM klines WHERE market='A'
  AND (to_timestamp(ts/1000) AT TIME ZONE 'Asia/Taipei')::date = DATE '2026-12-16'
GROUP BY period ORDER BY period;"

# serial 连续（每标的当日 serial 无缺口；若 >0 必须跑下方超时/写失败诊断归类，不得直接放行）
docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -At -F '|' -c "
SELECT count(*) FROM (
  SELECT code, serial, lag(serial) OVER (PARTITION BY code ORDER BY serial) AS prev
  FROM ticks WHERE market='A'
    AND (to_timestamp(ts/1000) AT TIME ZONE 'Asia/Taipei')::date = DATE '2026-12-16'
) s WHERE prev IS NOT NULL AND serial <> prev + 1;"

# 超时 / PG 写失败诊断（WARN 级，grep ERROR 抓不到）
grep -c 'cycle 超时' /home/jas/apps/stock_a_spider/spider.log
grep -n 'cycle 超时' /home/jas/apps/stock_a_spider/spider.log | tail -10
# M8 Part A 起：超时结构化字段 + 进程累计指标文件（cycle_metrics.json，默认在启动 cwd；config `metrics_path` 可改）
cat /home/jas/apps/stock_a_spider/cycle_metrics.json
grep 'cycle 超时' /home/jas/apps/stock_a_spider/spider.log | grep -oE 'phase=[a-z]+|cooperative=(true|false)|elapsed_ms=[0-9]+|symbols_total=[0-9]+|symbols_committed=[0-9]+|symbols_done=[0-9]+|symbols_dropped=[0-9]+|pg_rows_dropped=[0-9]+|expected_serial_gaps=[0-9]+|inflight_symbol=[A-Za-z0-9]*' | tail -40
grep -c 'PG 写入失败' /home/jas/apps/stock_a_spider/spider.log
grep -o 'db_failed=[0-9]*' /home/jas/apps/stock_a_spider/spider.log | sort | uniq -c | tail -10
# 若 serial_gaps>0，列出缺口明细（应见单 code 单 serial 缺口分散）
docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -At -F '|' -c "
SELECT code, prev_serial, serial, prev_ts, ts, ts-prev_ts AS dt_ms FROM (
  SELECT code, ts, serial,
    lag(serial) OVER (PARTITION BY code ORDER BY serial) AS prev_serial,
    lag(ts) OVER (PARTITION BY code ORDER BY serial) AS prev_ts
  FROM ticks WHERE market='A'
    AND (to_timestamp(ts/1000) AT TIME ZONE 'Asia/Taipei')::date = DATE '2026-12-16'
) s WHERE prev_serial IS NOT NULL AND serial <> prev_serial + 1 ORDER BY ts, code;"
# klines 每 code 覆盖分布（对照缺口 code 是否少 bar）
docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -At -F '|' -c "
SELECT period, count(*) AS codes, min(cnt), max(cnt), sum(cnt) FROM (
  SELECT code, period, count(*) AS cnt FROM klines WHERE market='A'
    AND (to_timestamp(ts/1000) AT TIME ZONE 'Asia/Taipei')::date = DATE '2026-12-16'
  GROUP BY code, period
) g GROUP BY period ORDER BY period;"

# OHLC 合法性
docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -At -F '|' -c "
SELECT count(*) FROM klines WHERE market='A'
  AND (to_timestamp(ts/1000) AT TIME ZONE 'Asia/Taipei')::date = DATE '2026-12-16'
  AND (high < low OR open > high OR open < low OR close > high OR close < low);"

# 内外盘等式审计（仅诊断，非失败；§8）
docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -At -F '|' -c "
SELECT count(*) AS rows_with_inout,
       count(*) FILTER (WHERE abs((in_vol + out_vol) - volume) > 0.01) AS nonzero_gap
FROM quotes WHERE market='A';"

# 1d 抽样（最终值非空；抽 3 个标的）
docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -At -F '|' -c "
SELECT code, ts, open, high, low, close, volume, amount, pre_close
FROM klines WHERE market='A' AND period='1d'
  AND (to_timestamp(ts/1000) AT TIME ZONE 'Asia/Taipei')::date = DATE '2026-12-16'
ORDER BY code LIMIT 3;"
```

**判据（硬门）**：
- `ticks`：`count(DISTINCT code)=200`，行数 >0 且与前一交易日同量级（参考 12-15：739,399 行；记录实际值，不设等值门）；
  `max(ts)` 落在收盘附近（≥ 06:59:00 UTC 且 ≤ 07:05 UTC）；**两次采样（≥60s）行数与 `max(ts)` 不变**（收盘后不再写；
  若最后 cycle 跨 07:00 允许 ≤1 轮增量，记录）。
- `quotes`：`code=200`；`max(ts)` 在 06:58–07:05 UTC 区间；两采样不变。
- `klines`（当日）：`period` 含 `1m`/`5m`/`1d`，**每个 period `count(DISTINCT code)=200`**；行数参考 12-15
  （1m 47,240；5m 9,626；1d 200），记录实际值；两采样行数不变（finalize 完成）；`1d` 行数=200 且 OHLCV/amount 非空；
- `serial` 缺口行数：预期 0。若 >0：**不得直接放行**，用上面的诊断归类（M8 口径，2026-12-22 更新）：
  - **可解释 ① cycle_timeout**：`cycle_metrics.json`（`schema=1`）中 `expected_serial_gaps`（累计）≥ 缺口行数，
    且 `last_timeout`（`phase`/`cooperative`/`inflight_symbol`/`pg_rows_dropped`）或 `spider.log` 中对应时间的
    `cycle 超时` 结构化字段能对上缺口：**单 code 缺 1 serial、时间分散、code/时间与 `inflight_symbol`/超时日志一致**
    （机制：persist 阶段硬取消，在途标的已发 SHM 帧并推进 serial、PG 事务被取消；不补造/不重放/不双写）。
    协作停止（`cooperative=true`）停在标的边界，**不应产生 gap**；若 `cooperative=true` 却出现 gap → 未解释。
    （2026-12-16 首日基线：278 次超时、31 条 gap；M8 之后复核按新指标字段对照，不再只 grep 一条 WARN。）
  - **可解释 ② PG 写失败 fail-open**：`PG 写入失败` 日志 / `db_failed>0`（按设计缺行不补造，记录失败次数/原因）。
  - 其余（未解释 gap、gap 数 > `expected_serial_gaps`、值损坏/OHLC 异常）→ **硬门失败**，保留输出回报 main/plan。
  - 若 `cycle_metrics.json` 缺失或 `schema≠1`：记为诊断缺口（不直接 FAIL，但须说明无法用指标解释 gap 时按未解释处理）。
  - 同时记录 `SHM quote/tick write_count − PG ticks 计数` 差值（与缺口数对照）、`cycles_timeout/cycles_total` 超时率、
    `timeouts_fetch` vs `timeouts_persist`、与 klines 每 code 覆盖分布。
- OHLC 非法行数 = 0；`quotes` 内外盘 `nonzero_gap` 记录（预期非零 = 已知源差异，不判失败；
  若 `nonzero_gap=0` 也记录）。
- 下游只读：`curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8501/api/v1/meta` = 200；
  console 盘中价/1m 接口读取正常；`factor_maker`（近日日志无 psql/klines 报错）；`factor-research` 手工 1m 只读查询正常。
- 看门狗：`spider_watch.sh` 状态 `failures=0`，`watchdog.log` 无新增告警。

### 1.4 M7 recorder（finalize 前，只读）

```sh
systemctl --user is-active trade-cn-book-recorder.service
systemctl --user status trade-cn-book-recorder.service --no-pager | head -20
journalctl --user -u trade-cn-book-recorder.service --since '2026-12-16 01:00:00 UTC' -p err --no-pager | tail -30
/home/jas/apps/market_data/.venv/bin/python \
  /home/jas/apps/stock_a_spider/scripts/trade_cn_book_recorder.py \
  --config /home/jas/etc/trade-cn/book-recorder.json --status
ls -l --time-style=long-iso /home/jas/data/online/trade_cn/book/2026-12-16/ | tail -20
python3 - <<'PY'
import hashlib, json, pathlib
d = pathlib.Path("/home/jas/data/online/trade_cn/book/2026-12-16")
m = json.loads((d / "manifest.json").read_text())
tot = 0
for f in m["files"]:
    b = (d / f["name"]).read_bytes()
    assert hashlib.sha256(b).hexdigest() == f["sha256"], f["name"]
    assert len(b) == f.get("size", len(b)), f["name"]
    tot += f["rows"]
assert tot == m["total_rows"], (tot, m["total_rows"])
print("manifest_ok files=%d rows=%d symbols=%d min_ts=%s max_ts=%s success=%s" % (
    len(m["files"]), m["total_rows"], len(m.get("symbols") or []),
    m.get("min_ts_exchange_ms"), m.get("max_ts_exchange_ms"), (d / "_SUCCESS").exists()))
PY
```

**判据（硬门）**：
- unit active/running；`journalctl` 无 error/traceback；`--status` 合法 JSON，当日 rows>0、bytes 记录（供 retention 校准）；
- 当日目录存在 `part-*.parquet` + `manifest.json` + `_cursor.json`；**finalize 前无 `_SUCCESS`**（若有则记录）；
- manifest 每个 part 的 sha256/size 与实际一致，`total_rows` = 各 part 行数和；`symbols` 非空；min/max ts 在当日交易时段；
- 用 duckdb 抽查读回（列数 40、定点为整数、五档缺失 NULL）：
  ```sh
  /home/jas/apps/market_data/.venv/bin/python - <<'PY'
  import duckdb
  con = duckdb.connect()
  p = "/home/jas/data/online/trade_cn/book/2026-12-16/part-*.parquet"
  cols = con.execute(f"DESCRIBE SELECT * FROM read_parquet('{p}')").fetchall()
  r = con.execute(f"SELECT count(*), min(ts_exchange_ms), max(ts_exchange_ms), count(DISTINCT symbol) FROM read_parquet('{p}')").fetchone()
  print("duckdb cols=%d rows=%d min_ts=%s max_ts=%s symbols=%d" % (len(cols), *r))
  PY
  ```
  **判据**：rows 与 manifest `total_rows` 一致（duckdb 读当前文件；若 recorder 在两次读取间又 flush，允许读取时 manifest 已重建，
  以同一时刻读取的 manifest 为准）；columns=40；symbols>0；无异常。
- SHM 文件 stat mtime/sha 未被 recorder 改写（recorder 只读）。

## 2. W1b recorder finalize（唯一写动作；ops_request 批准后执行）

```sh
/home/jas/apps/market_data/.venv/bin/python \
  /home/jas/apps/stock_a_spider/scripts/trade_cn_book_recorder.py \
  --config /home/jas/etc/trade-cn/book-recorder.json --finalize-date 2026-12-16
# 幂等复验（第二次应成功且不改变 part/_SUCCESS 内容）
/home/jas/apps/market_data/.venv/bin/python \
  /home/jas/apps/stock_a_spider/scripts/trade_cn_book_recorder.py \
  --config /home/jas/etc/trade-cn/book-recorder.json --finalize-date 2026-12-16
python3 - <<'PY'
import hashlib, json, pathlib
d = pathlib.Path("/home/jas/data/online/trade_cn/book/2026-12-16")
m = d / "manifest.json"; s = d / "_SUCCESS"
sj = json.loads(s.read_text())
assert sj["date"] == "2026-12-16"
assert sj["manifest_sha256"] == hashlib.sha256(m.read_bytes()).hexdigest()
mj = json.loads(m.read_text())
assert sj["total_rows"] == mj["total_rows"]
print("SUCCESS_OK", json.dumps({k: sj[k] for k in ("date", "manifest_sha256", "total_rows")}))
PY
```

**判据**：命令 rc=0；`_SUCCESS` 存在且 `date=2026-12-16`、`manifest_sha256` = `manifest.json` bytes sha256、
`total_rows` = manifest `total_rows`；重复 finalize 幂等（part 未变，结果一致）。

## 3. W2 日导与归档（09:55–10:10 UTC，只读）

部署现状（M80 已生效）：`archive_daily.py --export-only` 工作日 09:50 UTC 自动运行，输出追加
`/home/jas/data/archive/archive.log`；**无 `--clean`**（7d 清理唯一 owner：`pg_retention` timer 10:20 UTC）。

```sh
# 1) 今日自动导出日志（最近一次运行应含 2026-12-16 三行 dump 且无错误）
tail -40 /home/jas/data/archive/archive.log
grep -nE 'Traceback|!!|失败|告警|ERROR|跳过' /home/jas/data/archive/archive.log | tail -10; echo grep_rc=$?
pgrep -af archive_daily.py || echo no_archive_daily_running

# 2) 当日 canonical 分区 + manifest/index 严格校验（只读）
cd /home/jas/apps/market_data
.venv/bin/python - 2026-12-16 <<'PY'
from pathlib import Path
import hashlib, json, re, sys
day = sys.argv[1]
root = Path('/home/jas/data/archive')
datasets = [('ticks', 'ticks/cn'), ('klines:1m', 'bars/cn/1m'), ('klines:5m', 'bars/cn/5m')]
log = Path('/home/jas/data/archive/archive.log').read_text(errors='replace')
# take last dump lines for the day
counts = {}
for m in re.finditer(r'^dump (\S+) (\d{4}-\d{2}-\d{2}): (\d+) 行 \(parquet (\d+)\)\s*$', log, re.M):
    name, d, n, p = m.groups()
    if d == day:
        counts[name] = (int(n), int(p))
errors = []
for name, sub in datasets:
    ddir = root / sub
    units = sorted(ddir.glob('symbol=*/date=%s' % day))
    if not units:
        errors.append('%s %s: no symbol partitions' % (day, name))
        continue
    total_rows = 0
    for unit in units:
        man_p = unit / 'manifest.json'
        if not man_p.exists():
            errors.append('%s: missing manifest' % unit); continue
        if not (unit / '_SUCCESS').exists():
            errors.append('%s: missing _SUCCESS' % unit)
        man = json.loads(man_p.read_text())
        if str(man.get('min_value')) != day or str(man.get('max_value')) != day:
            errors.append('%s: min/max != %s' % (unit, day))
        files = man.get('files') or []
        for f in files:
            fp = unit / f.get('path', '')
            if not fp.exists():
                errors.append('%s: missing %s' % (unit, f.get('path'))); continue
            b = fp.read_bytes()
            if len(b) != f.get('size') or hashlib.sha256(b).hexdigest() != f.get('sha256'):
                errors.append('%s: sha/size mismatch %s' % (unit, f.get('path')))
        total_rows += int(man.get('rows', 0) or 0)
    idx_p = ddir / 'index.json'
    if not idx_p.exists():
        errors.append('%s: missing index.json' % ddir)
    else:
        idx = json.loads(idx_p.read_text())
        ent = [e for e in idx if isinstance(e, dict) and str(e.get('partition','')).endswith('/date=%s' % day)]
        idx_rows = sum(int(e.get('rows', 0) or 0) for e in ent)
        if len(ent) != len(units):
            errors.append('%s %s: index entries=%d != dirs=%d' % (day, name, len(ent), len(units)))
        if idx_rows != total_rows:
            errors.append('%s %s: index rows=%d != manifest=%d' % (day, name, idx_rows, total_rows))
        print('INDEX', day, name, 'entries=%d' % len(ent))
    if name not in counts:
        errors.append('%s %s: no dump line for day' % (day, name))
    else:
        pg_n, pq_n = counts[name]
        print('LOG', day, name, 'pg=%d parquet=%d manifest_sum=%d' % (pg_n, pq_n, total_rows))
        if pg_n != pq_n or pq_n != total_rows or pq_n <= 0:
            errors.append('%s %s: count mismatch pg=%d pq=%d manifest=%d' % (day, name, pg_n, pq_n, total_rows))
if errors:
    print('VERIFY_DAY_FAIL', day, 'errors=%d' % len(errors))
    for e in errors[:40]: print(' -', e)
    sys.exit(60)
print('VERIFY_DAY_OK', day, 'datasets=3 partitions_ok')
PY

# 3) pg_retention verify-only（只读；今日尚未清，预期 verified 或 empty，无 verify_failed）
cd /home/jas/apps/market_data
.venv/bin/python scripts/pg_retention.py --verify-only \
  --tables ticks klines:1m:cn klines:5m:cn --start 2026-12-16 --end 2026-12-16 --json
# 并确认 cron 仍为 1 条 active --export-only、0 条 --clean；pg_retention timer 正常
crontab -l | grep -n 'archive_daily'
systemctl --user status pg-retention.timer --no-pager | head -10
```

**判据（硬门）**：
- 09:50 UTC 自动运行 rc=0（日志无 `Traceback|!!|失败|告警|ERROR|跳过`），含 3 行
  `dump ticks/klines:1m/klines:5m 2026-12-16: N 行 (parquet N)`，`pg == parquet == manifest_sum > 0`；
- 3 个 dataset 当日 `symbol=*/date=2026-12-16` 分区数 = 200（记录实际）、每个分区有 manifest + `_SUCCESS`、
  sha/size 一致、index 条目/行数与 manifest 一致；`VERIFY_DAY_OK 2026-12-16 datasets=3 partitions_ok`；
- `pg_retention --verify-only` 无 `verify_failed`/`missing_unit`/`failed`/`other`；`quotes` 仍不建 canonical（no_dataset 保行）；
  未发生清理（`--verify-only` deleted=0）；
- 记录当日 `cn/ticks`、`cn/bars_1m`、`cn/bars_5m` 行数，以及 recorder `--status` rows/bytes（供 retention 校准）。

## 4. 汇总判据（C 轨切换结论）

**全部满足才报「C 轨切换完成」**：
1. W1：spider 单 pid/版本不变、`收盘 finalize 完成`、日志 0 error；SHM selftest ok/epoch 稳定/dropped=0、
   quote/tick 收盘后 write_count 不再增长、bar finalized 帧存在；PG 当日 ticks/quotes/klines 覆盖 200 标的、
   serial 无缺口（若有须按 §1.3 诊断归类并记录已知问题，不得静默放行）、OHLC 合法、1d 200 行、两采样停止增长；下游 console 200。
   `manifest.json` 的 `success` 字段实为「`_SUCCESS` 是否存在」：W1 finalize 前 `success=false` 属**预期**（manifest_ok/tot_match 为真即可），
   W1b 后必须转为 true。
2. W1b：recorder `_SUCCESS` 存在且 manifest_sha256/total_rows 一致；重复 finalize 幂等；manifest part sha 一致。
3. W2：archive_daily 09:50 UTC 自动运行成功，`cn/ticks`/`cn/bars_1m`/`cn/bars_5m` 当日 200 分区校验通过；
   `pg_retention --verify-only` 0 异常；无清理发生。
4. 无回滚触发门（activation §2）；已知源差异（frame-contract §8）与同秒 cycle 竞态仅记录、不作为失败。

**异常处理**：任一硬门失败 → 保留输出，回报 main + plan@stock_a_spider；不改配置/不重启/不回滚；由 main 决定是否走
`m6_rollback_core new`（另发 ops_request）。`archive_daily` 失败时 PG 行由 `pg_retention` fail-closed 保留，不丢数，
按 `market_data/docs/online-export-retention.md` 排查。
