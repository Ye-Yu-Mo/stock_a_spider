# A 股在线统一帧契约提案（quote kind=6 扩展 / tick kind=7 扩展 / bar kind=8，schema=1）

> **last_verified: 2026-12-31**（M15 docs 真源收口：仅头部标注与索引核对；正文未改，2026-12-15 签核版）
>
> 2026-12-15 · plan@stock_a_spider。依据 `trade_system/docs/13-online-data-plan.md` §2、D101–D103；
> 对齐 `quant-core/docs/qc-dist.md`（43 字节信封）、`quant-core/docs/market-shm.md`、
> `market_data/docs/tw-online-frame-contract.md`（Track B 已由 main 签核：**kind=6 quote、kind=7 tick**，
> **quant-core `qc-dist` 是 Kind/Schema 唯一登记处**）。
>
> 本文件是 **Track C wire schema 提案**：在 Track B 已冻结的 Quote(6)/Tick(7) 字段号上**只追加兼容字段**，
> 并申请新 **kind=8 `bar`**；实现前请 quant-core plan 确认（§6）。schema 冻结后与 Track B 共用同一套定义，
> 不另建第二份。**不兼容变更 = 新 `schema_version`。**

## 1. 信封（与 qc-dist / Track B 完全一致，43 字节 + payload）

所有整数大端；CRC32C(Castagnoli) 覆盖 `header[0..39] + payload`。

| 偏移 | 长度 | 字段 | 取值（A 股在线） |
|---:|---:|---|---|
| 0 | 4 | `magic` | `0x514D5A4D`（"QMZM"） |
| 4 | 1 | `version` | 1 |
| 5 | 1 | `kind` | **6=quote**；**7=tick**；**8=bar**（新申请；1–5 沿用 qc-dist，5=control） |
| 6 | 1 | `flags` | bit0 snapshot、bit1 last-in-batch、bit2 has_gap_start（沿用 qc-dist） |
| 7 | 2 | `schema_version` | **1**；不兼容变更 = 新版本 |
| 9 | 8 | `seq` | 按 `(kind, canonical symbol)` 单调递增，从 1 开始（同一 writer epoch 内） |
| 17 | 8 | `ts_exchange_ms` | 交易所/源时间 epoch ms（quote/tick=源行情时间；bar=bar 起点） |
| 25 | 8 | `ts_recv_ms` | leaf 接收/组帧时间 epoch ms（新鲜度/延迟） |
| 33 | 2 | `symbol_id` | **A 股 interned u16**（1..N，由 `trade-cn-symbols.json` 维护；见 §4）；**映射表未命中时 fallback = 0 + payload.symbol canonical 字符串（不丢帧，见 §4）** |
| 35 | 4 | `payload_len` | payload 字节数；≤ 1 MiB（沿用 qc-dist `MAX_PAYLOAD_LEN`） |
| 39 | 4 | `crc32c` | CRC32C over `header[0..39] + payload` |
| 43 | N | `payload` | protobuf（prost 手写/生成；字段号见 §2/§3） |

- **与 Track B 的 `symbol_id` 差异**：Track B 台股用 `symbol_id=0` + payload `symbol` 字符串；
  A 股需要本地 SHM 按 `symbol_id` 提供 `latest(symbol_id)` / `read_since(seq,symbol_id)`，且 6 位代码
  （如 `560010`）超出 u16 范围，故提案 **interned u16**（由 writer 的符号表分配并持久化，append-only 不复用），
  同时 **payload 字段 1 `symbol` 仍为 canonical 字符串**（`SSE:560010` / `SZSE:000001`），
  不依赖 symbol_id 也能还原。请 quant-core 确认此差异（或统一改按 payload symbol 键控 SHM）。
  **fallback（main 签核 2026-12-15）**：符号表映射未命中时（新股/新 ETF/表尚未更新），**不得丢帧**：
  `symbol_id=0`，payload `symbol` 必须填 canonical 字符串；消费者在 `symbol_id=0` 时必须按 payload symbol
  键控 latest/seq（不能把不同标的的 0 混在一起），并计数 `symbol_id_fallback_total` 供告警。
  writer 正常启动/热更新 watchlist 时把新标的 append 到符号表；fallback 只作防丢帧兜底。
