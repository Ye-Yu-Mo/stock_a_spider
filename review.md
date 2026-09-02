# stock_a_spider Review

- Review date: 2026-09-02
- Scope: 当前 `stock_a_spider` 实现、`TODO-M1.md` 盘口五档需求、行情源解析、pipeline、WS 推送、PostgreSQL 持久化与测试。
- Review mode: 只读审查与本地测试；未连接真实下单链路，未修改业务代码。

## 结论

**暂不通过生产级最终验收。**

盘口五档功能的主体实现已经完成，代码级测试通过；但发现一个会导致下午 K 线丢失的阻断级调度问题，另外数据库集成测试的测试隔离仍不合格。

当前准确状态：

- 盘口解析和协议推送：代码主体完成
- 单元测试、fixture、mock WS：通过
- PostgreSQL 业务逻辑：在隔离数据库中通过
- PostgreSQL 集成测试套件：存在共享数据污染问题
- 生产级验收：未通过

## 已执行检查

```text
cargo fmt --manifest-path stock_a_spider/Cargo.toml --all -- --check
cargo clippy --manifest-path stock_a_spider/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path stock_a_spider/Cargo.toml --locked
git -C stock_a_spider diff --check
```

结果：

- fmt：通过
- clippy：通过
- 单元测试：61 个通过
- 推送集成测试：2 个通过
- QuoteSnapshot 专项测试：7 个通过
- 三源一致性测试：2 个通过
- diff 格式检查：通过

## PostgreSQL 验收

本机已有 Homebrew PostgreSQL 14 在 `127.0.0.1:5432` 监听。没有启动 Docker，避免与现有 5432 端口冲突。

使用本机 `jasxu` 用户创建并验证了两个隔离测试库：

- `stock_a_spider_migration_test`
- `stock_a_spider_retention_test`

分别运行：

```text
migration_is_idempotent_and_writes_are_idempotent ... ok
retention_deletes_only_old_rows ... ok
```

两项业务测试在独立数据库中均通过。

但是，两个测试直接共用同一数据库运行时，`retention_deletes_only_old_rows` 会失败：

```text
assertion failed
left: 2
right: 1
```

原因是迁移/幂等测试留下了同一标的的 Tick 数据，后续 retention 测试没有清理数据。测试需要使用独立 schema/数据库、事务回滚、测试前清理，或唯一测试数据。

临时测试数据库目前保留，未执行删除。

## 主要问题

### P0：午休误执行收盘 finalize，导致下午 K 线被忽略

位置：

- `src/scheduler.rs:20-28`
- `src/main.rs:54-113`
- `src/kline.rs:155-158`

默认交易时段为：

```text
09:30–11:30
13:00–15:00
```

`in_trading_hours()` 会正确地把 11:30–13:00 判定为非交易时段，但 `main.rs` 对所有非交易时段都执行 `pipeline.finalize_day()`。

因此每天 11:30 午休时会：

1. 提前 finalize 当天 K 线
2. 将当天加入 `closed_days`
3. 下午 13:00 之后 `KlineAggregator::feed()` 直接返回空结果
4. 15:00 收盘时因为 `last_retention_day` 已设置，不再 finalize

后果：

- 下午 Tick/Quote 可能继续写入
- 下午 1m/5m/1d K 线不再更新
- 日线可能只包含上午数据
- Tick/Quote 与 Kline 事实分裂

修复方向：

- 午休只等待，不执行 finalize
- 只有 `now >= afternoon_close` 时才执行收盘 finalize
- 增加 11:30、13:00、15:00 的调度回归测试

### P1：finalize 或 retention 失败后仍标记当天已完成

位置：`src/main.rs:84-113`

当前无论 finalize/retention 成功或失败，最后都会设置 `last_retention_day`。如果数据库临时故障，当天最终 K 线或清理任务失败后不会重试。

修复方向：

- 分别记录 finalize 和 retention 的完成状态
- 只有对应操作成功后才更新完成标记
- 为失败重试增加测试

### P1：内存 serial/volume 状态早于数据库提交

位置：`src/pipeline.rs:160-177`

当前先更新 `VolumeTracker` 和 `SerialCounter`，再执行数据库写入。如果数据库写入失败，内存基线已经前进，后续可能出现：

- serial 跳号
- 增量成交量被吞
- Tick/Quote/Kline 半写

修复方向：

- 先计算临时状态
- 数据库写入成功后再提交内存状态
- 或将单标的写入放进同一事务并设计可重放批次

### P1：WS 推送没有可靠投递语义

位置：`src/push.rs:41-63`、`src/push.rs:120-125`

当前使用无界 channel，webserver 长期离线会无限堆积；发送失败时丢弃当前消息，没有 ACK、outbox 或断点重放。

另外，`PushClient::send()` 成功只代表进入内存队列，不代表已经通过 WebSocket 发出，因此 pipeline 的 `pushed` 统计不能等同于下游已收到。

