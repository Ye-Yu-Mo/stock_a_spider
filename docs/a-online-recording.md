# Track C — A 股 5 档盘口每日录制（M7）

> **last_verified: 2026-12-31**（M15 docs 真源收口：仅头部标注与索引核对；正文未改，M7 规格版）
>
> 2026-12-15 · plan@stock_a_spider / todo@stock_a_spider。实现：`scripts/trade_cn_book_recorder.py`（Python stdlib +
> `duckdb` 写 zstd Parquet）；只读客户端：`python/trade_cn_shm.py`；契约：`docs/a-online-frame-contract.md`；
> 设计依据：`docs/a-online-track-c.md` §4/§5/§7/§9；切换/回滚：`docs/a-online-switch.md`。
> **离线组件：不联网、不写 SHM、不写 PG、不开端口。**

## 1. 目标与范围

- 录制对象：SHM quote 环 `/dev/shm/trade-cn/trade-cn-quote.shm` 中的 **kind=6 Quote 帧（含五档盘口）**。
- 不录制 tick（kind=7）/ bar（kind=8）——PG 与 `market_data` 日导已覆盖。
- `symbol_id != 0` 按 interned id 键控；**fallback `symbol_id=0`** 不丢帧：按 `payload.symbol`（canonical
  字符串）独立建流，不与已分配 id 混桶（与 `docs/a-online-frame-contract.md` §4 一致）。
- 不可再生数据「能录就录」：五档盘口在 PG 仅保留最新 `quotes`，本录制是它的每日历史归档。
- 只读保证：SHM 与 `trade-cn-symbols.json` 用 `rb` + `mmap(ACCESS_READ)` 打开，脚本从不写
  `trade-cn-*.shm` / `trade-cn-symbols.json`，也不新增入站网络端口。

## 2. 运行方式

脚本与配置（默认值齐全，实际部署覆盖 `shm_root`/`out_root`）：

```json
{
  "shm_root": "/dev/shm/trade-cn",
  "out_root": "/home/jas/data/online/trade_cn/book",
  "flush_secs": 5,
  "retention_days": 30,
  "poll_ms": 200,
  "shard_rows": 20000,
  "max_part_rows": 20000
}
```

| 键 | 默认 | 说明 |
|---|---|---|
| `shm_root` | `/dev/shm/trade-cn` | SHM root（只读；含 `trade-cn-quote.shm`、`trade-cn-symbols.json`） |
| `out_root` | `/home/jas/data/online/trade_cn/book` | 输出根目录（`<out_root>/<YYYY-MM-DD>/...`） |
| `flush_secs` | 5 | 连续模式刷盘间隔（秒）；有增量时按该间隔写 part + manifest |
| `retention_days` | 30 | `--prune` 保留天数；按实测体积可调 |
| `poll_ms` | 200 | 连续模式轮询间隔（毫秒） |
| `shard_rows` | 20000 | part 行数参考（保留配置项，默认与 `max_part_rows` 一致） |
| `max_part_rows` | 20000 | 单个 part 达到该行数即触发刷盘 |

配置热更新：连续模式按配置文件 **mtime 变化**重读；JSON 非法、缺字段或字段值非法时**保留旧配置**并向
stderr 打印 `WARN ... config ...` 告警（进程不退出）。`out_root` 热切换会先把旧目录待刷行落盘，再以新目录
游标重新读取当前环保留帧；`shm_root` 变化会关闭并重新打开 SHM reader。启动时若配置文件无效则回退到内置
默认值并告警。

CLI：

```sh
# 常驻录制（systemd / cron 启动；SIGTERM 时刷盘不写 _SUCCESS）
python3 scripts/trade_cn_book_recorder.py --config /etc/trade-cn/book-recorder.json

# 单次读取当前增量后退出（测试/手工）
python3 scripts/trade_cn_book_recorder.py --config ... --once

# 收盘后为某交易日写 manifest + _SUCCESS（幂等）
python3 scripts/trade_cn_book_recorder.py --config ... --finalize-date 2026-12-15

# 清理超过 retention_days 且带 _SUCCESS 的日期目录
python3 scripts/trade_cn_book_recorder.py --config ... --prune

# 只读摘要 JSON（日期/行数/字节/_SUCCESS/配置）
python3 scripts/trade_cn_book_recorder.py --config ... --status
```