- 校验顺序/坏帧处理沿用 qc-dist：magic → version → kind → schema_version → payload_len → crc32c → protobuf；
  任一失败**丢弃 + 分类计数**（bad_magic/bad_version/bad_kind/bad_schema/bad_len/bad_crc/bad_payload），不 panic、不断流。
- **symbol 一致性校验（main 签核 2026-12-15）**：
  - 传输/逻辑 topic 为 `<kind>/<canonical symbol>`；解码时校验 `payload.symbol == topic 后缀`，
    不一致按 `bad_symbol` 丢弃 + 计数（不静默接受错配）；
  - SHM 无 topic 字符串：按 `symbol_id` 匹配 `trade-cn-symbols.json` 的 canonical 名称（id≠0 时
    `payload.symbol` 必须等于表项；不符记 `bad_symbol` 丢弃）；`symbol_id=0` fallback 时以
    `payload.symbol` 为准，须符合 canonical 格式（`SSE:`/`SZSE:`+6 位码），否则丢弃。
  - canonical symbol 格式：`SSE:<6位码>`（5/6 开头）或 `SZSE:<6位码>`；未来 BSE 另加前缀。
- 报价/数量口径（A 股源 → 帧）：
  - 价格 `*_e8 = round(price_f64 * 1e8)`（读码源值 3 位小数内；测试以 fixtures 锁定）；
  - 量一律 **股**（腾讯/新浪原始字段 ×100 后）；
  - 金额一律 **元×1e8**；腾讯字段 57（万元×10000→元整数）×1e8。单只标的日成交额远低于 int64 上限（~9.2e10 元）。
  - 缺失值不用 0 伪造；按 flags 标注（`Quote.flags` 是 **payload 级**字段，与 43B 信封 flags 命名空间独立；
    Track B bit0 `last_missing`、bit1 `bid_ask_fallback_mid`、bit2 `exchange_ts_missing`；A 股无盘口源如东财时
    bids/asks 为空并按既有规则处理）。
  - **量等式契约与已知源差异**：合成契约 fixture 锁定 `in_vol + out_vol == total_vol`；但线上腾讯源原始字段
    **`f6(total) ≠ f7(out) + f8(in)`** 是已知上游源差异（6/6 标的 raw_gap≠0，差 0.01–0.04%，见 §8）。
    producer 必须**原样透传** `total_vol`/`in_vol`/`out_vol`：不得归一化、不得改写任一字段伪造等式、不得静默放宽；
    审计保留三者各自独立核对（raw ↔ SHM ↔ PG），`sum_gap` 仅作诊断并归类为已知源差异。

## 2. `Quote`（kind=6, schema_version=1）

**字段 1–14 与 Track B `market_data/docs/tw-online-frame-contract.md` §2 完全一致、不得重编号**；
A 股仅在尾部追加 15–18（proto3 未知字段向后兼容；TW 侧可忽略/填 0）：

| tag | 字段 | 类型 | 说明 |
|---:|---|---|---|
| 1 | `symbol` | string | canonical：`TWSE:2330` / `TPEX:00679B` / **`SSE:560010` / `SZSE:000001`** |
| 2 | `last_e8` | int64 | 最后成交价（A 股 `Quote.price`） |
| 3 | `open_e8` | int64 | 开盘价 |
| 4 | `high_e8` | int64 | 最高价 |
| 5 | `low_e8` | int64 | 最低价 |
| 6 | `bid_e8` | int64 | 买一价（A 股取五档第 1 档；无盘口=0） |
| 7 | `ask_e8` | int64 | 卖一价（同上） |
| 8 | `bid_qty` | int64 | 买一量（股） |
| 9 | `ask_qty` | int64 | 卖一量（股） |
| 10 | `total_vol` | int64 | 当日累计成交量（股） |
| 11 | `total_amount_e8` | int64 | 当日累计成交额（元×1e8） |
| 12 | `prev_close_e8` | int64 | 昨收 |
| 13 | `market` | uint32 | 1=TWSE, 2=TPEX, **3=SSE, 4=SZSE**（5=BSE 预留） |
| 14 | `flags` | uint32 | bit0 last_missing；bit1 bid_ask_fallback_mid；bit2 exchange_ts_missing（沿用 Track B） |
| **15** | **`in_vol`** | int64 | **A 股新增**：累计内盘量（股；腾讯字段 8×100；TW=0） |
| **16** | **`out_vol`** | int64 | **A 股新增**：累计外盘量（股；腾讯字段 7×100；TW=0） |
| **17** | **`bids`** | repeated `Level` | **A 股新增**：五档买盘（`Level{1 price_e8:int64, 2 volume:int64 股}`）；无盘口为空 |
| **18** | **`asks`** | repeated `Level` | **A 股新增**：五档卖盘（同上） |

