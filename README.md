# stock_a_spider

当前版本：`v0.6.0`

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
- **落库**：先落库成功再推送；幂等 upsert，重连/重推/重启都不产生重复行。来源返回
  **非当日**（东八区自然日）的 quote 时整条跳过——不写 ticks/quotes/klines、不覆盖已收盘日线。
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
| `SPIDER_SOURCE_TIMEOUT_MS` | `source_timeout_ms` |
| `SPIDER_CYCLE_TIMEOUT_MS` | `cycle_timeout_ms` |
| `SPIDER_PUSH_QUEUE_CAPACITY` | `push.queue_capacity` |
| `SPIDER_PUSH_METRICS_BIND` | `push.metrics_bind` |

### 3. 运行

```bash
cargo run
```

启动后自动建表（`sqlx` 迁移）、upsert watchlist、恢复重启状态，然后进入交易时段
主循环。

## 部署（从 main）

> 生产在 leaf 的 `/home/jas/apps/stock_a_spider`（bundle 拷贝，不是 git clone）。
> 部署与重启由 ops 在**非交易时段**执行（A 股盘中 01:30–07:00 UTC 之外）。

### 前置

- v0.4.1 已合入 `main` 并由用户 push，GitHub CI（fmt / clippy / test / package / doc）全绿；
- 准备上一版二进制作为回滚物料（见"回滚"）。

### 构建

```bash
cargo build --release --locked            # 或使用 CI 的 musl 产物
sha256sum target/release/stock_a_spider   # 记录版本判据
```

### 拷贝到 leaf

目标目录 `/home/jas/apps/stock_a_spider/`，需要覆盖这些文件：

| 文件 | 说明 |
|---|---|
| `stock_a_spider` | 新二进制 |
| `deploy/start.sh` | 启动脚本（保持 755） |
| `deploy/docker-compose.yml` | **覆盖部署目录根目录的 `docker-compose.yml`** |
| `deploy/spider_watch.sh` | 运行时看护（保持 755，由 cron 调用） |
| `deploy/test_watchdog.sh` | 看护自测（保持 755，可选；CI 也会跑） |

`start.sh` 的 `docker compose up -d` 兜底读的是部署目录**根**下的 `docker-compose.yml`，
必须换成仓内 `deploy/docker-compose.yml` 的新版（含 `restart: unless-stopped`），
否则可能建出没有重启策略的容器。覆盖后用 `sha256sum` 与仓内文件对照。

### 停机

```bash
kill <spider_pid>            # SIGTERM；不要用 kill -9
docker stop stock_a_spider_pg
```

> `restart: unless-stopped` 对**手工 `docker stop`** 是粘性的：容器不会自己回来，
> 必须执行 `start.sh` 才恢复。

### 启动

```bash
./start.sh
```

`start.sh` 依次：确保 PG 容器在运行（必要时 `docker start` / `docker compose up -d`）→
等 `pg_isready` 就绪（最长约 120 秒）→ ready 后先 `pgrep -x stock_a_spider`，已在运行则
`exit 0`（幂等）→ 否则 `setsid nohup` 后台启动 spider，输出重定向到 `spider.log`。
脚本自带 `flock` 与 pid 守卫，可被 `spider_watch.sh` 反复调用。

### 失败语义

| 场景 | 行为 |
|---|---|
| PG 容器起不来 / 120 秒内未 ready | `start.sh` 退出 1，**不启动 spider**，原因打印到 stdout/stderr |
| spider 连不上库 | 进程自行退出；`spider_watch.sh` 每 2 分钟发现后执行 `start.sh` 拉起（看护只拉起、不 kill） |
| spider 已在运行 | pid 守卫会跳过，不会重复拉起；部署前不必强制停旧进程 |

### 验收命令

```bash
docker inspect -f '{{.State.Status}} {{.State.Health.Status}} {{.HostConfig.RestartPolicy.Name}}' stock_a_spider_pg
pgrep -af stock_a_spider
tail -20 /home/jas/apps/stock_a_spider/spider.log
docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider \
  -Atc "select count(*), to_timestamp(max(ts)/1000.0) from ticks;"
```

期望：容器 `running healthy unless-stopped`、spider 进程存在、日志无 `PoolTimedOut`。
**非交易时段 `ticks` 行数不会增长**，tick 增长要在下一个交易时段（01:30–07:00 UTC）
开盘后核验。

### 版本探测

**该二进制没有 `--version`**：它不解析命令行参数，带未知参数执行会**正常启动**。
不要用参数探测版本，统一用 `sha256sum` + `pgrep` 进程 + `ticks` 数据三项判据。

