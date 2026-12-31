# A 股在线数据只读盘点（Track C / D101–D103）

> 状态：**historical**（M4 只读盘点快照，基于 2026-12-10 inventory/文档；**不是当前线上事实**）；last_verified: 2026-12-31（M15 仅头部状态标注，正文未改）。现行设计见 `docs/a-online-track-c.md`；线上事实以 `infra/inventory/` + ops 只读确认为准。
>
> 2026-12-15 · plan@stock_a_spider。**只读盘点，不改线上/不部署/不 ssh。**
> 事实来源：本仓 `src/**`、`migrations/0001_init.sql`、`README.md`、`config.toml.example`、
> `tests/**`；伞仓 `docs/{03-services,04-data,07-gotchas,08-issues,10-modules,13-online-data-plan,online-data-inventory}.md`；
> `infra/inventory/{cron/leaf.crontab,ports.csv,services.yaml}`（快照 2026-12-10）、`infra/docs/evidence/OPS.jsonl`；
> `market_data/scripts/{archive_daily,record_tw_quotes,build_tw_intraday_bars,pg_retention}.py`、
> `market_data/src/market_data/retention/pg.py`、`market_data/docs/{pg-retention,retention-policy.yaml}`；
> `factor_maker/src/factor_maker/feed.py`、`console/backend/src/console_api/data/marketdb.py`、
> `factor-research/scripts/{t_screen,t_sim}.py`、`ex_monitor/src/{quote,run}.rs`；
> `quant-core/docs/{qc-dist,market-shm,single-market-fetcher}.md`、`quant-core/crates/qc-market-fwd/**`；
> `market_data/docs/{tw-online-inventory,tw-online-track-b,tw-online-frame-contract}.md`。
> **本文件中的进程/定时/线上配置均来自文档或 12-10 快照；切换前由 ops 做只读复核（见 §8）。**

## 1. 外部数据源与拉取点

| 源/拉取点 | 位置 | 端点/方式 | 用途 | 频率 | 现状 |
|---|---|---|---|---|---|
| **`stock_a_spider`** | leaf 常驻（`/home/jas/apps/stock_a_spider`） | 腾讯 `qt.gtimg.cn`（主，批量）
→ 新浪 `hq.sinajs.cn`（备 1，批量，需 `Referer`）→ 东财 `push2.eastmoney.com`（备 2，逐只 JSON） | A 股 watchlist 实时行情 → PG + WS 推送 | 交易时段（东八区 09:30–11:30 / 13:00–15:00）每 **1s** 一轮（`poll_interval_secs=1`） | **唯一连续 A 股在线拉取点**；读取码 `src/source/`、`src/config.rs` |
| **`ex_monitor`** | **MacBook Air** launchd（09:20，`--scheduler`） | 腾讯 `qt.gtimg.cn`（ETF 单只）；新浪（IM/IC 期货） | 外部母单提交/补单时取价格 | 母单提交时按需（非连续轮询；`poll_interval_secs` 默认 300s 是母单轮询节拍） | **独立外部拉取点**（执行路径，Air 上）；读码 `ex_monitor/src/quote.rs`、`run.rs:1830` 附近 |
| `scripts/research/contest_mark.py` | 根 `scripts/`（手工/研究） | 腾讯 `qt.gtimg.cn` 批量 | 比赛/研究手工取价 | 手工 | 非生产；不在在线链路 |
| `market_data/scripts/cb_update.py` | leaf cron | 腾讯 `web.ifzq.gtimg.cn` + 东财 `push2` | 可转债日线/列表 | 工作日 08:50 UTC 日更 | 不同资产（可转债）、日频离线生产；不在 A 股实时行情范围 |
| `console/backend/src/console_api/data/fx.py` | leaf console | 新浪行情（FX） | 汇率 USDCNY/TWDCNY | 按需/缓存 | 不同数据类（FX）；不在本轨 |

- 三源 failover 实测/设计：腾讯、新浪批量 200 只 0.16–0.24s，源级预算 800ms、cycle 预算 4000ms；
  东财 200 只串行单请求在 800ms 内跑不完，生产里实际只快速失败（PLAN M2 F8）。
