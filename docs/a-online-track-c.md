# Track C · A 股在线数据内网单源（设计）

> **last_verified: 2026-12-31**（M15 docs 真源收口：仅头部标注与索引核对；正文未改，M4 设计/签核版）
>
> 2026-12-15 · plan@stock_a_spider。依据 `trade_system/docs/13-online-data-plan.md`、`docs/decisions.md` D101–D103、
> `docs/10-modules.md` M2、`quant-core/docs/{qc-dist,market-shm,single-market-fetcher}.md`、
> `market_data/docs/{tw-online-track-b,tw-online-frame-contract}.md`；盘点见 `docs/a-online-inventory.md`。
> **本文件是设计与契约提案（M4）；代码在 M5–M7 实现（TDD red→green）。不部署/不改线上/不 ssh。**

## 0. 目标与边界（D101–D103）

- **国内类 = 内网单一数据源**：A 股在线行情（watchlist ETF 实时快照/K 线/盘口）只在 leaf 的
  `stock_a_spider` 一个外部拉取点完成，**禁止重复拉取**；停掉已死的 WS 推送与分散/冲突的清理路径。
- **统一协议帧**：沿用 qc-dist 43 字节信封（大端、CRC32C、`seq/schema_version/ts_exchange_ms/ts_recv_ms/symbol_id`、
  protobuf payload、定点 `i64×1e8`）；沿用 Track B 已签核的 **kind=6 quote / kind=7 tick**，
  A 股只追加兼容字段，另申请 **kind=8 bar**（见 `docs/a-online-frame-contract.md`）。
- **本地 SHM 分发供下游消费者**：leaf 本机 `/dev/shm/trade-cn/`，单写多读 seqlock 环（布局对齐
  `quant-core/docs/market-shm.md`：latest+delta、慢消费者丢弃+溢出/gap 计数），Rust/Python 客户端。
  不新增网络端口、不开入站口、不新增 MQ。
- **单写一份 PG 7 天热库 + 每日导出 Parquet**：A 股在线三表 `ticks/quotes/klines(market='A')` 仍只由
  `stock_a_spider` 单写；PG 保留 7 天（`market_data` M47 `pg_retention` guard，canonical 校验后删）；
  每日导出 Parquet 沿用 `market_data` 唯一离线生产者（D71）的 `archive_daily.py` → `cn/ticks`、`cn/bars_1m`、
  `cn/bars_5m`（**需 main 转 market_data 恢复 12-12 被停掉的每日导出并确认 `quotes`/`1d` 口径**）。
- **不可再生数据能录就录 / 按需录制**：`ticks` 与 1m/5m 必须每日导出；5 档盘口当前未落盘（仅进程内），
  提案在 quote 帧携带五档，并可选录制每日 Parquet（见 §5，需 M4 签核）。
- **D103 切换**：开发完经单测 + loopback + 同源/口径对齐验证即切，不设多日影子；保留旧二进制/旧配置约 1 周回滚。
- **不碰**：broker（`stock_broker_a_server`/`broker_client`/8787）、THS 同花顺界面/登录、真钱/EC/5U≤5/PAUSE、
  台股在线（Track B）、LOB/币圈（Track A/D）、离线 G6 删除；不改 `market_protocol` 仓（扩展走 quant-core 登记与上游提案）。

## 1. 现状问题（详见 `docs/a-online-inventory.md`）

1. 拉取点：leaf `stock_a_spider` 每 1s 三源（腾讯→新浪→东财）拉 ~200 watchlist（文档 169 ETF），写 PG
   `ticks/quotes/klines` 并向 `ws://127.0.0.1:8080/ws` best-effort 推送（**webserver 未运行**）。
2. 没有统一帧/SHM：下游只能读 PG 或直连源；WS 推送无 seq/crc/ACK。
3. 保留与导出多处重叠：spider 内部 30d/365d 清理（无 market 过滤）、`archive_daily --clean`（12-12 被整行停用，
   可能连带停掉每日导出）、`pg_retention` 7d guard（12-12 已 apply）；`quotes` 无 canonical、`klines(1d)` 未导出。