- `Level` 为嵌套/独立 message（字段号 1=price_e8、2=volume），与 `market_protocol.QuoteSnapshot.Level` 语义一致
  但用定点 `price_e8`、量股（不用 double）。
- 一次 quote 帧同时承载成交快照 + 五档盘口（不再单独推 `QuoteSnapshot` 帧；payload 约 200B 内，远小于 1MiB）。
- A 股 quote 的 `in_vol + out_vol == total_vol` 是**合成契约 fixture 的断言**（`tests/fixtures/trade_cn_vectors.json` /
  `tests/frame_contract.rs` 锁定），不代表线上腾讯源原始字段恒满足；线上已知源差异与审计口径见 §8。

## 3. `Tick`（kind=7, schema=1）与 `Bar`（kind=8, schema=1）

### 3.1 `Tick`（kind=7）

字段 1–5 与 Track B §3 一致；A 股追加 6：

| tag | 字段 | 类型 | 说明 |
|---:|---|---|---|
| 1 | `symbol` | string | canonical symbol |
| 2 | `price_e8` | int64 | 成交价（A 股=`Quote.price`） |
| 3 | `volume` | int64 | 成交量（股；A 股=相对上一采样累计量的差分，首样本/回退为 0） |
| 4 | `side` | uint32 | 0=unknown, 1=buy, 2=sell（A 股轮询样本恒 0） |
| 5 | `trade_ts_ms` | int64 | 成交/行情时间 epoch ms（A 股=`Quote.ts`） |
| **6** | **`serial`** | int64 | **A 股新增**：每标的每日单调采样游标（从 1 递增，重启从 PG `max(serial)` 续接；TW=0） |

### 3.2 `Bar`（kind=8，**新申请**；schema=1）

A 股 1m/5m/1d 实时聚合 K 线（PG `klines` 的帧化；TW 的 1m 可后续复用）：

| tag | 字段 | 类型 | 说明 |
|---:|---|---|---|
| 1 | `symbol` | string | canonical symbol |
| 2 | `open_e8` | int64 | 开 |
| 3 | `high_e8` | int64 | 高 |
| 4 | `low_e8` | int64 | 低 |
| 5 | `close_e8` | int64 | 收 |
| 6 | `volume` | int64 | 成交量（股；累计量差分） |
| 7 | `total_amount_e8` | int64 | 成交额（元×1e8；累计量差分） |
| 8 | `period` | uint32 | `market_protocol.Period` 枚举值：**1=1m, 2=5m, 6=1d**（与 `Period::M1=1/M5=2/D1=6` 对齐；qc-dist bar1m 的 1=1m 兼容） |
| 9 | `bar_start_ms` | int64 | bar 起点 epoch ms（= PG `klines.ts`；东八区对齐） |
| 10 | `bar_close_ms` | int64 | bar 结束边界 epoch ms（`bar_start + period`；1d 为当日结束边界） |
| 11 | `finalized` | bool | false=进行中（每轮更新）；true=已收（边界/finalize 后不再修改） |
| 12 | `prev_close_e8` | int64 | 昨收（源未提供=0 + flag? 预留；当前聚合器不填） |
| 13 | `trades` | uint32 | 成交笔数（A 股源不提供；0） |

- bar 帧也是 **latest+delta**：每 cycle 每标的每周期一个更新帧（进行中 `finalized=false`，同 seq 流递增）；
  边界/finalize 后发 `finalized=true` 的最终帧（同 `bar_start_ms` 覆盖语义，消费者按 seq 取最新/覆写）。
  **quant-core 确认：`finalized=true` 后 producer 不得再发同 bar 帧**；producer 需记录已 finalized 的
  `(symbol, period, bar_start_ms)` 集合（内存/seed）以避免 close/restart 后重发。