当前可作为基础版本，但不能宣称行情无缺口。

## 盘口功能检查

### 腾讯

`src/source/tencent.rs:161-255`

- 字段 9–18 解析买一至买五
- 字段 19–28 解析卖一至卖五
- 数量从手转换为股
- 零数量保留
- 缺档位允许
- 非法盘口数字返回解析错误
- Quote 与 QuoteSnapshot 使用相同时间戳

结论：通过。

### 新浪

`src/source/sina.rs:145-242`

- 支持真实 GBK fixture
- 支持标准和扩展字段布局
- 数量按股处理
- 请求带 Referer

结论：当前 fixture 通过。扩展布局使用字段特征判断，接口改版时仍有错位风险，建议补充更多真实布局样本。

### 东财

东财当前没有盘口字段，`QuoteData.snapshot` 保持 `None`，不伪造盘口。这与本阶段设计一致。

当腾讯和新浪都失败、切换到东财时，下游只能收到 Quote/Tick/Kline，不能收到 QuoteSnapshot。该能力降级必须由下游明确处理。

## 测试覆盖缺口

`tests/push_integration.rs` 手工调用 `PushClient::send(QuoteSnapshot)`，证明了 PushClient 能发送盘口消息，但没有完整覆盖：

```text
source → FallbackChain → Pipeline::run_cycle
      → QuoteData.snapshot → PushClient → WebSocket
```

建议补充真实 pipeline 集成测试：

1. mock source 返回 `QuoteData { snapshot: Some(...) }`
2. 执行 `Pipeline::run_cycle()`
3. mock WS 接收 `quote_snapshot`
4. 校验 bids/asks 和消息顺序

此外，当前 `market_webserver` 仍是骨架，现有测试不是实际 webserver 端到端测试。

## 验收清单

| 项目 | 结果 |
|---|---|
| 腾讯五档解析 | 通过 |
| 新浪五档解析 | 通过 |
| 盘口单位统一 | 通过 |
| 五档边界与零数量 | 通过 |
| QuoteSnapshot 序列化 | 通过 |
| PushClient mock WS | 通过 |
| 腾讯/新浪盘口一致性 | 通过 |
| 三源 OHLC/成交量一致性 | 通过 |
| fmt | 通过 |
| clippy | 通过 |
| PostgreSQL migration/幂等业务逻辑 | 隔离库通过 |
| PostgreSQL retention 业务逻辑 | 隔离库通过 |
| PostgreSQL 测试套件隔离 | 不通过 |
| Pipeline 真实 QuoteSnapshot 集成测试 | 缺失 |
| 午休/下午 K 线连续性 | 不通过，存在 P0 |
| finalize 失败重试 | 不通过 |
| 数据库失败后的内存状态一致性 | 有风险 |

## 建议修复顺序

1. 修复午休误 finalize，补充调度回归测试。
2. 修复 finalize/retention 成功标记和失败重试。
3. 修复数据库写入与 serial/volume 内存状态的一致性。
4. 修复 PostgreSQL 集成测试隔离。
5. 增加 Pipeline 到 QuoteSnapshot 的真实集成测试。
6. 再评估 WS outbox、ACK 和断点重放。

在第 1 项完成前，不建议将当前版本标记为生产验收通过。

## 修复后状态（2026-09-02）

本次已完成以下修复：

- P0 午休误 finalize：已修复。新增 `scheduler::end_of_day_due()`，只有交易日到达下午收盘后才执行收盘任务；午休仅待机。
- finalize/retention 成功标记：已拆分为独立状态，只有对应操作成功才标记完成；失败会按轮询间隔重试。
- Pipeline 内存状态：serial、volume 和 KlineAggregator 改为候选计算，所有数据库写入成功后才提交；失败重试不会推进内存状态。
- WS 无限队列：已改为有界 `try_send` 队列，队列满会丢弃新消息并递增 dropped 计数。
- WS 统计：`sent` 只代表 writer 成功写入 WebSocket；`CycleStats.pushed`/`push_failed` 保留兼容，但语义是入队成功/失败，不代表下游 ACK。
- PostgreSQL 测试污染：使用独立测试标的、定向清理和测试锁，retention 断言限定自身数据。
- Pipeline 快照集成测试：新增 `tests/pipeline_integration.rs`，覆盖 mock source → fallback → Pipeline → mock WS 的完整链路（默认需要 PostgreSQL，因此 `#[ignore]`）。

仍未实现、不能宣称已解决的能力：

- WS ACK、持久化 outbox、断点重放。
- PostgreSQL 集成测试需要显式提供 `TEST_DATABASE_URL` 才能执行；普通 `cargo test` 仍按约定跳过 ignored 测试。
- 东财没有可靠盘口字段，切换到东财时只提供 Quote/Tick/Kline，不伪造 QuoteSnapshot。

普通测试、clippy、包级 fmt 和文档构建已通过；完整 PostgreSQL 验证需在隔离测试数据库上执行。