4. 重复拉取点：`ex_monitor`（MacBook Air，下单路径）对单个 ETF 直连腾讯取价（+ 新浪期货）；Air 跨主机。
5. 不可再生 5 档盘口被解析但丢弃；`check_freshness.py` 不查 A 股在线 PG。
6. `holidays=[]`、`quotes` 最新快照只覆盖式、PG `klines` 无 finalized 字段（factor_maker 靠时钟判断）。

## 2. 目标架构（Track C，全部在 leaf）

```
 腾讯 qt.gtimg.cn / 新浪 hq.sinajs.cn / 东财 push2（唯一外部拉取点）
                    │  现有 3 源 failover（源预算 800ms / cycle 4000ms / 陈旧行情跳过）
                    ▼
          stock_a_spider（leaf 单进程常驻）
             ├─ normalize（Quote/Tick/五档） + KlineAggregator（1m/5m/1d，active/finalize）
             ├─ 统一帧编码（qc-dist 43B 信封；kind 6 quote / 7 tick / 8 bar）
             ├─ SHM writer  ──▶ /dev/shm/trade-cn/trade-cn-{quote,tick,bar}.shm
             │                  + trade-cn-symbols.json（u16 interned）
             │                  └─ 下游只读：Rust/Python client（factor_maker/console/quant-core/...）；
             │                     慢消费者丢弃 + overflow/Gap 计数；不反压写者
             └─ PG writer（同进程，单写 A 股在线三表；schema 不变）
                    └─▶ PG stock_a_spider: ticks / quotes / klines(market='A')（7 天热库）
                             │
                             ├─▶ market_data archive_daily.py（唯一离线生产者，D71）
                             │       每日 Parquet：cn/ticks、cn/bars_1m、cn/bars_5m + manifest/sidecar
                             ├─▶ market_data pg_retention.py（7d guard，PG⊆canonical 后删）
                             └─▶ 读 PG 的下游：factor_maker（1d 当日/尾差）、console（1m/实时价）、
                                 factor-research（1m 研究）——**表/列不变，零破坏**
```

- **为什么 PG writer 留在同进程**：单写、无跨进程队列、无需新 systemd 单元；`spider_watch.sh` 现有
  「进程/PG/ticks 新鲜度」看护继续有效；回滚只换二进制。SHM writer 同进程；PG schema/列/主键不变，
  旧二进制（v0.5.0）可在 1 周回滚期内直接接管同一 PG。
- **发布顺序**：每 cycle 先产帧写 SHM（成功即本轮发布），再写 PG（保持现有每标的事务与幂等键）。
  PG 写入失败记指标/告警、不阻塞 SHM 与下一 cycle；缺行不补造（与现有「失败则本 cycle 跳过」语义一致）。
- **下游读取**：M5 交付 Rust/Python SHM 客户端；M6 后消费者可按需切 SHM 看实时 latest/增量；
  **M7 前不改 console/factor_maker/factor-research 读 PG 的代码**（改动分派到各自 plan）。

## 3. 统一帧与 SHM（M5 实现；契约见 `docs/a-online-frame-contract.md`）

- 信封与 Track B 共用；A 股扩展：
  - `quote`（kind=6）：Track B 字段 1–14 不变；追加 15 `in_vol`、16 `out_vol`、17 `bids`、18 `asks`（每档 price_e8+量股）；
    `market` 扩 3=SSE/4=SZSE；canonical `SSE:560010` / `SZSE:000001`。
  - `tick`（kind=7）：Track B 字段 1–5 不变；追加 6 `serial`（每日单调游标）。
  - `bar`（kind=8，新申请）：open/high/low/close_e8、volume、total_amount_e8、period（1=1m/2=5m/6=1d）、
    `bar_start_ms`（=PG `klines.ts`）、`bar_close_ms`、`finalized`、prev_close_e8、trades。
- SHM：布局逐字节等价 `quant-core/docs/market-shm.md`（64B header + 16B slot header + frame；seqlock + CRC32C；
  epoch 变更重同步；overwritten/gap 不补 0）；**独立命名空间** `/dev/shm/trade-cn/` 避免与 `qc-market-fwd`
  在 `/dev/shm` 的 `qc-market-*.shm`/`qc-market-symbols.json` 冲突（symbol 表也用 `trade-cn-symbols.json`）。
- symbol_id：interned u16（append-only、不复用、溢出拒绝启动）；payload 仍带 canonical symbol 字符串。
- 交付客户端：Rust `stock_a_spider::frame`/`stock_a_spider::shm`（writer+reader；`latest`/`read_since`）；
  Python `python/trade_cn_shm.py`（stdlib mmap + varint 最小解码；`--selftest/--dump/--tail`）。