- **启动补 finalize 边界（M26，2027-01-02；`f3df3024`）**：PG `klines` 无 finalized 标记列（不改 DDL），
  重启跨分钟/跨日边界后旧 bar 若只留 `finalized=false`，由启动 `seed_at(now)` 恢复——对每个 `(symbol, period)`
  取 `latest_kline` 最新一行：`ts == bar_start_for(period, now)` 为 current（seed 聚合器，现行为）；
  `ts < bar_start_for(period, now)` 为 stale（上一归期未收口 bar，只读 PG 行值，**不写 PG、不 seed 聚合器**）；
  仅当该 `(symbol, period)` **无 current 行被 seed** 时（rollover guard：PG 当前窗口行存在 ⇒ 上一归期 bar 已在 rollover 收口）
  补发 1 帧 `finalized=true`（`bar_start_ms` = PG 行 `ts`，`ts_recv_ms = now`，帧格式/schema=1 不变）。
  **幂等边界**：① 同一进程/同一 epoch：复用 publisher 已 finalized 集合去重，严格不重发同 bar `finalized=true`；
  ② 跨 epoch（重启）：每次启动每 `(symbol, period)` 至多 1 帧重述（旧 epoch 帧已随 M16 epoch 递增清环；
  消费者按 `bar_start_ms` 覆盖语义得一致终值；不放大、不重放更深历史）；③ 多日缺失只补最新一行，不为缺失日造行/造帧。
  即「`finalized=true` 后不得再发同 bar 帧」按**进程/epoch 内**严格成立；跨进程重启在无 current 行 guard 时允许 1 次同值重述
  （不改 schema 下的最小代价；若未来需严格跨重启去重，另立 M 讨论持久化 finalized 水位）。
- **M27 测试对齐（2027-01-02；`1554e91e`；Q-stock_a_spider-001=A）**：本条 §3.2 启动补 finalize 语义**不变**；
  CI 红修复仅最小适配 `tests/pipeline_integration.rs::stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames`
  （旧累计 `write_count(Bar)==0` 未计 seed 重述帧 → 改为断言 seed 后恰 1 帧 finalized D1 重述（`prev_day_start`/`close_e8=320_000_000`/`volume=999`/`seq=1`/`epoch=1`）、
  stale 周期增量 0 帧且 PG ticks/quotes=0、已收盘 volume 仍 999、fresh 后新增 Quote/Tick/Bar 各 1 且 Bar 累计 2；
  不改 `src/**`/本契约/allow；M26 test B 不变；详见 `TODO-M27.md`）。
- 频率估算（169 标的、1s）：quote 169 帧/s、tick 169 帧/s、bar 约 169×3=507 帧/s（进行中更新）；
  ~1000 帧/s × ~100–250B ≈ 100–250 KB/s；SHM ring 默认 4096 槽（每 kind）约留 8–24s 窗口，可配置。
- 如果 quant-core 更希望复用现有 kind=3 `bar1m` 的 Kline payload（字段 1–8）而不是新 kind=8，
  请在 §6 确认；本提案倾向 kind=8 以承载多周期+`finalized`/`bar_start_ms`，且不改 `bar1m` 语义。

## 4. 本地 SHM 分发契约（A 股，leaf 本机）

- **布局**：逐字节等价 `quant-core/docs/market-shm.md` §1–§3（quant-core 2026-12-15 确认 v1）：
  - 64B 文件头（大端）：`magic=QMSM(0x514D534D)`、`version=1`、`kind`（6=quote/7=tick/8=bar）、`header_len=64`、
    `slot_count`（2 的幂，默认 4096）、`slot_size`（默认 2048）、`epoch`、`write_count`、`dropped`、
    `symbols_sha`（**符号表文件 bytes 的 SHA-256 前 8 字节，大端 u64**）、`reserved` 16B = 0；
  - 槽偏移 `64 + index * (16 + slot_size)`；槽头 16B：`seqlock u64`（偶稳定/奇写入中）、`len u32`（0=空槽）、
    `crc32c u32`（**CRC32C(Castagnoli) 仅覆盖 `frame[0..len]`，不含 len**）、`frame`（完整 qc-dist 43B 信封 + payload）；
    槽数据区未用字节 0。
  - 写入：`seqlock+=1` → 写 len/crc/frame → `seqlock+=1`；读取校验 seqlock/crc/len；**单写多读、写者不阻塞**；
    慢读者通过 `write_count - last_seen > slot_count` 判覆盖（Overwritten/Gaps，多段，不补 0）；
    `len > slot_size` 的帧 writer 丢弃并 `dropped+=1`；更高 `version` reader 拒绝。
  - 实现方式沿用 qc-market-fwd：`std::fs::FileExt` `pread/pwrite`（不引 unsafe/mmap；Python 用 mmap 只读）。