### 回滚

部署前保留上一版二进制为 `stock_a_spider.backup-<日期>`（`start.sh` 若被覆盖也一并备份）；
回滚即换回旧二进制并执行 `./start.sh`。

## 运行时看护（spider_watch）

`deploy/spider_watch.sh` 由 cron 每 2 分钟调用一次，发现异常时执行 `./start.sh` 拉起服务。
**它只拉起、绝不 kill 任何进程**；`start.sh` 自带 `flock` 与 pid 守卫，重复调用不会起第二个进程。

### 判据

| 判据 | 说明 |
|---|---|
| 进程 | `pgrep -x stock_a_spider` |
| PostgreSQL | 容器 `stock_a_spider_pg` 为 running 且 `pg_isready` 成功 |
| 数据新鲜度 | 仅在东八区交易时段且开盘 300s 宽限后检查：`now - max(ticks.ts) ≤ 180s`；午休、收盘、周末、`holidays` 中的日期不检查 |

### 动作与告警

- 任一判据不健康 → 执行 `timeout 150 ./start.sh`（幂等）。
- 连续 3 次不健康（约 6 分钟）发一条飞书；之后每 1800s 重复；恢复后发一条恢复通知。
- webhook 取 `LARK_WEBHOOK`（读取 `~/.config/alerts/env`）；未配置时只记日志、保留状态待下轮重试。
- 状态写在部署目录 `./.spider_watch_state`（`failures / alerted / last_alert_epoch`，原子写），
  `./.watchdog.lock` 防止 cron 重叠。

### 参数（环境变量）

| 变量 | 默认 | 说明 |
|---|---|---|
| `WATCH_STALE_SECS` | 180 | 交易时段允许的无写入秒数 |
| `WATCH_FAILURE_THRESHOLD` | 3 | 连续不健康次数才告警 |
| `WATCH_ALERT_COOLDOWN_SECS` | 1800 | 重复告警间隔 |
| `WATCH_GRACE_SECS` | 300 | 开盘后宽限 |
| `WATCH_START_SCRIPT` | `./start.sh` | 拉起脚本 |
| `WATCH_STATE_FILE` | `./.spider_watch_state` | 状态文件 |
| `WATCH_PROCESS` | `stock_a_spider` | `pgrep -x` 目标 |
| `WATCH_PG_CONTAINER` | `stock_a_spider_pg` | 容器名 |
| `WATCH_DB` | `stock_a_spider` | 库名 |

### 安装 cron 与演练

```bash
# leaf crontab（唯一事实源），cwd 由脚本自行 cd 到部署目录
*/2 * * * * /home/jas/apps/stock_a_spider/spider_watch.sh >> /home/jas/apps/stock_a_spider/watchdog.log 2>&1
```

- `./spider_watch.sh --test-alert`：发一条飞书测试消息；`LARK_WEBHOOK` 为空时只打印错误并退出 0。
- `bash deploy/test_watchdog.sh`：纯函数自测（CI 也会跑），输出 `PASS`。
- 演练：`kill <spider_pid>` → ≤4 分钟应自动拉起；`docker stop stock_a_spider_pg` →
  ≤4 分钟容器恢复且 spider pid 不变（不重复拉起）。

> 已知限制：`holidays = []` 时无法区分节假日与真故障，节假日盘中会持续报"无新鲜数据"
> 并按冷却告警。维护 `config.toml` 的 `holidays` 即可消除。

## 配置

`config.toml` 关键字段（完整样例见 `config.toml.example`）：

| 字段 | 默认 | 说明 |
|---|---|---|
| `watchlist` | 空 | 监控标的列表 `[{ market = "A", code = "560010" }]` |
| `poll_interval_secs` | 1 | 交易时段轮询间隔 |
| `source_timeout_ms` | 800 | 单个行情源的尝试预算（毫秒），超时切下一源 |
| `cycle_timeout_ms` | 4000 | 单轮 cycle 总预算（毫秒），必须 ≥ 3 × `source_timeout_ms` |
| `periods` | `["1m","5m","1d"]` | kline 聚合周期 |
| `holidays` | 空 | A 股节假日（东八区日期），M4 可替换为真实交易日历 |
| `keep_ticks_days` / `keep_klines_days` | 30 / 365 | 保留策略窗口 |
| `[psql].dsn` | `postgres://postgres:postgres@localhost:5432/stock_a_spider` | psql 连接串 |
| `[push].ws_url` | `ws://127.0.0.1:8080/ws` | webserver WS 地址 |
| `[push].queue_capacity` | `1024` | 有界内存队列容量；实际容量至少为 1 |
| `[push].metrics_bind` | 空（不监听） | 可选 metrics 地址，建议 `127.0.0.1:9090` |