- 观测：帧计数/拒绝分类/seq gap/evicted（write_count-last_seen>slot_count）/dropped（超长坏帧）/latest age；
  暴露到日志与可选 metrics；模仿 `push` metrics 但不再走 WS。

## 4. PG 7 天热库 + 每日导出 Parquet（M6/M7）

- **PG 热库**：表结构保持 `migrations/0001_init.sql` 不变（`ticks`/`quotes`/`klines`；market='A'）。
  写入事务/幂等键/单位语义与 v0.5.0 一致；**只补不改**。
- **单写者**：`stock_a_spider` 是 A 股在线三表唯一写入者（现状已如此）；M6 不引入额外 writer。
- **停旧路径**：
  - WS 推送（`src/push.rs`、`[push]` 运行路径）停用/移除（保留旧二进制回滚）；`tokio-tungstenite` 等依赖随后清理；
  - spider 内部 `retention()`（30d/365d，无 market 过滤）停用/移除——**7 天热库清理唯一 owner = `market_data`
    `pg_retention`（M47）**；`keep_ticks_days`/`keep_klines_days` 弃用（旧配置忽略并 warn）。
  - 注意 `quotes` 当前 `no_dataset` 不删；若保留 `quotes` 表则它永远只有最新行；若 main 决定退役/改 canonical 见 §7。
- **每日导出 Parquet（D71：`market_data` 唯一离线生产者）**：
  - 现状 `archive_daily.py` 产出 `cn/ticks`（ticks）、`cn/bars_1m`（klines 1m）、`cn/bars_5m`（klines 5m）
    与 sidecar/index；`pg_retention.py` 以 `verify_existing` 校验 PG⊆canonical 后按 7d 删除。
  - **已知断点**：2026-12-12 `apply_offline_m47_apply.sh` 把 `50 9 … archive_daily.py --clean` 整行注释
    （`M47-DISABLED`），该行同时是每日导出入口 → 需 ops 复核；若确实停导，需 **market_data** 恢复为单独的每日导出
    cron（不带 `--clean`；清理已由 `pg_retention` 接管），并回填 12-12 以来缺口。
  - `quotes` 无 canonical、PG `klines(1d)` 不在 `archive_daily`：需 main 定（建议：`quotes` 保持小表不建 canonical
    或改为 `cn/quotes` 每日快照由 market_data 决定；1d 已有 `market_a.duckdb` 离线日线，可不单独导 PG 1d）。
  - `backup_pg_market.py`（07:45 UTC，全表 `klines`/`quotes` dump + termux 7 天）是备份链路，**不是** canonical；
    与日导出重叠，可在后续 infra/ops 收窄到日切片，不在本轨强改。
- **本仓 M7 工作**：停用内部 retention 的代码/config 清理 + 更新 README/CHANGELOG；提供验证脚本/命令
  （只读：核对 PG 行数/窗口、canonical 覆盖、SHM 健康）；切换/回滚 runbook（ops 执行）；
  与 market_data 的导出 cron 断点由 main 协调。

## 5. 不可再生 / 按需录制（盘点结论，待签核）

- **必须持续录**：`ticks`（轮询样本，不可再生）、1m/5m `klines`（实时聚合，依赖实时源）；
  当前由 `archive_daily` 每日导出 canonical Parquet（cron 断点修复后）。
- **当前未录**：五档盘口 `QuoteSnapshot`（腾讯/新浪每轮提供 5 档买卖，现仅内存→死 WS）；
  `quotes` 表仅最新覆盖。
- **已批准（main 2026-12-15）**：M6 起 quote 帧（kind=6）始终携带五档（零额外拉取、约 +150B/帧）；
  **M7 增加每日录制（不可再生能录就录）**：按交易日把 quote 帧落 Parquet（压缩；列：ts、recv_ms、symbol、
  price、量/额、内外盘、bids/asks 五档、flags）+ `manifest.json`（rows/sha256/范围/schema）+ `_SUCCESS`
  （最后写）；估 ~74 万帧/日、zstd parquet 约数十 MB/日；配保留/清理（热保留与 ack/清理策略按体积实测定，
  leaf 764G 空闲）；与 PG 7 天热库/日导 Parquet 口径对齐（同源同字段语义，可在盘中由 recorder 消费 SHM 全量帧，
  不新增外部拉取）。