- 单位（读码 `src/source/tencent.rs`）：腾讯价格/开高低收 `f64`（原始字符串 3 位小数）；成交量/买卖量字段 ×100
  转**股**；成交额优先取字段 57（万元 4 位小数）×10000 → **元**（整数），否则字段 37×10000；五档价/量同样量×100 转股。
- 新浪解析与腾讯一致性由 `tests/three_source_consistency.rs`、`tests/quote_snapshot.rs` 锁定。
- 当前 watchlist 具体标的数**以线上 `config.toml` 为准（待 ops 只读复核）**；文档记录为约 200 只 /
  **169 只 ETF**（`docs/online-data-inventory.md`、`docs/ideas/idea-sector-etf-momentum.md`）。
- 交易时段外不拉取；`holidays = []`（线上，PLAN M2 F7），节假日靠「非当日 quote 整条跳过」防护。

## 2. 数据产品、schema 与当前终点

表结构见 `migrations/0001_init.sql`（`market` 值 A 股为 `'A'`，台股为 `'Tw'`/`'tw'`，见 `src/symbol.rs`）。

| 数据 | PG 表 | 写入语义（读码 `src/db.rs`、`src/pipeline.rs`） | 频率/覆盖/体量 | 可回补性 | 当前归档/终点 |
|---|---|---|---|---|---|
| 轮询样本 `ticks` | `ticks (market, code, ts, serial, price, volume)` PK `(market,code,ts,serial)` | 每 cycle 每标的 1 行：`price`=最新价、`volume`=相对上一采样累计量差分、`serial` 每标的每日从 1 递增（重启从 PG `max(serial)` 续接）；**不是逐笔** | 约 1s 轮询；169 只 ETF（文档）；今日约 **74 万行/日**（online-data-inventory） | **不可再生**（源只给实时快照；盘后无法补） | PG 热库；`archive_daily.py` 导 `cn/ticks`（`~/data/archive/ticks/cn/symbol=*/date=*`，含 canonical sidecar）；`backup_pg_market.py` 另备 parquet → termux |
| 最新快照 `quotes` | `quotes (market, code, ts, price, open, high, low, pre_close, volume, amount, in_vol, out_vol)` PK `(market,code)` | 每 cycle 每标的 **upsert 覆盖**；`in_vol`/`out_vol` 为累计内外盘（股）；只保留最新一行/标的 | 每 cycle 覆盖；表小（约 170 行） | 覆盖式、非历史序列；可由 ticks/klines 重算当轮但历史不留 | **无 canonical dataset**（`pg_retention` 命中 `no_dataset`，不读不删）；仅 `backup_pg_market.py` 每日全表 dump |
| 实时聚合 K 线 `klines` | `klines (market, code, period, ts, open, high, low, close, volume, amount, turnover, pre_close)` PK `(market,code,period,ts)` | 由 `KlineAggregator` 从快照累计量差分聚合 1m/5m/1d；每 cycle upsert **进行中 bar + 越界 finalize 的 bar**；`ts` 为 bar 起点 epoch ms（东八区对齐）；收盘 `finalize_day` 写未收 bar | 1m/5m/1d；每标的每周期更新进行中 bar（1m/5m/1d 共 3 行） | 由 ticks 聚合可重建（同源）；1d 另有 `market_a.duckdb` 日更离线源（可回补） | `archive_daily.py` 仅导 `cn/bars_1m`、`cn/bars_5m`；**PG `klines(1d)` 不在 `archive_daily` 表内**（日线归档走 `archive_bars.py` 读 `market_a.duckdb`） |
| 五档盘口 `QuoteSnapshot` | **无表** | 腾讯/新浪一次请求同时解析 5 档买卖（价×1e8 前的 `f64`、量股）；`pipeline` 先落库成功再 `push.send_snapshot`，**仅推 WS、不落库** | 每 cycle 每标的（有盘口源时）；东财不提供盘口 | **不可再生**（源只给实时 5 档；当前逐轮丢弃，未持久化） | **当前未录制**（仅存在于进程内 → 死 WS 推送） |
| 推送帧 | 无 | `market_protocol` 0.3 `TransportFrame`（Quote/Tick/Kline/QuoteSnapshot）protobuf binary over WS；有界队列 best-effort、无 ACK/outbox；`[push].ws_url = ws://127.0.0.1:8080/ws` | 每 cycle 每标的 4 类消息 | — | **webserver 未运行（连接拒绝空转）**（PLAN §6.5）；旧路径 |