建议由 ops 用市场侧已有 duckdb 的 Python 运行（例如
`/home/jas/apps/market_data/.venv/bin/python scripts/trade_cn_book_recorder.py --config ...`），
无需新增 venv/入站端口。示例 systemd unit（ops 可按实际路径调整，不在本里程碑部署）：

```ini
[Unit]
Description=Track C A-share 5-level book quote recorder
After=stock-a-spider.service

[Service]
ExecStart=/home/jas/apps/market_data/.venv/bin/python /home/jas/apps/stock_a_spider/scripts/trade_cn_book_recorder.py --config /etc/trade-cn/book-recorder.json
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
```

停/启/回滚：`systemctl stop/start trade-cn-book-recorder`（或 cron 场景直接停进程）；recorder 为纯新增只读
消费者，停止不影响 fetcher/SHM/PG/下游，已写的 part/manifest 保持可读。回滚即停进程并保留/删除输出目录即可。

## 3. 输出布局与字段

```
<out_root>/<YYYY-MM-DD>/
  part-<seq-start>-<seq-end>.parquet   # 增量 part，zstd 压缩，tmp→rename 原子写
  manifest.json                        # 每次刷盘/finalize 重建（原子写）
  _cursor.json                         # 各 StreamKey 的 epoch/seq 与已写行数（原子写）
  _SUCCESS                             # 仅在 --finalize-date 或日期切换 finalize 后写（最后写）
```

- 日期按 `ts_exchange_ms` 的 **Asia/Shanghai（东八区）** 自然日；`ts_exchange_ms == 0`（缺失）用
  `ts_recv_ms` 选日期。日期切换时自动 finalize 前一日（写 manifest + `_SUCCESS`），新一日继续不写
  `_SUCCESS` 直到收盘/显式 finalize。
- part 名 `part-<seq-start>-<seq-end>.parquet` 对应本 part 内 `seq` 的最小/最大；同一 epoch/restart 若
  序号区间碰撞则递增 `seq-end` 保证唯一，不覆盖既有 part。
- Parquet 列顺序冻结（`duckdb SELECT *` 读回一致）：

| # | 列 | 类型 | 来源/语义 |
|---:|---|---|---|
| 1 | `ts_exchange_ms` | BIGINT | 帧头交易所/源时间 epoch ms |
| 2 | `ts_recv_ms` | BIGINT | 帧头 leaf 接收时间 epoch ms |
| 3 | `seq` | BIGINT | 帧头流内单调序号 |
| 4 | `symbol_id` | BIGINT | 帧头 interned u16；fallback = 0 |
| 5 | `symbol` | VARCHAR | payload 第 1 字段 canonical（`SSE:560010`/`SZSE:000001`） |
| 6 | `market` | BIGINT | Quote 13：3=SSE, 4=SZSE |
| 7-11 | `price_e8`,`open_e8`,`high_e8`,`low_e8`,`prev_close_e8` | BIGINT | 定点 ×1e8（`price_e8` = Quote `last_e8`） |
| 12-15 | `total_vol`,`total_amount_e8`,`in_vol`,`out_vol` | BIGINT | 量=股，额=元×1e8；`total_vol` 与 `in_vol`/`out_vol` **各自原样落列**（上游腾讯源 `f6≠f7+f8` 已知差异见 frame-contract §8；不归一化/不修正） |
| 16-19 | `bid_e8`,`ask_e8`,`bid_qty`,`ask_qty` | BIGINT | Quote 6-9，买一/卖一价与量 |
| 20-24 | `bid1_price_e8`..`bid5_price_e8` | BIGINT NULL | Quote.bids[0..4].price_e8 |
| 25-29 | `bid1_vol`..`bid5_vol` | BIGINT NULL | Quote.bids[0..4].volume（股） |
| 30-34 | `ask1_price_e8`..`ask5_price_e8` | BIGINT NULL | Quote.asks[0..4].price_e8 |
| 35-39 | `ask1_vol`..`ask5_vol` | BIGINT NULL | Quote.asks[0..4].volume（股） |
| 40 | `flags` | BIGINT | Quote 14 payload flags（bit0 last_missing / bit1 bid_ask_fallback_mid / bit2 exchange_ts_missing） |