- 1d K 线可由离线日线源回补，不强制录 PG 1d 历史。
- 不扩 watchlist、不采全市场/逐笔（源不提供）。

## 6. 重复拉取点与范围边界

- **`ex_monitor`（MacBook Air）**：母单提交时直接 `qt.gtimg.cn` 取单个 ETF 报价（`ex_monitor/src/run.rs:1830`
  附近；`quote.rs`），另有新浪 IM/IC 期货。它是执行路径的短请求，不在 leaf，也没有 leaf→Air 行情分发契约。
  **main 签核（2026-12-15）：v1 例外**——保留现路径、不接入 leaf SHM、不动 ex_monitor；后续 broker 优化再评估。
  已写入本文件「例外清单」；本仓与其它轨不得把该路径当作重复拉取改造对象。
- `scripts/research/contest_mark.py`（手工研究）、`cb_update.py`（可转债日线）、`console/fx.py`（FX）不属于
  A 股在线实时行情，不入本轨。
- 台股在线（`quote_samples`、klines tw）与币圈/LOB 共享同一 PG 实例但不同表/写入者：本轨只动 A 股在线三表，
  不改台股/权益/ex_monitor/tw_paper/journal。

### 例外清单（v1）

| 例外 | 位置 | 保留理由 | 后续 |
|---|---|---|---|
| `ex_monitor` 直接取 Tencent ETF 报价（+Sina IM/IC 期货） | MacBook Air 下单路径 | 事件驱动单只短请求；跨主机执行路径、无 leaf→Air 分发契约；main 2026-12-15 定为 v1 例外 | broker 优化时再评估（接 broker 报价/隧道读 SHM）；本批不动 ex_monitor |
| `cb_update.py`（可转债日线）、`console/fx.py`（FX）、研究脚本手工取价 | market_data / console / research | 不同资产/频率/用途，不属于 A 股在线实时行情 | 按各自仓规划 |

## 7. 切换与回滚（D103：开发完验证即切，不设多日影子）

> 用户 2026-12-15 澄清：**只有 crypto_lob 做双跑**；Track C A 股**开发完成即切换**，不设双跑/多日影子；
> 保留旧线约 1 周回滚。下表对齐在切换当日一次性完成（不新增并行双跑阶段）。

1. **开发验证（M5–M7 测试）**：帧字节锁死（信封/CRC/字段号/定点）；SHM 环 seqlock/覆盖/Gap/epoch；
   Python/Rust 读回一致；fetcher 注入假源 + tmp SHM + 测试 PG（或 fake）端到端：每 cycle 帧与 PG 行一一对应、
   单位/序列号/陈旧跳过不变；旧 WS 移除后无残留；重启恢复 serial/accumulator 一致；无外部网络/无新端口。
2. **部署（ops，非交易时段 01:30–07:00 UTC 之外）**：备份旧二进制/配置（`stock_a_spider.backup-<日期>`）；
   校验新二进制 sha256；`./start.sh`（pid 守卫幂等）；确认 SHM 文件/符号表创建、`/dev/shm` 余量；
   `spider_watch.sh` 看护仍绿。
3. **当日对齐（当日盘中，D103 验证后即切）**：
   - `/dev/shm/trade-cn/*.shm` write_count 递增、latest age < 阈值、seq 无意外 gap、dropped=0；
   - PG `ticks`/`klines` 按既有验收（行数/最新 ts/样本标的字段抽查）与旧逻辑一致；
     `factor_maker`/`console` 读 PG 正常；`quotes` 继续 upsert；
   - 收盘后 `archive_daily` 每日导出正常产出当日 canonical、`pg_retention` 次日无 `verify_failed`；
     M7 五档录制当日 Parquet/manifest/sha/_SUCCESS 连续；
   - 外部只看到 `stock_a_spider` 一个连续 A 股拉取点（除 §6 例外清单）；WS 8080 不再有连接重试日志。