- 保留：`stock_a_spider` 自身在收盘任务里 `DELETE FROM ticks WHERE ts < now-keep_ticks_days(30d)`、
  `DELETE FROM klines WHERE ts < now-keep_klines_days(365d)`（`src/db.rs:277-301`，**无 market 过滤**，会作用于同表台股行）；
  同时 `market_data` 的 7 天守卫（M47，`retention-policy.yaml`：`ticks`/`klines:1m:cn`/`klines:5m:cn`/`quotes` = 7d）
  已于 2026-12-12 切 `--apply`（ops `op-mxjzljch-c9e037`，wrapper 每日 10:20 UTC 区间滚动）。
- **旧清理与导出 cron 现状（快照 + ops 证据，待 ops 复核）**：`infra/inventory/cron/leaf.crontab:92` 原为
  `50 9 * * 1-5 … archive_daily.py --clean`；2026-12-12 `apply_offline_m47_apply.sh` 把整行注释
  （`active_clean_before=1 → after=0`，标记 `M47-DISABLED`）。该脚本同时承担**当日导出**与旧清理；
  被整行停用后，**12-12 起是否仍有每日 `archive_daily` 导出需 ops 只读确认**（cron 快照止于 12-10）。
  若实际停导，`pg_retention` 对新日期会因 canonical `missing_unit` fail-closed 保留 PG 行（不删），不会丢数。

## 3. 进程 / 定时 / 依赖（快照与证据）

### leaf（UTC）

| 项 | 内容 | 来源 |
|---|---|---|
| `@reboot /home/jas/apps/stock_a_spider/start.sh` | 确保 PG 容器 → 等 ready → 起 spider（幂等 pid/flock 守卫） | `leaf.crontab:5`，`deploy/start.sh` |
| `*/2 * * * * …/spider_watch.sh` | 进程/PG/交易时段 ticks 新鲜度（180s）看护；连续 3 次不健康告警，恢复通知 | `leaf.crontab:123`，`deploy/spider_watch.sh` |
| `46 9` / `47 9`（工作日） | `archive_bars.py --what daily --market cn` / `--what intraday --since-date` → `market_a.duckdb`、`market_tw_intraday.duckdb` 归档；**不读 PG 在线表** | `leaf.crontab:90-91` |
| `50 9`（工作日） | ~~`archive_daily.py --clean`~~（整行被注释，见 §2） | `leaf.crontab:92` + `OPS op-mxjzljch` |
| `45 7` 每日 | `infra/scripts/reporting/backup_pg_market.py`：PG `ticks`（前一 UTC 日）/`klines`（**全表**）/`quotes`（**全表**）→ `~/data/backup/pg_market/<date>/` → termux（保留 7 天）；只读 PG、不删源 | `leaf.crontab:113`，脚本读码 |
| `10:20` systemd user timer | `pg-retention.timer` → `~/bin/pg_retention_daily.sh`（区间 `--start today-21 --end today-1 --apply`） | `OPS op-mxjzljch`、`op-mxjzok4h`、`market_data/docs/pg-retention.md` |
| `0 23`（工作日） | `check_freshness.py`（仅 DuckDB + `quote_samples` + LOB/币圈等；**不检查 stock_a_spider 的 ticks/klines/quotes**） | `leaf.crontab:40`、`docs/08-issues.md` |
| `30 2` / `5 6`（工作日） | `factor_maker/deploy/run_daily.sh`（A 股盘中轮，asof/当日 bar/尾部缺口读 psql `klines`） | `leaf.crontab:15,47` |
| `console.service`（8501） | 控制台后端，读 psql `klines` A 股 1m / 实时价 | `docs/03-services.md`、`marketdb.py` |
| PG `stock_a_spider_pg`（5432） | 库 `stock_a_spider`；A 股在线表 + 台股 `quote_samples`/`klines(tw,1m)` + `equity_daily` + `tw_paper`/`ex_monitor` schema 等；`ports.csv` 记录 `0.0.0.0:5432` | `infra/inventory/ports.csv:12` |

