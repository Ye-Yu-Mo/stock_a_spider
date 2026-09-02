# TODO-M1: 盘口五档推送（QuoteSnapshot）

---

## 目标

- 让 stock_a_spider 除了推 Quote/Tick/Kline，还推盘口五档（`QuoteSnapshot`），供 market_webserver 的「盘口图 + 盘口深度热力图」消费。
- 所属 Milestone: 根 PLAN M5.5（market_webserver 前置任务 1）

## 背景

当前 spider 的 `Quote` 类型只有最新成交快照（price/open/high/low/volume/amount），**没有盘口字段**（bid1-5 / ask1-5）。`market_protocol` 的 `QuoteSnapshot` 类型已定义（`bids: Vec<Level>` / `asks: Vec<Level>`，`Level = {price, volume}`），但 spider 从没推送过它。

腾讯行情 `qt.gtimg.cn` 的盘口字段（按 `~` 分隔，0-based）：
- **买一~买五**：字段 9~18，价格/量交替（9=bid1价, 10=bid1量, 11=bid2价, 12=bid2量, … 17=bid5价, 18=bid5量）。
- **卖一~卖五**：字段 19~28，同样价格/量交替（19=ask1价, 20=ask1量, … 27=ask5价, 28=ask5量）。

## 功能1: source 层解析盘口

### 修改1: 腾讯源加盘口解析
- 改什么：`src/source/tencent.rs` 的解析函数，从字段 9~28 解析盘口五档，构造 `QuoteSnapshot`。
- 为什么改：盘口五档是「盘口图」和「盘口深度热力图」的数据源，没有它这两个前端页面做不了。
- 预期结果：腾讯真实响应能解析出 5 档 bid + 5 档 ask，价格/量对应正确。

### 修改2: 新浪源加盘口解析（对齐三源）
- 改什么：`src/source/sina.rs` 解析新浪的盘口字段（新浪 `,` 分隔，字段位置与腾讯不同，需用真实样本确认）。
- 为什么改：failover 切到新浪时，盘口数据不能缺（三源一致性）。
- 预期结果：新浪真实响应解析出盘口五档，与腾讯结果字段一致。

### 影响文件
- `src/source/tencent.rs`
- `src/source/sina.rs`
- `src/source/mod.rs`（若需要共享盘口解析工具）

---

## 功能2: pipeline 推 QuoteSnapshot

### 修改1: pipeline 构造并推送 QuoteSnapshot
- 改什么：`src/pipeline.rs` 在 `run_cycle` 里，用 source 返回的盘口数据构造 `MarketMessage::QuoteSnapshot`，落库 + 推送。
- 为什么改：盘口要实时推给 webserver（盘口图需要实时盘口）。
- 预期结果：每个 cycle 推一条 `QuoteSnapshot`，bids/asks 各五档。

### 修改2: 盘口落库（可选，本期可只推不落）
- 改什么：决定盘口是否落 psql（`quote_snapshots` 表）。盘口是「实时快照」，历史盘口价值低，**倾向只推不落**（跟 `quotes` 最新快照一样，单行覆盖即可）。
- 为什么改：避免 psql 存大量盘口快照，盘口只需实时推送。
- 预期结果：明确「盘口只推不落」还是「落最新快照」，与 webserver 对齐。

### 影响文件
- `src/pipeline.rs`
- `src/db.rs`（若落库）

---

## 测试计划

- 单元测试：
  - tencent 盘口解析：真实 fixture 构造 `QuoteSnapshot`，5 档 bid/ask 价格量正确。
  - sina 盘口解析：真实 fixture，与腾讯字段对齐。
- 集成测试：
  - `tests/push_integration.rs`：mock webserver 收到 `quote_snapshot` 帧，bids/asks 正确。
  - `tests/three_source_consistency.rs`：腾讯/新浪盘口字段一致性抽样；东财当前无盘口字段时保持 `None`，不伪造数据。
- 回归测试：
  - 现有 60+ 单测 + 3 集成测试仍通过（Quote/Tick/Kline 推送不受影响）。
- 边界条件测试：
  - 盘口档数不足（停牌/集合竞价时只有 1 档或无档）→ 空 bids/asks 或少于 5 档是合法状态。
  - 盘口量为 0 的档位 → 保留（挂单量为 0 也反映盘口状态）。

## 验收标准

- [x] 腾讯/新浪真实 fixture 能解析出盘口五档，价格/量正确。
- [x] spider 每个 cycle 推 `QuoteSnapshot`，webserver 能收到盘口。
- [x] failover 时 Tencent/Sina 盘口数据不缺失；东财无盘口字段时不伪造数据。
- [x] 现有 Quote/Tick/Kline 推送不回归（测试全过）。

## 兼容性检查

- **是否影响现有行为**：否，Quote/Tick/Kline 推送不变，盘口是**新增**的 `QuoteSnapshot` 推送。
- **是否需要兼容旧接口/旧数据**：`market_protocol` 的 `QuoteSnapshot` 类型已存在，不改协议，只新增推送。
- **break userspace 风险**：低。新增推送对旧消费者（只处理 Quote/Tick/Kline）无影响；若落库，新增表或列不破坏现有表。