4. **保留旧线回滚（约 1 周）**：旧二进制 `stock_a_spider.backup-<日期>` 与旧配置保留；异常时停新进程 →
   换回旧二进制 → `./start.sh` → 验证 PG 继续写入（表结构未变）；旧配置若含 `[shm]`/新字段被旧二进制忽略需测试锁定；
   不需要改 `pg_retention`/`archive_daily` 的既有配置（canonical 口径不变）。
5. **清理**：1 周无异常后删除旧二进制/旧配置与 `[push]` 残留说明；更新 infra inventory/文档（main/ops）。

## 8. 里程碑拆分（PLAN M4–M7）

| M | 内容 | 类型 | 依赖/产出 |
|---|---|---|---|
| **M4** | Track C 只读盘点 + 单源设计 + A 股统一帧扩展契约提案（**已签核**） | docs | 不写代码/不部署；3 份 docs + TODO-M4；M5–M7 TODO 已立 |
| **M5** | 统一帧编解码（quote/tick/bar，CRC32C/seq/定点）+ SHM ring writer/reader（布局对齐 qc-market-fwd，独立 `/dev/shm/trade-cn` 命名空间，symbol registry + fallback id=0）+ Rust API + Python 客户端（`python/trade_cn_shm.py`）+ 单测/字节测试向量 | code TDD | 依赖 M4 签核；不部署、不接网络；red→green |
| **M6** | `stock_a_spider` 单 fetcher 发布统一帧到 SHM；同进程单写 PG 三表（schema 不变）+ 停 WS 推送；停内部 retention（7d 归 `market_data` guard）；配置热更新/回滚开关；端到端测试 | code TDD | 依赖 M5；不部署；开发完即切（no 双跑） |
| **M7** | 7 天热库/每日导出收口（对接 market_data 恢复导出 cron、`quotes`/`1d` 口径）；**不可再生 5 档每日录制（已批准）**；`docs/a-online-switch.md` ops runbook；下游读 PG 不变说明；D103 切换/回滚由 ops 执行 | code+docs TDD | 依赖 M5（读 SHM 客户端）；与 M6 影响文件尽量不重叠可并行；切主由 ops；旧线保留 ~1 周 |

> 编号沿用 stock_a_spider 既有 M1–M3（均已提交验收）。跨仓 handoff：quant-core（kind 登记/字段号确认、
> SHM/协议上游）；market_data（恢复 `archive_daily` 每日导出 cron、`quotes`/`1d` canonical 口径、`pg_retention`）；
> infra/ops（只读复核、部署/切换/回滚、`/dev/shm`/磁盘/端口观察）；factor_maker/console/factor-research
> （PG 表不变，SHM 新接口先供新消费者/测试）；ex_monitor（v1 例外，不动）。

## 9. 签核结果与待办（2026-12-15 main 批准）

**main 签核决定（ap-mxohdd1w-ee90f5 已批准并 commit）**：

1. **帧**：方向同意——quote 追加兼容字段 15–18、tick 追加 6 `serial`、新 kind=8 `bar`、`market` 3=SSE/4=SZSE、
   canonical `SSE:`/`SZSE:`、payload.symbol==topic 校验、`symbol_id`=interned u16 + `trade-cn-symbols.json`；
   **增加 fallback：映射表未命中时 `symbol_id=0` + canonical 字符串（避免新股/新 ETF 丢帧）**，已写入
   `a-online-frame-contract.md` §1/§4/§6。已转 plan@quant-core 确认 kind=8/字段号/枚举；**quant-core 确认前先做 red 测试**。
2. **SHM**：stock_a_spider 自持 `/dev/shm/trade-cn/` writer/reader；layout/版本/seqlock/覆盖/latest 必须与
   quant-core `market-shm` 契约一致（共享文档 + 测试向量，不互引 Rust crate 依赖）；quant-core 复核确认。
3. **archive_daily/导出**：main 已转 market_data——恢复 `archive_daily` 每日导出 cron（不带 `--clean`），
   补定 `quotes` / `klines_1d` canonical 口径（`pg_retention` 当前 `no_dataset`），fail-closed 保行；
   ops 只读复核当前 cron。本仓按此对接，**不自行改 cron**。
4. **ex_monitor Air 直连腾讯**：**v1 例外**，保留现路径不接入（跨主机执行路径；后续 broker 优化再评估）；
   已写入 §6 例外清单；不动 ex_monitor。