- 线上 web 推送：`ws://127.0.0.1:8080/ws` 无服务（PLAN §6.5），`push.rs` 的 writer 持续重连失败，不从数据路径阻塞。
- 线上配置 `holidays=[]`、watchlist 200 只（文档）等**待 ops 只读核实**（`config.toml` 在 leaf，plan 不 ssh）。

## 4. 下游消费者矩阵（A 股在线数据）

| 消费者 | 位置 | 读取路径/表 | 节拍/用途 | 切换影响 |
|---|---|---|---|---|
| `factor_maker` | leaf cron 02:30 / 06:05 UTC | DuckDB attach PG `{alias}.klines`：`market='A' AND period='1d'` 当日 bar / 区间尾部缺口；预检 `check_psql`；候选池=`psql_today` | 盘中一轮（10:30 CST）/ 补跑；策略调仓/执行依据 | **关键依赖**：切 SHM/改表前必须保证同字段/同语义或改造完成（见 `feed.py` 文档） |
| `console` | leaf 8501 | `marketdb._psql_klines("cn",...,"1m")` 盘中图、5m 由 1m 聚合；`latest_psql_prices`（1m 最新 close，20s 缓存）用于 A 股估值；`_freshness` 读归档/DuckDB（非 PG 在线表） | 页面请求（缓存 15–20s） | 读 PG 1m `klines`；若改表需同步 |
| `market_data` `archive_daily.py` | leaf cron（原 50 9，现被注释待复核） | 读 PG `ticks`、`klines(market='A',1m/5m)` 按台北日导出 Parquet（`cn/ticks`、`cn/bars_1m`、`cn/bars_5m`）+ sidecar；原 `--clean` 10/30/90d 已停 | 每日 09:50 UTC | **canonical 离线生产者（D71）**；需恢复每日导出并保持字段口径 |
| `market_data` `pg_retention.py` | leaf systemd timer 10:20 UTC | 读 PG 当天/区间 A 股/台股在线表行 + canonical parquet，验证 PG⊆canonical 后按 7d 清理；`quotes` 无 dataset 不删 | 每日 | 7 天热库唯一守卫（待接管 spider 内部 retention） |
| `market_data` `backup_pg_market.py` | `infra` cron 07:45 UTC | 读 PG 全表/日切片写 `~/data/backup/pg_market` + termux | 每日 | 备份链路（非 canonical；`klines`/`quotes` 全表 dump 与日导出重叠，待定是否收窄） |
| `market_data` `check_freshness.py` | leaf cron 23:00 UTC | 不查 `ticks`/`klines`/`quotes` PG 在线表 | 每日 | **盲区**：A 股在线仅在 spider_watch 交易时段查 ticks 新鲜度 |
| `factor-research` 研究脚本 | leaf/手工 | `t_screen.py` / `t_sim.py` attach PG `READ_ONLY` 读 `klines` 1m ETF 做 T 研究 | 手工/研究 | 只读；1m 数据来源 |
| `ex_monitor` | **MacBook Air** | 不读 PG 在线表；提交母单时直连腾讯 `qt.gtimg.cn` 取 ETF 报价（+新浪 IM/IC 期货）；写自己的 PG schema `ex_monitor` | 事件驱动 | 独立外部拉取点；跨主机，需 main 决定是否保留例外/如何接入 SHM |
| `market_board`（退役 UI） | leaf | 旧代码读 PG `klines` 有 `market='cn'` 错（`docs/08-issues.md`）；UI 12-02 停用 | — | 不在本轨 |
| webserver（WS 推送） | 无进程 | 无 | — | 旧路径空转，待停 |

## 5. 契约现状（本仓/相关仓）