- **定点全程整数**：所有 `*_e8` / 量 / 额均为 BIGINT，不用 float/Decimal，避免精度丢失。
- **缺档 NULL 规则**：payload 的 `bids`/`asks` 不足 5 档时，缺失档位的 **price 与 volume 均为 NULL**
  （`None`），绝不填 0 伪造报价；存在的档位即使值为 0 也原样落盘。
- symbol 校验：`symbol_id != 0` 时若符号表存在且 `payload.symbol` 与表项不一致/未知则丢弃并计数告警；
  `symbol_id == 0` 时要求 `payload.symbol` 符合 `(SSE|SZSE):<6位>` canonical 格式，否则丢弃告警。

## 4. manifest / `_SUCCESS` / 游标

`manifest.json`（每次 flush/finalize 由实际 parquet 文件重建，sha256 直接对文件 bytes 计算）：

```json
{
  "schema_version": 1,
  "dataset": "cn/book_quote_5l",
  "date": "2026-12-15",
  "files": [
    {"name": "part-1-42.parquet", "rows": 42, "sha256": "<hex>", "min_ts": 1765..., "max_ts": 1765...}
  ],
  "total_rows": 42,
  "min_ts_exchange_ms": 1765...,
  "max_ts_exchange_ms": 1765...,
  "min_ts_recv_ms": 1765...,
  "max_ts_recv_ms": 1765...,
  "symbols": ["SSE:560010", "SZSE:000001"],
  "created_at": "2026-12-15T07:00:00.000000Z",
  "tool": "trade_cn_book_recorder",
  "version": "0.1.0"
}
```

- `files[].min_ts`/`max_ts` 为该 part 的 min/max `ts_exchange_ms`；`total_rows` 为所有 part 行数之和。
- `_SUCCESS`（JSON）：`{"date", "manifest_sha256", "total_rows", "created_at"}`，其中
  `manifest_sha256` 为 `manifest.json` 文件 bytes 的 SHA-256；只在 `--finalize-date` 或日期切换 finalize
  且 manifest 校验成功后**最后原子写**。`--finalize-date` 幂等：已存在一致 `_SUCCESS` 时为成功 no-op；
  part 变动会重建 manifest 再写 `_SUCCESS`。写入失败不会留下半截 `_SUCCESS`。
- `_cursor.json`：`{"version":1,"date","epoch","streams":{"symbol_id:1":{"epoch":1,"seq":123},
  "topic:quote/SZSE:000001":{"epoch":1,"seq":7}}, "rows_written", "updated_at"}`。
  - 每个 StreamKey（`symbol_id:N` 或 fallback `topic:quote/<canonical>`）保存 `epoch` + 最后已写 `seq`；
    重启后按游标续录，`seq <= 游标 seq` 的重复帧丢弃（同 epoch/stream/seq 不重复写）。
  - 游标丢失时扫描该日现有 part 重建各流 max(seq)（epoch 取当前环 epoch），从而不重复写已有行；
    追加新帧仍正常落盘。
  - ring writer 重启导致 `epoch` 变化：该流清空 last_seq 并按新 epoch 重新同步（新 epoch seq 从 1 起，
    旧 epoch 已写行保留，实现 `test_epoch_change_resyncs_stream` 覆盖）。
  - ring 覆盖：按 `write_count - last_seen > slot_count` 判定并告警不补 0；坏槽/坏帧/crc/符号不符分别
    计数并告警，不 panic、不断流。SHM 文件重建（inode/size 变化）自动重开 reader。

