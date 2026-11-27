# stock_a_spider

当前版本：`v0.4.1`

[![CI](https://github.com/Ye-Yu-Mo/stock_a_spider/actions/workflows/ci.yml/badge.svg)](https://github.com/Ye-Yu-Mo/stock_a_spider/actions/workflows/ci.yml)

A 股实时行情 spider：从公共行情源拉取实时行情，落库 PostgreSQL，并按
[`market_protocol`](https://github.com/Ye-Yu-Mo/market_protocol) 协议推送到 webserver。

三源 failover（腾讯 → 新浪 → 东财）保证行情管道第一环不因单一公共源限流、改版或
下线而断供。

## 数据流

```text
腾讯 qt.gtimg.cn ─┐
新浪 hq.sinajs.cn ─┼─→ stock_a_spider ──→ psql（ticks / quotes / klines）
东财 push2        ─┘            └───────→ webserver（market_protocol WS）
```

- **拉取**：`FallbackChain` 按顺序尝试三源；非空请求只有完整且按请求顺序的结果才算成功。`SourceError`、空/部分结果和无匹配结果会切换到下一源；空请求直接返回空数据。停牌记录只要存在对应标的仍算成功，空值按源规则归零。
- **落库**：先落库成功再推送；幂等 upsert，重连/重推/重启都不产生重复行。
- **推送**：按 `market_protocol` 帧约定推 `Quote` / `Tick` / `Kline` / `QuoteSnapshot`，盘口只推送不落库，使用有界非阻塞队列，断线指数退避重连。帧为 protobuf 二进制（`TransportFrame`），WS 使用 binary frame 而非 JSON text frame。本项目明确采用 **best-effort**：`enqueued` 只代表进入内存队列，`sent` 只代表 writer 成功写入 socket，不代表下游 ACK；队列满或 writer 停止计入 `dropped`，已入队消息写 socket 失败计入 `failed`，连接建立和读取错误单独计数。可靠 outbox/ACK/断点重放尚未实现。
- **调度**：交易时段（09:30–11:30、13:00–15:00，东八区）内按轮询周期拉取，非交易
  时段待机。

## 功能特性

| 能力 | 说明 |
|---|---|
| 三源 failover | 主源腾讯 → 备1 新浪 → 备2 东财单只兜底；非空请求只接受完整、按请求顺序的结果；每 cycle 记录实际使用源 + 健康计数 |
| 实时落库 | `ticks`（轮询样本序列）/ `quotes`（最新快照）/ `klines`（实时聚合），幂等键；单标的一轮写入使用数据库事务 |
| kline 聚合 | 按 `Period`（1m/5m/…/1d）从快照累计量差分聚合，重启从已落库 bar seed 无缝续接 |
| 协议推送 | `market_protocol` 的 `TransportFrame`/`MarketEnvelope`（Quote/Tick/Kline/QuoteSnapshot），protobuf 二进制帧，WS 断线自动重连，只发消息帧 |
| WS 可观测性 | 有界 best-effort 队列，暴露入队、发送、丢弃、失败、连接状态和队列深度；可选 `/metrics` |
| 交易时段调度 | 东八区交易时段轮询，节假日排除（`holidays` 配置），非交易时段待机 + 每日收盘 finalize/retention；失败任务可重试 |

## 快速开始

### 1. 启动 PostgreSQL

```bash
docker compose -f deploy/docker-compose.yml up -d
```

固定 `postgres:16-alpine`，首次运行自动建库 `stock_a_spider`。

### 2. 配置

```bash
cp config.toml.example config.toml
```

编辑 `config.toml`，至少填 `watchlist` 与 `psql.dsn`。敏感项可用环境变量覆盖：

| 环境变量 | 覆盖字段 |
|---|---|
| `SPIDER_CONFIG` | 配置文件路径（默认 `config.toml`） |
| `SPIDER_PSQL_DSN` | `psql.dsn` |
| `SPIDER_WS_URL` | `push.ws_url` |
| `SPIDER_POLL_INTERVAL_SECS` | `poll_interval_secs` |
| `SPIDER_PUSH_QUEUE_CAPACITY` | `push.queue_capacity` |
| `SPIDER_PUSH_METRICS_BIND` | `push.metrics_bind` |

### 3. 运行

```bash
cargo run
```

启动后自动建表（`sqlx` 迁移）、upsert watchlist、恢复重启状态，然后进入交易时段
主循环。

## 配置

`config.toml` 关键字段（完整样例见 `config.toml.example`）：

| 字段 | 默认 | 说明 |
|---|---|---|
| `watchlist` | 空 | 监控标的列表 `[{ market = "A", code = "560010" }]` |
| `poll_interval_secs` | 1 | 交易时段轮询间隔 |
| `periods` | `["1m","5m","1d"]` | kline 聚合周期 |
| `holidays` | 空 | A 股节假日（东八区日期），M4 可替换为真实交易日历 |
| `keep_ticks_days` / `keep_klines_days` | 30 / 365 | 保留策略窗口 |
| `[psql].dsn` | `postgres://postgres:postgres@localhost:5432/stock_a_spider` | psql 连接串 |
| `[push].ws_url` | `ws://127.0.0.1:8080/ws` | webserver WS 地址 |
| `[push].queue_capacity` | `1024` | 有界内存队列容量；实际容量至少为 1 |
| `[push].metrics_bind` | 空（不监听） | 可选 metrics 地址，建议 `127.0.0.1:9090` |

### WS metrics

配置 `[push].metrics_bind` 后，spider 提供 `GET /metrics` Prometheus-compatible endpoint；默认不监听端口。当前只暴露 WS 推送指标：

| 指标 | 类型 | 语义 |
|---|---|---|
| `spider_push_enqueued_total` | counter | 成功进入有界内存队列的消息数 |
| `spider_push_sent_total` | counter | writer 成功写入 socket 的消息数，不代表 ACK |
| `spider_push_dropped_total` | counter | 队列满或 writer 停止而未入队的消息数 |
| `spider_push_failed_total` | counter | 已入队消息 socket 写失败数 |
| `spider_push_connect_failures_total` | counter | WebSocket 建连失败数 |
| `spider_push_read_failures_total` | counter | WebSocket 读取错误或对端关闭数 |
| `spider_push_reconnects_total` | counter | 成功连接次数，包含首次连接 |
| `spider_push_queue_capacity` / `spider_push_queue_depth` | gauge | 队列容量与当前采样深度 |
| `spider_push_connected` | gauge | 当前连接状态，1 为已连接，0 为未连接 |

建议告警：`dropped_total` 或 `failed_total` 在 5 分钟内增长、`connected == 0` 持续 2 分钟、队列深度/容量持续超过 80%。这些指标是非事务性采样，且不提供下游 ACK。

## 数据源

| 优先级 | 源 | 格式 | 说明 |
|---|---|---|---|
| 主 | 腾讯 `qt.gtimg.cn` | GBK，`~` 分隔，批量 | 由 `tests/fixtures/` 与 source 测试固化 |
| 备 1 | 新浪 `hq.sinajs.cn` | GBK，`,` 分隔，批量 | 需 `Referer` |
| 备 2 | 东财 `push2.eastmoney.com` | JSON，单只 | 仅兜底 |

GBK 解码、字段分隔解析均以真实样本 fixture 固化（`tests/fixtures/`），腾讯/新浪对同一
标的的 OHLC/amount/盘口解析一致性由 `tests/three_source_consistency.rs` 锁定；东财不提供
盘口字段时不伪造 `QuoteSnapshot`。

## 项目结构

```text
src/
├── source/            # 行情源抽象 + 三源实现 + fallback 链
│   ├── mod.rs         #   QuoteSource trait / SourceError / 共享解析工具
│   ├── tencent.rs     #   腾讯主源
│   ├── sina.rs        #   新浪备源
│   ├── eastmoney.rs   #   东财兜底源
│   └── fallback.rs    #   顺序 failover 链 + 源健康观测
├── config.rs          # config.toml + 环境变量
├── db.rs              # psql 迁移 / 幂等写入 / 保留策略
├── kline.rs           # kline 聚合器
├── push.rs            # market_protocol WS 推送
├── metrics.rs         # 可选 Prometheus-compatible 推送指标
├── pipeline.rs        # 拉取 → 落库 → 聚合 → 推送 主管道
├── scheduler.rs       # 交易时段调度
└── main.rs            # 二进制入口
```

## 开发

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

> 需 PostgreSQL 的集成测试（`tests/db_integration.rs` 与 `tests/pipeline_integration.rs`）默认 `#[ignore]`，运行时必须通过 `TEST_DATABASE_URL` 指向可丢弃的测试数据库；不会回退到 `DATABASE_URL` 或生产默认 DSN：
>
> ```bash
> TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider_test \
>   cargo test --locked --test db_integration -- --ignored
> TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider_test \
>   cargo test --locked --test pipeline_integration -- --ignored
> ```

## v0.4.1 说明

部署修复：`deploy/start.sh` 会自己确保 Postgres 容器在跑并等待就绪（最长 120 秒），
未就绪则拒绝启动 spider。起因是 11 月连续 4 个交易日因为容器没起来而静默丢数据。
另补 `src/symbol.rs`。

## v0.4.0 说明

**破坏性变更**：WS 推送从 JSON text frame 改为 `market_protocol` 0.3 的 protobuf binary
frame（`TransportFrame`）。消费方必须同步升级，无法与旧 JSON 消费者共存；本次切换必须
与 webserver 锁步部署。

- 依赖 `market_protocol` 0.1 → 0.3，新增 `prost`。
- 新增 `src/symbol.rs`：收敛 `Symbol` 构造与市场/周期字符串映射（原散在 `db.rs`）。
- 配置的 `watchlist`/`periods` 改用本地类型，启动时映射为协议类型，解除配置文件与
  wire 格式的耦合。
- 三源解析、落库、kline 聚合与管道适配 proto3 `optional` 的 `Option<T>` 字段。

## v0.3.0 说明

- Pipeline 将单标的一轮 `tick`、`quote` 和 Kline 写入放在同一数据库事务中，提交成功后才推进内存状态。
- 交易时段增加 orchestration 回归测试，覆盖午休、下午开盘、收盘任务和失败重试。
- WS 明确采用 best-effort 交付：队列满载、socket 写失败或进程重启可能造成消息丢失；当前不提供 ACK、outbox 或断点重放。
- 行情源批量结果必须完整且按请求顺序返回；空、部分、重复或错配结果会触发错误处理或 fallback。

## License

MIT
