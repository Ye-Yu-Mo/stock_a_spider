# stock_a_spider

> **last_verified: 2027-01-02（代码基线 `1554e91e`（M27 merge；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` 状态；本块 main 侧按 M27 收口口径同步）**
>
> - **计划/状态真源**：`PLAN.md` v0.29 —— M1–M8、M11–M13 已验收/提交；M10 planned（`klines` TW 1m P2 只读规划 v4）；M12 = R-CON-01 权益契约；M13 = G18 SUPERSEDED 标注；M14 = docs-only 文档真源盘点（第一轮）；M15 = docs 真源收口；M16–M20 = 代码自审 P0/P1 修复（TDD；已提交/合并）；M21 = 文档基准 HEAD-agnostic 小修；M22 = 权益新表 schema 命名校正（docs-only）；M23 = 代码基线校正（docs-only）；M24 = P2 批次 1（finalized 裁剪/seed 同日校验/WaitUntil 分段待机；代码 merge 65f72f43）；M25 = 文档基线收口（docs-only）；M26 = 重启跨分钟/跨日边界旧 bar 补发 `finalized=true` + `valid_price`/`cn_day_start` helper 抽取（TDD；P2；已验收/已提交/已合并 `f3df3024`；lane commit `9b41da61` + TODO docs `970dd28d`）；M27 = 紧急 CI 红修复——`pipeline_integration` stale_quote 测试对齐 M26 §3.2 契约（最小测试适配；Q-stock_a_spider-001=A；测试-only；已验收/已提交/已合并 `1554e91e`；lane commit `b9e1d026`）。里程碑状态以 `mpt-workflow status` / PLAN/TODO 为准；下方章节为部署/配置/历史说明。
> - **权益 DDL/契约（权威）**：`market_data/docs/equity-env-schema-20261230.md` §2（方案 A 新表 `public.equity_daily_env`（database `stock_a_spider` / schema `public`；OP-B `op-mybx7hkf-7b8b27` 2026-12-31 已建空表））与 `market_data/docs/equity-read-interface-20261230.md`；旧表 `public.equity_daily`（database `stock_a_spider`）冻结只读、不 ALTER。
> - **SUPERSEDED 历史草案（禁止执行）**：`docs/equity-daily-env-schema.md`、`docs/sql/0003_equity_daily_env.sql`、`docs/sql/0003_equity_daily_env_rollback.sql`（G18，2026-12-31；仅历史/口径参考；SQL 含 fail-closed `RAISE EXCEPTION` 安全门，误执行即中止；不进 `migrations/`）。
> - **文档索引与真源表**：`docs/index.md`（M15：主题 → 权威文档 → last_verified → owner + 文档规则）；真源盘点 `docs/truth-inventory-20261231.md`（第一轮：file → last_verified → 状态 → 权威指针）；关键文档 `docs/a-online-frame-contract.md`（Track C 统一帧 schema=1 契约）、`docs/a-online-client.md`、`docs/a-online-recording.md`、`docs/klines-tw-1m-index.md`（M10 只读规划 v4；**生产状态待 ops 只读确认**）。文档入口 = `docs/index.md` + 本块 + `PLAN.md`。
> - **未在本仓验证**：所有线上/生产事实（进程、cron、PG 行数、索引/DDL 是否已执行、retention 水位等）本轮未 ssh、未走 ops → 一律「待 ops 只读确认」。

当前版本：`v0.7.0`

[![CI](https://github.com/Ye-Yu-Mo/stock_a_spider/actions/workflows/ci.yml/badge.svg)](https://github.com/Ye-Yu-Mo/stock_a_spider/actions/workflows/ci.yml)

A 股实时行情 spider：从公共行情源拉取实时行情，发布统一帧（43B 信封 + protobuf）到本地
SHM 供下游低延迟消费，并在同进程单写 PostgreSQL 7 天热库。

三源 failover（腾讯 → 新浪 → 东财）保证行情管道第一环不因单一公共源限流、改版或
下线而断供。

## 数据流

```text
腾讯 qt.gtimg.cn ─┐
新浪 hq.sinajs.cn ─┼─→ stock_a_spider ──→ /dev/shm/trade-cn/*.shm（统一帧 Quote/Tick/Bar）
东财 push2        ─┘            └───────→ psql（ticks / quotes / klines，7 天热库）
```

- **拉取**：`FallbackChain` 按顺序尝试三源；非空请求只有完整且按请求顺序的结果才算成功。`SourceError`、空/部分结果和无匹配结果会切换到下一源；空请求直接返回空数据。停牌记录只要存在对应标的仍算成功，空值按源规则归零。
- **发布（SHM）**：每 cycle 每标的按统一帧契约（`docs/a-online-frame-contract.md`）**先发布 SHM 帧**再写 PG：
  Quote(6) 含五档盘口与内外盘、Tick(7) 含增量与 serial、Bar(8) 含 1m/5m/1d 与 finalized 标志；
  `trade-cn-symbols.json` interned u16 符号表 append-only（未命中 `symbol_id=0` + canonical fallback 不丢帧）。
  SHM 写失败/超长帧 fail-open（只计数不阻塞）；`[shm].enabled=false` 可作软件级回滚开关。
- **落库**：同进程单写 PG（`ticks` / `quotes` / `klines`，schema 不变）；幂等 upsert，重启不产生重复行。
  PG 失败记 `db_failed` 并继续其它标的/下一 cycle（不丢弃已发布帧、不补造缺行）。来源返回
  **非当日**（东八区自然日）的 quote 时整条跳过——不发帧、不写 ticks/quotes/klines、不覆盖已收盘日线。
- **保留**：内部 retention 默认停用（`legacy_retention_enabled = false`）；PG 7 天热库清理唯一归
  `market_data` `pg_retention`；旧 `keep_ticks_days`/`keep_klines_days` 仅兼容解析并告警。
- **调度**：交易时段（09:30–11:30、13:00–15:00，东八区）内按轮询周期拉取，非交易
  时段待机。

## 功能特性

| 能力 | 说明 |
|---|---|
| 三源 failover | 主源腾讯 → 备1 新浪 → 备2 东财单只兜底；非空请求只接受完整、按请求顺序的结果；每 cycle 记录实际使用源 + 健康计数 |
| 实时落库 | `ticks`（轮询样本序列）/ `quotes`（最新快照）/ `klines`（实时聚合），幂等键；单标的一轮写入使用数据库事务 |
| kline 聚合 | 按 `Period`（1m/5m/…/1d）从快照累计量差分聚合，重启从已落库 bar seed 无缝续接 |
| SHM 统一帧发布 | Quote(6)/Tick(7)/Bar(8) 43B 信封 + protobuf，`/dev/shm/trade-cn/trade-cn-{quote,tick,bar}.shm`；seq/serial/finalized/fallback 按契约；`symbols_sha` 写入 header |
| 配置热更新 | 按 mtime 重读 `config.toml`；安全参数（`poll_interval_secs`/`cycle_timeout_ms`/`holidays`/`shm.enabled`/`legacy_retention_enabled`/`metrics_path`）下轮生效，结构性参数保留旧值；非法整体保留旧值 |
| 交易时段调度 | 东八区交易时段轮询，节假日排除（`holidays` 配置），非交易时段待机 + 每日收盘 finalize；失败任务可重试 |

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
| `SPIDER_POLL_INTERVAL_SECS` | `poll_interval_secs` |
| `SPIDER_SOURCE_TIMEOUT_MS` | `source_timeout_ms` |
| `SPIDER_CYCLE_TIMEOUT_MS` | `cycle_timeout_ms` |
| `SPIDER_SHM_ENABLED` | `shm.enabled` |
| `SPIDER_SHM_ROOT` | `shm.root` |
| `SPIDER_SHM_SLOT_COUNT` | `shm.slot_count` |
| `SPIDER_SHM_SLOT_SIZE` | `shm.slot_size` |
| `SPIDER_METRICS_PATH` | `metrics_path`（空串禁用指标文件写） |

旧 WS 推送环境变量（`SPIDER_WS_URL` / `SPIDER_PUSH_QUEUE_CAPACITY` / `SPIDER_PUSH_METRICS_BIND`）
已不再解析（即使值非法也不影响启动）；旧配置中的 `[push]` 节被 serde 忽略，旧配置可直接加载。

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
| `legacy_retention_enabled` | `false` | 兼容旧行为的内部 retention 开关；默认停用，7 天清理归 `market_data` `pg_retention` |
| `keep_ticks_days` / `keep_klines_days` | 30 / 365 | 已弃用（仅 `legacy_retention_enabled=true` 时生效） |
| `[psql].dsn` | `postgres://postgres:postgres@localhost:5432/stock_a_spider` | psql 连接串 |
| `[shm].enabled` | `true` | 是否发布统一帧到本地 SHM；`false` 为软件级回滚开关（保留 PG 单写） |
| `[shm].root` | 平台缺省 `/dev/shm/trade-cn` 或 `$TMPDIR/trade-cn` | SHM 根目录（结构性，需重启） |
| `[shm].slot_count` | `4096` | 每 kind 槽数，必须为 2 的幂（结构性，需重启） |
| `[shm].slot_size` | `2048` | 每槽帧数据区字节数，最小 64（结构性，需重启） |
| `metrics_path` | `cycle_metrics.json` | M8 cycle/超时指标文件（相对工作目录，空串禁用，热更新安全参数，写失败 fail-open） |

### 超时与降级

- **源级预算**：每个源最多 `source_timeout_ms`（默认 800ms）；超时按 `Transport` 错误
  记录到源健康计数并继续下一源，不会被整轮取消。
- **cycle 预算**：`cycle_timeout_ms`（默认 4000ms）覆盖"三源依次尝试 + 200 只落库"；
  必须 ≥ 3 × 源预算，启动时校验，不满足直接拒绝启动。
- **协作停止与硬取消（M8 Part A）**：`run_cycle_until(now_ms, Some(deadline))` 在逐标的循环
  顶部（发帧前）检查 deadline → 协作停止（标的边界，剩余标的 `symbols_skipped`，SHM/serial/PG
  一致，0 gap）；`tokio::time::timeout` 保留为硬取消兜底：fetch 阶段取消 0 gap，persist 阶段在途
  标的已发 SHM/提交 serial 而 PG 事务被取消 → 恰好 1 个 serial gap（`pg_rows_dropped=1`，
  `inflight_symbol` 标明 code，不补造/不重放/不双写）。
- **超时可观测**：每轮结束原子写 `metrics_path`（默认 `cycle_metrics.json`，schema=1：累计
  `cycles_total/ok/failed/timeout`、`timeouts_fetch/persist`、`cooperative_stops/hard_cancels`、
  `expected_serial_gaps`、`last_timeout`）；`cycle 超时，跳过本周期` 结构化 WARN 带
  `kind="cycle_timeout"`、`phase`、`cooperative`、`elapsed_ms`、`symbols_*`、`pg_rows_dropped`、
  `expected_serial_gaps`、`inflight_symbol`、`timeouts_total` 等字段（协作停止也记一次超时）。
- **降级顺序**：腾讯 → 新浪 → 东财。腾讯/新浪批量实测 0.16–0.24s，800ms 有 3–4 倍余量。
- **东财限制**：批量是 200 只串行单请求（F8），800ms 内跑不完，实际只能快速失败，
  不能当作可用的第三源；是否并发化留到 M3 评估（不单独立项）。
- **陈旧行情**：quote 与当前不在同一东八区自然日时整条跳过并计入 `stale`；连续
  600 个 cycle 全 stale（约 10 分钟）打一条 warn，恢复时打一条 info。

### SHM 分发与观测

- 统一帧写入 `/dev/shm/trade-cn/trade-cn-{quote,tick,bar}.shm`，符号表 `trade-cn-symbols.json`
  （append-only u16 interned，`symbols_sha` = 文件 SHA-256 前 8 字节写入三个 ring header）。
- 每 cycle 日志输出 `frames_quote/frames_tick/frames_bar/shm_errors/db_failed/fallback_symbols`；
  SHM 写失败或超长帧 fail-open（`dropped` 计入 header），不阻塞 PG。
- 旧 WS 推送（`src/push.rs`）与旧 WS metrics（`MetricsServer`）已移除；运行期不再打开入站端口或连接 webserver。
  M8 起 `src/metrics.rs` 为新模块：仅写本地 `cycle_metrics.json`（`metrics_path`，空串禁用），与旧 WS metrics 无关。
- 回滚：`[shm].enabled = false` 可关闭 SHM 发布只保留 PG 单写（软件级）；完整回滚换回旧二进制 + 旧配置即可，
  旧二进制会忽略未知的 `[shm]` 配置节（PG schema 不变）。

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
├── symbol.rs          # Symbol 构造与市场/周期字符串映射（v0.4.0）
├── symbol_table.rs    # trade-cn-symbols.json v1（interned u16 符号表）
├── kline.rs           # kline 聚合器
├── publisher.rs       # M6 SHM 发布器（符号表合并/统一帧编码/seq/finalized 追踪）
├── metrics.rs         # M8 cycle 指标文件（累计计数 + last_timeout，原子写）
├── pipeline.rs        # 拉取 → 发 SHM 帧 → 落库 → 聚合 主管道（含进度/协作停止）
├── scheduler.rs       # 交易时段调度
├── lib.rs             # library 入口（frame/shm/symbol_table 等对外 API）
└── main.rs            # 二进制入口
```

## 开发

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
python3 -m unittest discover -s tests/python -p 'test_*.py' -v
```

> 需 PostgreSQL 的集成测试（`tests/db_integration.rs`、`tests/pipeline_integration.rs`、
> `tests/shm_publish_integration.rs`、`tests/cycle_timeout.rs` 的 PG 用例）默认 `#[ignore]`，运行时必须通过 `TEST_DATABASE_URL`
> 指向可丢弃的测试数据库；不会回退到 `DATABASE_URL` 或生产默认 DSN：
>
> ```bash
> TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider_test \
>   cargo test --locked --test db_integration -- --ignored
> TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider_test \
>   cargo test --locked --test pipeline_integration -- --ignored
> TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider_test \
>   cargo test --locked --test shm_publish_integration -- --ignored
> TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/stock_a_spider_test \
>   cargo test --locked --test cycle_timeout -- --ignored
> ```

## M8 Part A 说明（基于 0.7.0，未 bump 版本）

- **超时可观测**：`src/metrics.rs` 新增 `METRICS_SCHEMA=1`、`CycleMetrics`、`TimeoutMetrics`、
  `write_atomic`（同目录 `.tmp` + rename）；`Config.metrics_path` 默认 `cycle_metrics.json`，
  环境变量 `SPIDER_METRICS_PATH` 覆盖，空串禁用，热更新安全参数；每轮 cycle 结束（ok/失败/
  超时）原子写，写失败只 warn（fail-open）。
- **结构化超时日志**：`cycle 超时，跳过本周期` WARN 字段固定为 `kind="cycle_timeout"`、`phase`、
  `cooperative`、`cycle_timeout_ms`、`elapsed_ms`、`symbols_total/committed/done/dropped`、
  `pg_rows_dropped`、`expected_serial_gaps`、`inflight_symbol`、`timeouts_total`。
- **取消语义**：`Pipeline::run_cycle_until(now_ms, deadline)` 协作停止（标的边界 0 gap，
  `CycleStats.timeout_stopped/symbols_skipped`，`Pipeline::progress()` 可读 `CyclePhase/
  CycleProgress`）；硬取消保留为兜底，persist 阶段在途标的恰 1 个 serial gap（不补造）。
  默认运行参数（`cycle_timeout_ms=4000`、`source_timeout_ms=800`）不变。

## v0.7.0 说明

- **单 fetcher 发布统一帧到 SHM**：每 cycle 先写 `Quote(6)`/`Tick(7)`/`Bar(8)` 帧到
  `/dev/shm/trade-cn/`，再写 PG；帧字段/单位（价格 ×1e8、量股、额元×1e8）、五档盘口、
  serial/seq/`finalized`（只发一次）/fallback `symbol_id=0` + `Topic` 均按
  `docs/a-online-frame-contract.md`。SHM 失败/超长帧 fail-open；`[shm].enabled=false`
  可作软件级回滚开关。
- **同进程单写 PG**：schema/单位不变；PG 失败记 `db_failed` 不阻塞帧与下一 cycle，
  不补造缺行；内存 serial/volume/aggregator 在帧发布后提交。
- **停旧路径**：移除 WS 推送（`src/push.rs`、`tokio-tungstenite`/`futures-util`）与
  metrics（`src/metrics.rs`）；内部 retention 默认停用（`legacy_retention_enabled=false`，
  7 天清理唯一归 `market_data` `pg_retention`），`keep_*_days` 弃用。
- **配置**：新增 `[shm]`（enabled/root/slot_count/slot_size，env 覆盖与校验）；旧 `[push]`
  配置可加载但忽略；`Config::reload_from_path` 支持安全参数热更新、结构性参数保留旧值、
  非法整体保留旧值。
- 测试：`tests/config_reload.rs`、`tests/shm_publish_integration.rs`、更新
  `tests/pipeline_integration.rs`；删除 `tests/push_integration.rs`、`tests/metrics_integration.rs`。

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