## 5. 保留与清理

- 默认 `retention_days = 30`；`--prune` 只删除**早于** `today(Asia/Shanghai) - retention_days` 且带
  `_SUCCESS` 的日期目录（非日期目录、未 finalize 的目录一律保留并 warn，fail-closed）。
- `manifest.json` 报告当日 `total_rows` 与各 part 大小（`--status` 也汇总 bytes/rows），便于首日实测校准
  `retention_days`/`shard_rows`。

### 体积估算（首日实测校准）

- quote 约 169 标的 × 1 帧/s × 4 小时交易 ≈ **~240 万帧/日**上限；按设计文档口径 ~74 万帧/日估算：
  40 列（定点整数 + 5 档 20 个 NULL/整数列）+ 元数据，zstd Parquet 约 **30–80 MB/日** 量级；
  30 天 ≈ **1–2.5 GB**（leaf 约 764 GB 空闲，余量充足）。实际以首日 `manifest.json`/`--status` 的
  rows/bytes 为准调整 `retention_days` 与 `shard_rows`。

## 6. 与 PG 7 天热库 / `market_data` 日导口径对齐

- **同源**：recorder 只消费 fetcher 发布的 SHM quote 帧，不新增外部拉取点（唯一外部拉取点仍是
  `stock_a_spider`，除 `docs/a-online-track-c.md` §6 ex_monitor v1 例外）。
- **同字段语义**：`price_e8`/`open_e8`/`high_e8`/`low_e8`/`prev_close_e8` 定点 ×1e8，`total_vol`/`in_vol`/`out_vol`
  为股、`total_amount_e8` 为元×1e8，五档为 Quote 17/18 扁平化，`flags` 与 PG/帧口径一致；与 PG `ticks`/`quotes`
  和 `market_data archive_daily` 日导的 Quote 语义对齐（同源 Quote 字段/内部盘/五档）。
- **已知源差异（frame-contract §8）**：线上腾讯源原始 `f6(total)` 可能 ≠ `f7(out)+f8(in)`（差 0.01–0.04%）；
  recorder **原样落列** `total_vol`/`in_vol`/`out_vol`，不重算、不修正、不伪造等式；审计分别保留 total 与 in/out 核对。
- **canonical 仍归 `market_data`**：`cn/ticks`、`cn/bars_1m`、`cn/bars_5m`（及 main 确认的 `quotes`/`1d` 口径）
  由 `market_data` 唯一离线生产者产出；本录制是 5 档盘口的补充历史数据集（`cn/book_quote_5l`），不替代
  `archive_daily`、不改其脚本/cron、不改 PG schema。
- 下游（console/factor_maker/factor-research）M6/M7 保持读 PG 不变；本数据集供后续研究/回放消费。
- 与 PG 7 天热库的关系：PG 继续服务 7 天热查询（`pg_retention` guard 不变）；recorder 输出按 30 天保留并可
  按需调整，不与 PG 清理互相依赖。

## 7. 错误处理与测试

- short read / 损坏 SHM 头 / 坏帧（CRC、长度、protobuf、symbol 不符）：按 M5 reader 规则分类计数 + stderr
  告警，不 panic，下一轮重试/重开；parquet 写入失败保留内存 pending 行（及清理临时文件）并告警，重试写
  成功后才会更新 manifest/cursor，绝不写半截 `_SUCCESS`。
- 离线隔离：脚本不 import 网络/数据库客户端库，不写 PG，不新增端口。
- 测试：`tests/python/test_trade_cn_book_recorder.py`（16 tests，duckdb 读回 Parquet 校验列/定点/五档/NULL/
  manifest sha/游标/epoch/finalize/prune/配置热更新/离线隔离）；全套 Python：
  `python3 -m unittest discover -s tests/python -p 'test_*.py' -v`（M5 12 + M7 16）。