| 契约 | 现状 | 文件/位置 |
|---|---|---|
| PG 表结构 | `symbols` / `ticks` / `quotes` / `klines`；字段/主键如上；**无 finalized/updated_at 标识**（`klines` 无法区分进行中与已收 bar，`factor_maker` 靠时钟卡收盘） | `migrations/0001_init.sql`、`src/db.rs` |
| 现有 WS 协议 | `market_protocol` v1 protobuf（`Quote`/`Tick`/`Kline`/`QuoteSnapshot`/`MarketEnvelope`/`TransportFrame`），价格/量/额均为 `double`；JSON→binary 已迁移（v0.4.0）；best-effort 无 ACK | `market_protocol/proto/.../market_protocol.proto`、`src/push.rs` |
| 统一帧基线（D101） | `quant-core/crates/qc-dist` 43 字节大端信封：`magic(0x514D5A4D)/version/kind/flags/schema_version/seq/ts_exchange_ms/ts_recv_ms/symbol_id(u16)/payload_len/crc32c` + protobuf payload；**价格 `i64×1e8`、不用 float**；`seq` 按 `(kind, symbol)` 单调；已有 kind 1=index/2=mark/3=bar1m/4=funding/5=control；坏帧丢弃+分类计数 | `quant-core/docs/qc-dist.md`、`docs/13-online-data-plan.md` §2 |
| Track B 已分配（main 签核 2026-12-15） | **kind=6 quote**（payload：symbol/last_e8/open_e8/high_e8/low_e8/bid_e8/ask_e8/bid_qty/ask_qty/total_vol/total_amount_e8/prev_close_e8/market/flags）、**kind=7 tick**（symbol/price_e8/volume/side/trade_ts_ms）；`market` 1=TWSE/2=TPEX；TW `symbol_id=0` + payload symbol；**quant-core `qc-dist` 是 Kind/Schema 唯一登记处** | `market_data/docs/tw-online-frame-contract.md`、`tw-online-track-b.md` §8 |
| 本地 SHM 布局（qc-market-fwd） | 64B 文件头（`QMSM`、version、kind、header_len=64、slot_count、slot_size、epoch、write_count、dropped、symbols_sha、reserved）+ `slot_count` 槽（每槽 16B：seqlock/len/crc32c + frame 原样字节）；`qc-market-<kind>.shm` + `qc-market-symbols.json`（u16 id→name）；reader `latest(symbol_id)` / `read_since(seq,symbol_id)`；覆盖报 Overwritten/Gap；epoch 变更加 1 重同步 | `quant-core/docs/market-shm.md`、`crates/qc-market-fwd/**`、`python/qc_market_shm.py` |
| 当前 A 股缺口的契约 | 无 A 股帧/SHM；无 `bar` 多周期帧；无 `quote` 5 档/内外盘；无 seq/gap/overflow 观测；无 SHM 命名空间/symbol registry；`symbol_id` 对 A 股代码不可直接用（6 位码 > u16） | 本文 §4/§6 |

## 6. 不可再生 / 可回补清单与当前记录状态

| 数据 | 可再生/可回补 | 当前是否每日落 Parquet | 建议（按 D101「能录就录」） |
|---|---|---|---|
| 轮询样本 `ticks` | **不可再生**（历史实时采样无法从源补） | 是（设计上 `archive_daily` → `cn/ticks`；**cron 被停用后待 ops 复核实际是否仍在产出**） | **必须保留每日导出**（M7 收口）；PG 7d 热库 |
| 1m / 5m `klines` | 可由 ticks 重建（但依赖 ticks 先录到）；本身也是实时聚合产物 | 是（`cn/bars_1m`、`cn/bars_5m`；同上 cron 风险） | 保留每日导出；与 ticks 同源同 manifest |
| 5 档盘口 `QuoteSnapshot`（报价快照+五档） | **不可再生**（源只给实时 5 档，当前未存） | **否**（仅在进程内、推死 WS） | **建议录制**：在 quote 帧中携带 5 档；可选 recorder 每日写 Parquet（估 ~74 万帧/日量级、压缩后约数十 MB/日；leaf 764G 空闲；**请在 M4 签核**） |
| `quotes` 最新快照 | 覆盖式、非历史；可由当轮数据重算但不留旧轮 | 仅 `backup_pg_market` 全表 dump（约 170 行/日） | 保留表兼容或降级为 SHM latest 派生；是否建 `cn/quotes` canonical 由 main/market_data 定（M4 签核） |
| `klines(1d)`（A 股 PG） | 可回补（`market_a.duckdb` 来自 free-stockdb 日更） | 否（`archive_daily` 不含 1d；`archive_bars` 归档 DuckDB 日线） | 可不单独归档；保留 PG 1d 供 factor_maker 尾部缺口 |
| 全市场/更宽股票池、逐笔 | 源不提供 / watchlist 外无拉取 | — | 不在本轨（D101 范围=现有在线数据；不扩 watchlist） |