5. **M7 录制 5 档盘口**：**批准**（不可再生能录就录）；parquet/压缩 + manifest/sha/`_SUCCESS`/日导出，
   估体积后配保留/清理；PG 7 天 + 日导 Parquet 口径对齐。
6. **下游**：M6/M7 保持 console/factor_maker/factor-research 读 PG 不变，不强切 SHM；SHM 新接口先供新消费者/测试，
   切换按 D103。
7. **ops 只读复核清单**：main 已转 ops；结果回来再调（`a-online-inventory.md` §8）。
8. **用户澄清（2026-12-15）**：只有 `crypto_lob` 做双跑；Track C 开发完成即切换，不做双跑/多日影子；
   保留旧线约 1 周回滚（已写入 §7）。
9. 约束：不部署/不碰 broker/THS/真钱/EC；M5–M7 可尽量并行 lane（注意影响文件冲突）。

**仍待外部确认（不阻塞按契约先写 red 测试）**：quant-core 对 kind=8/扩展字段/`symbol_id`/SHM 的复核；
ops 只读复核结果；market_data 恢复导出 cron 与 `quotes`/`1d` 口径结果。

## 10. M6 实现状态、配置与回滚语义（2026-12-15）

- **实现**：`src/publisher.rs`（符号表合并/统一帧编码/`ShmWriter` 发布/seq/finalized 追踪/
  fallback `symbol_id=0` + `StreamKey::Topic`）、`src/pipeline.rs`（先发帧后写 PG、PG 失败
  `db_failed` fail-open、状态在帧后提交、`finalize_day` 重试不重发 finalized、`run_retention`）、
  `src/config.rs`（`[shm]` + 环境变量覆盖/校验 + `reload_from_path` 热更新）、`src/main.rs`
  （构造 `Publisher`、日志实际 shm root、按 mtime 热更新、移除 WS push/metrics、retention 开关）。
- **配置**：
  - `[shm]`：`enabled`（默认 true）、`root`（缺省 `/dev/shm/trade-cn` 或 `$TMPDIR/trade-cn`）、
    `slot_count`（默认 4096，2 的幂）、`slot_size`（默认 2048，最小 64）；环境变量
    `SPIDER_SHM_ENABLED/ROOT/SLOT_COUNT/SLOT_SIZE`；非法拒绝启动。
  - `legacy_retention_enabled`（默认 **false**）：默认不再由 spider 删 PG，7 天清理唯一归
    `market_data` `pg_retention`；设为 true 时保留旧 behavior 供临时回滚/测试。
  - `keep_ticks_days`/`keep_klines_days` 保留解析但已弃用（仅 legacy 开启时生效并 warn）。
  - 热更新安全参数：`poll_interval_secs`、`cycle_timeout_ms`、`holidays`、`shm.enabled`、
    `legacy_retention_enabled`（M8 起另加 `metrics_path`，默认 `cycle_metrics.json`，空串禁用，写失败 fail-open；
    env `SPIDER_METRICS_PATH`）；结构性参数（`watchlist`/`periods`/`psql`/`shm.root`/
    `slot_*`/源 URL/`source_timeout_ms`）保留旧值并 warn「需重启」；解析/校验失败整体保留旧值。
  - 旧 `[push]` 节 / `SPIDER_WS_URL` 等忽略但旧配置可加载。
- **发布顺序与失败语义**：每 cycle 先发 SHM 帧（writer 错误/超长丢弃 fail-open 计数
  `shm_errors`），帧后提交 serial/volume/aggregator，再写 PG 事务；PG 失败记 `db_failed`
  并继续其它标的/下一 cycle，不丢弃已发布帧、不补造缺行。stale 标的与 source 错误不发帧不写 PG。
- **cycle_timeout 取消语义（M8 Part A，2026-12-22）**：`run_cycle_until(now_ms, Some(deadline))` 在逐标的
  循环顶部（发帧前）检查 deadline → **协作停止**（标的边界，剩余标的 `symbols_skipped`，0 gap）；
  `tokio::time::timeout` 保留为硬取消兜底（fetch 阶段 0 gap；persist 在途 1 个 serial gap，`inflight_symbol` 记录，
  不补造/不重放/不双写）。结构化 `cycle 超时` WARN + 原子写 `cycle_metrics.json`（`metrics_path`，schema=1：
  `cycles_total/ok/failed/timeout`、`timeouts_fetch/persist`、`cooperative_stops/hard_cancels`、
  `expected_serial_gaps`、`last_timeout`）；契约见 `a-online-frame-contract.md` §5、验收归见
  `a-online-s2-close-checklist.md` §1.3。默认预算不变（4000/800ms；T2 调优留第二批）。