- **命名空间（独立目录避免与 leaf 上 qc-market-fwd 冲突）**：
  - 根：`/dev/shm/trade-cn`（目录 0700，文件 0600；可配置/测试注入 tmpdir；macOS 测试回退 tmp）；
  - 文件：`trade-cn-quote.shm`、`trade-cn-tick.shm`、`trade-cn-bar.shm`；
  - 符号表：`trade-cn-symbols.json`（`{"version":1,"symbols":{"1":"SSE:560010",...}}`，原子写；
    头 `symbols_sha` = 文件 SHA-256 前 8 字节）；
  - 与 qc-market-fwd 的 `qc-market-*.shm`/`qc-market-symbols.json` 不共名、不共 root，**互不覆盖**。
- **symbol registry**：由 fetcher 启动时合并 `watchlist` + 既有 `trade-cn-symbols.json`：
  已有 id 不变；新代码追加 `max(id)+1`（≤65535，溢出拒绝启动）；移除标的不复用 id；canonical 格式
  `SSE:<code>`（6/5 开头等） / `SZSE:<code>`；启动校验重名/重复 id/空名 → 拒绝启动；符号表变更原子落盘并更新 header symbols_sha。
  **fallback**：运行期遇到表外新标的（watchlist 热更新/临时纳入）不丢帧：`symbol_id=0` + payload.symbol；
  读取端对 id=0 帧按 payload.symbol 建独立 latest/seq（不与已分配 id 混用），并暴露 `fallback` 计数；
  writers 重启时把新标的补进符号表（append）。
- **epoch / seq**：fetcher 每次启动（或 `shm.enabled` 热切换重新开启）`epoch = 旧+1`，
  几何匹配时先原地写新 header（`write_count`/`dropped` 归零、`symbols_sha` 保留），再清零全部
  槽头 16B——新 epoch 独占 ring、不保留旧 epoch 帧；
  **seq/gap 键（quant-core 确认 `StreamKey`）**：interned 命中时 `(kind, symbol_id)`；fallback `symbol_id=0` 时
  `(kind, canonical topic 字符串)`（`StreamKey::Topic`，不再把所有 0 混桶）；`seq` 在 epoch 内从 1 单调递增
  （`symbol_id` 由符号表分配，0 是哨兵不分配）；
  reader 见 epoch 变化清空 last_seq 重新同步（同 qc-market-fwd §4）；
  Gap 分类：`seq = last+1` normal；`>last+1` Gap；`<=last` 忽略/dup；每次返回 `lost` 列表不补 0。
- **客户端交付**：
  - Rust：`stock_a_spider::frame`（编码/解码/CRC/seq）+ `stock_a_spider::shm`（`ShmReader::latest/read_since`、
    `ShmWriter`）；`src/lib.rs` 导出。
  - Python：`python/trade_cn_shm.py`（仅 stdlib：mmap/struct/crc32c/最小 protobuf varint 解码；`latest(symbol_id)`、
    `latest_by_symbol(canonical)`、`read_since(seq, symbol_id)`、CLI `--selftest/--dump/--tail`）；供 console/factor_maker/factor-research 过渡消费。
  - 共享测试向量：`tests/fixtures/` 放与 `quant-core/docs/market-shm.md` 一致的布局/编码测试向量（固定字节），
    stock_a_spider 自测 + quant-core 复核；**不互引 Rust crate 依赖**。
  - 读取端检查 magic/version/kind/schema/len/crc 不符 → 报错（不静默读错）；慢消费覆盖 → Gap。
- **消费者使用建议**：低延迟看最新/增量（factor_maker 选取、console 实时价、未来 quant-core 策略）读 SHM；
  PG 7 天热库继续服务历史窗口查询/控制台图表/研究脚本，避免一次性断读路径。