## 7. 现状缺口与重复点（Track C 要解决）

1. **无统一帧/本地分发**：A 股在线只有 PG 写入 + 已死的 WS best-effort 推送；下游只能读 PG 或自行拉源。
2. **重复外部拉取点**：`stock_a_spider`（leaf 连续）之外，`ex_monitor` 在 Air 对 ETF 报价直连腾讯（下单路径），
   属「唯一外部拉取点」的未收口项；`cb_update.py`/`fx.py`/research 脚本属不同资产/用途，需在范围说明中区分。
3. **三重保留/导出重叠**：spider 内部 retention（30d ticks / 365d klines，**无 market 过滤**）、
   `archive_daily --clean`（已停用）、`pg_retention`（7d guard，已 apply）并存过；需收敛为单一 7d 热库守卫 + 单一每日导出。
4. **每日导出断点风险**：12-12 `archive_daily --clean` 整行停用，可能连带停掉每日 canonical 导出；
   `quotes` 无 canonical、`klines(1d)` 不在 `archive_daily`；`backup_pg_market` 全表 dump 与日导出重叠。
5. **不可再生 5 档盘口未录制**（见 §6）。
6. **契约缺口**：无 qc-dist 统一帧/SHM；`market_protocol` 仍 `double`；无 `seq`/`gap`/`crc`/`overflow`/迟滞消费观测。
7. **可观测**：`check_freshness.py` 不查 A 股在线 PG；spider_watch 只在交易时段看 `max(ticks.ts)`；
   无帧/seq/溢出/延迟指标；节假日 `holidays=[]` 已知会误报。
8. **旧推送路径空转**：`push.rs` 向 `ws://127.0.0.1:8080/ws` 重连失败，建议随 M6 停用并保留回滚旧二进制。
9. **写共享 PG 的其它写入者**：台股 `quote_samples`/`klines(tw,1m)`、`equity_daily`、`tw_paper`/`ex_monitor` schema、
   `factor_maker.journal` 等同库不同表/schema；本轨只动 A 股在线三表（`ticks`/`quotes`/`klines market='A'`），
   **不改台股/权益/其它写入者**。

## 8. 待 ops 只读复核清单（切换前）

- leaf `stock_a_spider/config.toml`：watchlist 实际数量/代码、`periods`、`poll_interval_secs`、`keep_*_days`、
  `holidays`、`[push]` 地址；`pgrep stock_a_spider`、`spider.log` 近况。
- leaf crontab 实际当前内容（12-10 快照之后的变化）：`archive_daily.py` 是否仍有 active 导出行、
  `backup_pg_market`、`archive_bars`、`spider_watch`。
- `pg_retention` 最近日志（`~/data/offline/logs/pg_retention.log`）与 PG 行数/窗口：
  `ticks`/`klines`/`quotes` 的 min/max ts、行数；确认 `quotes` 仍 `no_dataset`。
- 复核 `/dev/shm` 现状与余量、leaf 磁盘（文档 764G 空闲）；PG 5432 监听（`ports.csv` 0.0.0.0）。
- `ex_monitor` Air 配置中 `quote.etf_code/etf_map` 与母单频率（确认是否仅是下单时单只 fetch）。
- `archive_daily` / `pg_retention` 当前 owner 与 main 对 `quotes`/`klines(1d)` canonical 的口径。