- **回滚语义**：
  - `shm.enabled = false` 为软件级回滚开关：跳过 SHM 发布且不创建 SHM 文件，保留 PG 单写；
  - 完整回滚：停新进程 → 换回旧二进制 `stock_a_spider.backup-<日期>` + 旧 config → `./start.sh`；
    PG schema 不变，旧二进制忽略未知 `[shm]` 配置节（serde 默认忽略未知字段，`tests/config_reload.rs` 锁定）；
  - 旧二进制 v0.5.x 的 WS 推送/内部 retention 仅在旧线回滚期内可用，1 周无异常后清理。

## 11. 实现与验收状态（2026-12-15）

| 里程碑 | 实现 commit | 合并 commit | 验收证据 | 结果 |
|---|---|---|---|---|
| M4 盘点/设计/契约 | `01e22f0`、`9b806ac`、`69d4f1f` | — | docs + main/quant-core 签核 | 已签核（§9）；`a-online-inventory/frame-contract/track-c` |
| M5 统一帧 + SHM 库/客户端 | `4e928c7` | `7000996` | `docs/evidence/M5.jsonl` E1–E13（fmt/clippy/test/Python/package；Q-M5-001 测试修正已接受） | accepted/committed |
| M7 5 档录制 + runbook + CI | `912692c` | `2420a411` | `docs/evidence/M7.jsonl` E1–E7（py_compile/unittest 28/cargo test/package；5 档录制列/manifest/_SUCCESS/游标/保留/runbook） | accepted/committed |
| M6 单 fetcher→SHM + 单写 PG + 停旧路径 | `870a902` | `0df2cd9` | `docs/evidence/M6.jsonl` E1–E23（fmt/clippy/cargo test 127/Python 12/package v0.7.0/watchdog/PG 16 用例；Q-M6-001 测试修正已接受） | accepted/committed |

- **交付物**：Rust `src/frame.rs`/`shm.rs`/`symbol_table.rs`/`publisher.rs`（v0.7.0）；Python 客户端 `python/trade_cn_shm.py`；
  5 档录制器 `scripts/trade_cn_book_recorder.py`；文档 `a-online-{inventory,track-c,frame-contract,client,recording,switch}.md`。
- **兼容性核实（M6 × M7）**：M7 录制器只读 `trade-cn-quote.shm`（kind=6 Quote，含五档）与 `trade-cn-symbols.json`，
  与 M6 publisher 的 SHM v1 布局/编码一致；M6 不改 M5 公共接口/布局；M7 不依赖 M6 内部模块（仅 Python 客户端）。
- **部署前置（仍由 ops/main 完成，本仓未部署/未 ssh）**：
  1. ops 只读复核（`a-online-inventory.md` §8：leaf config/watchlist、当前 cron、PG 窗口/行数、`/dev/shm`/磁盘、端口）；
  2. `market_data` 恢复 `archive_daily` 每日导出（不带 `--clean`）并确认 `quotes`/`klines_1d` canonical 口径
     （`pg_retention` 保持 fail-closed）；本仓未改其脚本/cron；
  3. 切换窗口非交易时段；**仅 `crypto_lob` 双跑**——A 股开发完即切、不做多日影子、旧二进制/配置保留约 1 周回滚；
  4. 发布物：从 canonical HEAD 构建 `stock_a_spider`（standalone `cargo build --release --locked`，在独立副本/临时目录构建，
     **不要**在 `/Users/jasxu/Documents/trade_system/stock_a_spider` canonical 或已释放 lane worktree 里构建，避免与其它构建打架）；
     同时拷贝 `python/trade_cn_shm.py`、`scripts/trade_cn_book_recorder.py`；
  5. 可执行切换/回滚/验收清单：`docs/a-online-switch.md`（已补具体 leaf 路径与只读验证命令）。
- **未做/边界**：未部署、未改 cron/线上、未碰 broker/THS/真钱/EC/ex_monitor；`a-online-frame-contract.md` 的 quant-core
  共享测试向量位置等非阻塞项仍可后续对齐。