## 5. 发布/切换语义（D103）

- 本轨**不新增网络端口**：A 股为 leaf 本机，fetcher 写 `/dev/shm/trade-cn/`；无 ZMQ/无公网/无新入站。
- 单写者 = `stock_a_spider`（fetcher 进程）；先写 SHM 帧（成功才算本轮发布），再在同一 cycle 里写 PG
  （保持现有幂等事务；PG 失败只记错误/指标、不阻塞帧分发与下轮；PG 恢复后缺行可由日导出口径记录，不补造）。
  - 注：若要求 PG 与 SHM 严格一致，可在 PG 写入失败时按帧 payload 重放（幂等主键），不另设第二拉取点；
    具体错误处理写入 TODO-M6。
- **超时取消语义（M8，2026-12-22，不改已签核字段号/语义）**：
  - 单写者每 cycle 在 `cycle_timeout_ms` 预算内运行；**协作停止**：逐标的循环顶部（发帧之前）检查 deadline，
    到期停在标的边界（剩余标的不发帧、不推进 serial、不写 PG）→ SHM/serial/PG 一致，0 gap。
  - **硬取消兜底**（`tokio::time::timeout` drop future）：fetch 阶段取消 → 整轮无帧无 serial 无 PG（0 gap）；
    persist 阶段取消在途标的（已发 SHM 帧 + 已提交内存 serial，PG 事务被取消）→ 该 code 在 PG 缺 1 行（1 个 serial gap），
    **不补造、不重放、不双写**；SHM 视角 serial 连续（消费者以 SHM 为准）。
  - 可观测：每次超时一条 `cycle 超时` 结构化 WARN（`phase`/`cooperative`/`elapsed_ms`/`symbols_total`/`symbols_committed`/
    `symbols_done`/`symbols_dropped`/`pg_rows_dropped`/`expected_serial_gaps`/`inflight_symbol`/`timeouts_total`）+
    原子写指标文件 `cycle_metrics.json`（`metrics_path`，schema=1）；验收归见 `a-online-s2-close-checklist.md` §1.3。
- 旧线保留：旧二进制 `stock_a_spider.backup-<日期>` + 旧 `config.toml` 保留约 1 周；旧二进制能读同一 PG schema
  （表结构不变）并忽略未知 `[shm]` 配置节（serde 默认忽略未知字段，实施时测试锁定），回滚只需停新起旧。
- 停旧路径：M6 起移除 WS `push` 空转（`ws://127.0.0.1:8080/ws`）与 spider 内部 retention（30d/365d）；
  旧二进制保留可回滚。

## 6. 签核状态与待确认项

**已签核（main 2026-12-15；quant-core 2026-12-15 确认并写入 `qc-dist-phase2.md`/`market-shm.md`）**：
- 方向同意：quote 追加兼容字段 15–18、tick 追加 6 `serial`、新 kind=8 `bar`、`market` 1=TWSE/2=TPEX/3=SSE/4=SZSE/5=BSE 预留、
  canonical `SSE:`/`SZSE:`、payload.symbol==topic 校验、symbol_id=interned u16 + `trade-cn-symbols.json`（append-only 不复用、
  溢出拒绝启动）；**fallback：映射表未命中时 `symbol_id=0` + canonical 字符串（payload.symbol 必填且为权威、与 topic 一致），
  不丢帧**（已写入 §1/§4）。
- quant-core 确认 kind=8 `Bar` 1–13 字段号与类型（不复用 kind=3 bar1m；同 bar_start 可多次 `finalized=false`，
  `finalized=true` 后不得再发）；Quote 15–18/Level、Tick 6、market 3–5 均为 schema=1 兼容追加；
  `in_vol+out_vol=total_vol` 契约（合成 fixture 口径；线上腾讯源 `f6≠f7+f8` 已知差异见 §8，不改变字段号/类型）。
- SHM：stock_a_spider 自持 `/dev/shm/trade-cn/` writer/reader；布局 version=1 与 `quant-core/docs/market-shm.md` §1–§3
  逐字节一致（crc32c 仅覆盖 frame[0..len]；reserved 16B=0；symbols_sha=符号表文件 SHA256 前 8 字节 BE；epoch 重启+1；
  覆盖判 Overwritten/Gaps 不补 0；更高 version 拒绝）；共享文档 + 测试向量，不互引 Rust crate 依赖；quant-core 复核确认；
  quant-core gateway 只管 `/dev/shm/qc-market-*`，不读 `trade-cn`；未配置 kind 忽略+计数。

