# stock_a_spider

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

- **拉取**：`FallbackChain` 顺序尝试三源，只有 transport/parse 错误才切换，业务级
  空数据不切换。
- **落库**：先落库成功再推送；幂等 upsert，重连/重推/重启都不产生重复行。
- **推送**：按 `market_protocol` 帧约定推 `Quote` / `Tick` / `Kline` / `QuoteSnapshot`，盘口只推送不落库，使用有界非阻塞队列，断线指数退避重连。`send()` 成功仅代表入队，不代表下游 ACK；可靠 outbox/ACK/断点重放尚未实现。
- **调度**：交易时段（09:30–11:30、13:00–15:00，东八区）内按轮询周期拉取，非交易
  时段待机。

## 功能特性

| 能力 | 说明 |
|---|---|
| 三源 failover | 主源腾讯 → 备1 新浪 → 备2 东财单只兜底；每 cycle 记录实际使用源 + 健康计数 |
| 实时落库 | `ticks`（轮询样本序列）/ `quotes`（最新快照）/ `klines`（实时聚合），幂等键 |
| kline 聚合 | 按 `Period`（1m/5m/…/1d）从快照累计量差分聚合，重启从已落库 bar seed 无缝续接 |
| 协议推送 | `market_protocol` 的 `MarketMessage`（Quote/Tick/Kline/QuoteSnapshot），WS 断线自动重连，只发消息帧 |
| 交易时段调度 | 东八区交易时段轮询，节假日排除（`holidays` 配置），非交易时段待机 + 每日保留清理 |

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

## 数据源

| 优先级 | 源 | 格式 | 说明 |
|---|---|---|---|
| 主 | 腾讯 `qt.gtimg.cn` | GBK，`~` 分隔，批量 | md_monitor 已验证 |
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

> 需 psql 的集成测试（`tests/db_integration.rs`）默认 `#[ignore]`，运行时需
> `TEST_DATABASE_URL`（或 `DATABASE_URL`）指向可写数据库：
>
> ```bash
> TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider \
>   cargo test --test db_integration -- --ignored
> ```

## License

MIT