### 超时与降级

- **源级预算**：每个源最多 `source_timeout_ms`（默认 800ms）；超时按 `Transport` 错误
  记录到源健康计数并继续下一源，不会被整轮取消。
- **cycle 预算**：`cycle_timeout_ms`（默认 4000ms）覆盖"三源依次尝试 + 200 只落库"；
  必须 ≥ 3 × 源预算，启动时校验，不满足直接拒绝启动。
- **降级顺序**：腾讯 → 新浪 → 东财。腾讯/新浪批量实测 0.16–0.24s，800ms 有 3–4 倍余量。
- **东财限制**：批量是 200 只串行单请求（F8），800ms 内跑不完，实际只能快速失败，
  不能当作可用的第三源；是否并发化留到 M3 评估（不单独立项）。
- **陈旧行情**：quote 与当前不在同一东八区自然日时整条跳过并计入 `stale`；连续
  600 个 cycle 全 stale（约 10 分钟）打一条 warn，恢复时打一条 info。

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
├── frame.rs           # A 股在线统一帧编解码（43B 信封 + protobuf，schema=1）
├── shm.rs             # 本地 SHM ring v1（/dev/shm/trade-cn 读写）
├── symbol_table.rs    # trade-cn-symbols.json v1（interned u16 符号表）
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
python3 -m unittest discover -s tests/python -p 'test_*.py' -v
```

> 需 PostgreSQL 的集成测试（`tests/db_integration.rs` 与 `tests/pipeline_integration.rs`）默认 `#[ignore]`，运行时必须通过 `TEST_DATABASE_URL` 指向可丢弃的测试数据库；不会回退到 `DATABASE_URL` 或生产默认 DSN：
>
> ```bash
> TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider_test \
>   cargo test --locked --test db_integration -- --ignored
> TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider_test \
>   cargo test --locked --test pipeline_integration -- --ignored
> ```

## v0.6.0 说明

- 新增 A 股在线统一帧库（`frame.rs`：Quote 6 / Tick 7 / Bar 8，43B 大端信封 +
  protobuf，schema=1，CRC32C）、本地 SHM ring v1 读写（`shm.rs`，`/dev/shm/trade-cn/`）
  与符号表（`symbol_table.rs`：`trade-cn-symbols.json`，append-only，未命中
  `symbol_id=0` fallback 不丢帧）。
- 新增仅标准库的 Python 只读客户端 `python/trade_cn_shm.py`（`--selftest/--dump/--tail`）；
  Rust/Python 共用固定测试向量 `tests/fixtures/trade_cn_vectors.json`。
- 用法与消费者接法见 `docs/a-online-client.md`，wire 契约与实现确认见
  `docs/a-online-frame-contract.md`。本版仅交付 library + client，不改运行路径
  （fetcher 接入与录制在 M6/M7）。

## v0.5.0 说明

- 新增 `deploy/spider_watch.sh`：进程 / PG / ticks 新鲜度看护，异常时执行 `start.sh`，
  飞书限频告警与恢复通知，`--test-alert` 可验证通道。
- `deploy/start.sh` 加 `flock` 与 pid 守卫，重复调用不会起第二个 spider。
- 看护判据与参数见「运行时看护（spider_watch）」。

## v0.4.2 说明

- **源级超时（B14）**：每个源 800ms 预算，超时按 `Transport` 错误切下一源；cycle 预算
  4000ms 且启动校验 ≥ 3 × 源预算。
- **节假日陈旧行情防护**：非当日（东八区）quote 整条跳过，不写 ticks/quotes/klines，
  不再用 0 量 bar 覆盖已收盘日线。
- 东财批量仍是串行单请求，只保证超时后快速失败（F8 后续）。

## v0.4.1 说明

部署修复：`deploy/start.sh` 会自己确保 PostgreSQL 容器在运行并等待就绪（最长 120 秒），
未就绪则**不启动 spider** 并以非零退出。起因是 2026-09-21 leaf 重启后容器没有自启，
spider 以 `PoolTimedOut` 静默退出，连续 4 个交易日无 tick。

- `deploy/docker-compose.yml` 的 postgres 服务固定 `restart: unless-stopped`；
- `deploy/start.sh` 以可执行模式（100755）入库，不再需要部署时手工 `chmod`；
- `Cargo.lock` 同步到 0.4.1，standalone `cargo package --locked` 通过。

`src/symbol.rs` 是 **v0.4.0** 引入的，不在本版变更范围内。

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