**仍待确认（不阻塞 M5/M6/M7 red→green；按本契约与 quant-core 确认版实现）**：
1. 共享测试向量文件位置/格式（拟 `tests/fixtures/trade_cn_frame_vectors.json` + SHM 布局向量；与 quant-core 各自引用同一文档）。
2. SHM 独立命名空间 `/dev/shm/trade-cn/` 与 `trade-cn-*.shm` 文件名的最终复核（quant-core 已确认 self-held，命名按本提案）。
3. `bar` 字段口径（period 用 market_protocol.Period：1=1m/2=5m/6=1d；`bar_start_ms`=PG `klines.ts`；`finalized` 帧时机）。
4. flags 是否需 A 股专用位（如 `no_book`）；当前沿用 Track B payload flags bit0–2。

## 7. 实现确认与测试向量（M5，2026-12-15）

- **实现**：`src/frame.rs`（43B 信封/CRC32C/prost 消息/canonical symbol/StreamKey/SeqTracker）、
  `src/symbol_table.rs`（`trade-cn-symbols.json` v1，append-only/fallback 不分配 0）、
  `src/shm.rs`（`trade-cn-*.shm` v1 头/槽布局、ShmWriter/ShmReader）、
  `python/trade_cn_shm.py`（仅 stdlib 只读客户端 + `--selftest/--dump/--tail`）。
  用法见 `docs/a-online-client.md`。
- **契约对齐确认**：
  - 信封 43B 大端字段偏移与 §1 逐字节一致；CRC32C 覆盖 `header[0..39] + payload`（§1）；
  - `Kind` 6/7/8，protobuf 字段号按 §2/§3（Quote 1–18 含 Level 17/18 与 15/16；Tick 1–6；
    Bar 1–13）；默认值按 proto3 省略，确定性编码；
  - 解码校验顺序：长度 → magic → version → kind → schema_version → payload_len（≤ 1 MiB 且与
    实际长度一致）→ crc32c → protobuf；错误分类 `bad_magic/bad_version/bad_kind/bad_schema/
    bad_len/bad_crc/bad_payload/bad_symbol`，带偏移且不 panic；
  - payload symbol 与 topic 一致性：`validate_symbol_matches_topic`；fallback `symbol_id=0`
    按 `StreamKey::Topic("<kind>/<canonical>")` 分桶；
  - SHM 64B 头 / 槽 `64 + idx*(16+slot_size)` / seqlock / `crc32c` 仅覆盖 `frame[0..len]` /
    `reserved` 16B=0 / `symbols_sha` = 符号表 bytes SHA-256 前 8 字节 BE / `epoch` 重启 +1 /
    slot 取写前 `write_count % slot_count` / 未用字节 0，与 §4 及 quant-core market-shm v1 一致；
    `write_count > slot_count` 时慢读返回 Overwritten/Gaps（多段、不补 0），epoch 变化返回 Stale。
  - `read_since` 语义补充：`seq == 0` 且 ring 未环绕时，首帧之前的序号视为流起点之前（不计
    `lost`）；ring 已环绕或 `seq > 0` 时，首帧前缺失区间计入 `lost`（多段闭区间）。
- **共享测试向量**：`tests/fixtures/trade_cn_vectors.json`（固定字节）：
  - `crc32c_check`：`"123456789" → 0xe3069283`；
  - `frame.quote` / `frame.tick` / `frame.bar` / `frame.fallback_quote`：`payload_hex` /
    `frame_hex` / `decoded`（合成契约 fixture，含 `in_vol + out_vol == total_vol` 与默认值省略）；
    该等式仅锁合成 fixture 的编码/解码往返，**不得用于线上腾讯源数据审计**（见 §8）；
  - `shm.header`（`QMSM` 64B 头，kind=6/slot_count=8/slot_size=512/epoch=3/write_count=17/
    dropped=2/symbols_sha 前缀）与 `shm.slot0`（seqlock=2/len/crc32c/frame/零填充）；
  - `symbols.json` 与 `sha256_prefix_be`。
  - Rust（`tests/frame_contract.rs`、`tests/shm_ring.rs`）、Python（`tests/python/
    test_trade_cn_shm.py`）与 Rust↔Python 对拍（`tests/python_shm_client.rs`）均以该文件锁定字节；
    供 quant-core 复核，不互引 Rust crate 依赖。
- **版本**：`stock_a_spider` 0.6.0；新增依赖 `crc32c = "0.6"`、`sha2 = "0.10"`（纯 Rust，无新增 unsafe/mmap）。

## 8. 已知源差异：腾讯原始字段 `f6(total) ≠ f7(out) + f8(in)`（2026-12-16 核实）

> 依据：S2 v2 只读复核（ops `op-mxpnys2v-3f772a`，2026-12-16 05:14–05:16 UTC）+ 直连腾讯原始字段核对；
> main 判定**不回滚**（`msg-20261216-472437-b6kz`）。

### 8.1 事实

- 腾讯 `qt.gtimg.cn` 原始字段：`f6`（累计成交量 total）、`f7`（外盘 out）、`f8`（内盘 in）。
  线上样本 **6/6 标的 `raw_gap = f6 - (f7 + f8) ≠ 0`**，差幅 0.01–0.04%
  （例：`SSE:560010` `raw_gap = 238,600` 股）。
- S2 v2 同一已知源差异在内部链路的观测：`pg_gap_nonzero 139/200`、`shm_gap_nonzero 128/200`。
- 解析器 → 帧编码 → SHM → PG 对该三字段**逐值一致、原样透传**（单位：原始字段 ×100 = 股）；不是写者 bug。
- S2 v2 的 `same_frame` 9/336 字段差异为**同秒相邻 cycle 竞态**：SHM 先发布新 cycle 帧、PG 同轮提交稍后完成，
  审计按 `ts` 取 latest 时可能跨一拍；不是写者错配。

### 8.2 处理规则（契约行为）

1. **Producer（`stock_a_spider`）**：`total_vol`、`in_vol`、`out_vol` 按源值原样编码 / 发布 SHM / 写 PG / 录制；
   **禁止**把 `total_vol` 改成 `in_vol + out_vol`，也**禁止**按比例调整 `in_vol`/`out_vol`；不得用 0 伪造缺失。
2. **契约断言**：`in_vol + out_vol == total_vol` 仅在合成 fixture（`tests/fixtures/trade_cn_vectors.json`、
   `tests/frame_contract.rs`、录制器测试数据 `tests/python/test_trade_cn_book_recorder.py`）成立，继续保留锁定编解码/往返；
   **不对线上腾讯源数据施加该等式断言**（不改 schema、不改字段语义）。现有 `tests/frame_contract.rs:211-212`
   断言针对合成 fixture（`in_vol=40000`, `out_vol=60000`, `total_vol=100000`），保持不变。
3. **审计 / 告警**：`total_vol` 与 `in_vol`/`out_vol` **各自独立审计**：
   - 逐值核对 raw ↔ SHM ↔ PG；same-frame 对账按 `(ts, seq)`（同 cycle）而非 latest 选取，或容忍同秒相邻
     cycle 一拍差（≤1 cycle），不把一拍竞态判为写者缺陷；
   - `sum_gap = (in_vol + out_vol) - total_vol` 记录为**诊断量**，非零归类为「已知源差异」（信息/ALERT 可保留但不作为回滚门）；
   - 只有「raw 自身相等但内部不一致」或「raw ↔ 内部逐值不一致」才是回归/写者缺陷告警；
     不得静默放宽逐值一致性校验，也不得像 PG 写 0 或改写字段来伪造等式。
4. **下游消费者**：量口径使用 `total_vol`（与 PG `ticks.volume`/`klines.volume` 同源）；需要内外盘拆分时直接用
   `in_vol`/`out_vol`（二者之和不保证等于 `total_vol`）。录制器原样落列（见 `docs/a-online-recording.md`）。
5. **测试说明**：本次为文档口径更新，**不要求改代码/测试**（现有断言仅作用于合成 fixture）。如后续要补已知源差异的
   回归测试，应新增「raw_gap 非零的 quote 经解析/编码/SHM/PG 原样透传且不被改写」的 fixture/测试，按 todo 流程实现。
