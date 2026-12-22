# Changelog

变更记录

格式基于 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.0.0/)

版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)

---

## 版本号说明

- **主版本号（Major）**：不兼容的 API 变更或架构重构
- **次版本号（Minor）**：向后兼容的功能新增（新模块、新接口、新数据源）
- **修订号（Patch）**：向后兼容的问题修正、小优化、文档更新

---

## [Unreleased] — M8 Part A（基于 0.7.0，未 bump 版本）

### Added

- **M8 Part A 超时可观测**：
  - `src/metrics.rs`：`METRICS_SCHEMA=1`、`TimeoutMetrics`、`CycleMetrics`
    （`record_cycle_ok/failed/timeout`、`write_atomic` 同目录 `.tmp` + rename）；
    `cycle_metrics.json` 记录累计 cycle/超时计数、`expected_serial_gaps` 与 `last_timeout`。
  - `src/config.rs`：新增 `metrics_path`（默认 `cycle_metrics.json`，空串禁用合法，
    热更新安全参数）；环境变量 `SPIDER_METRICS_PATH` 覆盖。
  - `src/pipeline.rs`：`CyclePhase`、`CycleProgress`、`TimeoutReport`、`Pipeline::progress()`；
    `run_cycle_until(now_ms, deadline)` 协作停止（逐标的循环顶部检查 deadline，标的边界
    0 gap；`CycleStats` 新增 `timeout_stopped/symbols_skipped`；phase 规则
    Fetch→Persist→Idle；fetch 失败回 Idle；协作停止保持 Persist、in_flight=None）。
  - `src/main.rs`：使用 `run_cycle_until` + `tokio::time::timeout` 兜底；`cycle 超时，跳过本周期`
    结构化 WARN（`kind="cycle_timeout"`、`phase`、`cooperative`、`elapsed_ms`、`symbols_*`、
    `pg_rows_dropped`、`expected_serial_gaps`、`inflight_symbol`、`timeouts_total` 等固定字段）；
    每轮结束原子写指标文件，失败仅 warn（fail-open）。
- **取消语义**：硬取消保留为兜底——fetch 阶段取消 0 gap；persist 阶段在途标的已发 SHM 帧、
  已提交内存 serial 而 PG 事务被取消 → 恰 1 个 serial gap（`inflight_symbol` 定位，不补造/
  不重放/不双写）；常规超时由协作停止消除 gap。
- 测试：`tests/cycle_timeout.rs`、`tests/cycle_metrics.rs`；`tests/config_reload.rs` 补充
  `SPIDER_METRICS_PATH` 隔离并更新旧 metrics 模块断言。
- 默认运行参数不变（`cycle_timeout_ms=4000`、`source_timeout_ms=800`）。

---

## [0.7.0] - 2026-12-15

### Added

- `src/publisher.rs`（M6 SHM 发布器）：启动合并既有 `trade-cn-symbols.json` 与 watchlist
  canonical（append-only、溢出拒绝启动），原子写回并把 `symbols_sha` 写入三个
  `ShmWriter` header（`ShmWriter::create` epoch+1）；每 `(kind, StreamKey)` 独立 seq 从 1；
  Quote(6)（五档/内外盘/市场 3=SSE 4=SZSE/flags）、Tick(7)（增量/serial/side=0）、
  Bar(8)（period 1/2/6、`bar_start_ms`/`bar_close_ms`、`finalized` 只发一次）按
  `docs/a-online-frame-contract.md` 构造；fallback `symbol_id=0` + `StreamKey::Topic`；
  writer 错误/超长帧 fail-open；`shm.enabled=false` 跳过发布且不创建 SHM 文件。
- `src/config.rs`：新增 `[shm]`（`enabled` 默认 true、`root` 平台缺省、`slot_count=4096`
  2 的幂、`slot_size=2048` 最小 64）与 `SPIDER_SHM_ENABLED/ROOT/SLOT_COUNT/SLOT_SIZE`
  环境变量覆盖/校验；`legacy_retention_enabled` 默认 false；`Config::reload_from_path`
  热更新（安全参数下轮生效、结构性参数保留旧值、非法整体保留旧值）；旧 `[push]` 节/
  `SPIDER_WS_URL` 等被忽略但旧配置可加载。
- `src/pipeline.rs`：每 cycle 先发布 SHM 帧再写 PG；PG 失败记 `db_failed` 不阻塞其它
  标的/下一 cycle、不补造缺行；serial/volume/aggregator 在帧发布后提交；`finalize_day`
  先发 finalized 帧（重试不重发）再写 PG；`run_retention` 默认关闭（`Ok(None)`），
  `legacy_retention_enabled=true` 时保留旧行为；`CycleStats` 新增
  `frames_quote/frames_tick/frames_bar/shm_errors/db_failed/fallback_symbols`。
- `src/main.rs`：启动构造 `Publisher` 并日志实际 shm root；按 mtime 热更新配置并应用
  安全参数；移除 WS push/metrics；收盘 retention 走 `run_retention`（默认跳过并
  `mark_retention_success`）。
- 测试：`tests/config_reload.rs`、`tests/shm_publish_integration.rs`；
  `tests/pipeline_integration.rs` 改为 SHM 帧断言；删除 `tests/push_integration.rs`、
  `tests/metrics_integration.rs`。

### Removed

- `src/push.rs`（WS 推送）、`src/metrics.rs`（WS metrics）及 `tokio-tungstenite`、
  `futures-util` 依赖；`[push]` 运行语义与旧环境变量。
- spider 内部 retention 默认停用（7 天清理唯一归 `market_data` `pg_retention`）；
  `keep_ticks_days`/`keep_klines_days` 弃用（仅 legacy 开关开启时生效）。

### Changed

- PG schema/单位与旧版一致；`shm.enabled=false` 为软件级回滚开关；旧二进制忽略
  未知 `[shm]` 配置节。版本 0.6.0 → 0.7.0。

## [0.6.0] - 2026-12-15

### Added

- A 股在线统一帧编解码库：`src/frame.rs`。43 字节大端信封 + protobuf payload
  （`schema_version = 1`，定点 `i64 × 1e8`），`Kind` 6=quote/7=tick/8=bar；
  Quote（含 A 股 15–18：`in_vol`/`out_vol`/五档 `bids`/`asks`）、Tick（含 6 `serial`）、
  Bar（1–13，含 `period`/`bar_start_ms`/`bar_close_ms`/`finalized`）字段号与
  `docs/a-online-frame-contract.md`（main + quant-core 2026-12-15 确认版）一致。
  CRC32C 覆盖 `header[0..39] + payload`；`Frame::decode` 按契约顺序校验并返回带偏移的
  `bad_magic`/`bad_version`/`bad_kind`/`bad_schema`/`bad_len`/`bad_crc`/`bad_payload`
  错误，不 panic。新增 canonical symbol 规则、`StreamKey` 与 `SeqTracker`。
- `src/symbol_table.rs`：`trade-cn-symbols.json` v1 符号表（id 唯一、非 0、重名拒绝；
  append-only 不复用；`save_atomic` 0600 并返回文件 bytes SHA-256 前 8 字节 BE u64；
  `resolve_or_fallback` 未命中返回 `(0, true)` 不分配 0；`SymbolRegistry` 合并 watchlist）。
- `src/shm.rs`：本地 SHM ring v1（`trade-cn-quote/tick/bar.shm`，64B 大端头 +
  `64 + idx*(16+slot_size)` 槽、seqlock/len/crc32c/frame，CRC 仅覆盖 `frame[0..len]`），
  与 `quant-core/docs/market-shm.md` §1–§3 逐字节一致。`ShmWriter`（同几何保留槽内容并
  epoch+1、奇数 seqlock normalise、不匹配原子重建、超长帧丢弃计数、`set_symbols_sha`/`sync`）；
  `ShmReader`（`header`/`latest`/`latest_by_symbol`/`read_since`/`retained_frames`、
  fallback `StreamKey::Topic` 分桶、多段 gap 不补 0、`Stale`/`Unstable`/坏 CRC 报错）。
  仅用 `FileExt` pread/pwrite，无 unsafe/mmap。
- `python/trade_cn_shm.py`：仅标准库（mmap/struct/json/hashlib + 手写 varint protobuf）
  只读客户端：`ShmReader`、`crc32c`、`decode_frame`，CLI `--selftest <root>`、
  `--dump <root> <kind>`、`--tail <root> <kind>`；`symbol_id=0` 按 payload symbol 分桶，
  坏 CRC/截断/坏头返回非零。
- 测试与向量：`tests/fixtures/trade_cn_vectors.json`（帧/头/槽/symbols 固定字节）、
  Rust/Python 客户端测试；CI 增加 Python unittest 步骤。
- 文档：`docs/a-online-client.md`（Rust/Python API、消费者接法、只读/禁网络约定）；
  `docs/a-online-frame-contract.md` 补「实现确认与测试向量」小节。
- 依赖新增 `crc32c = "0.6"`、`sha2 = "0.10"`（纯 Rust）；版本 0.5.0 → 0.6.0。

## [0.5.0] - 2026-12-05

### Added

- `deploy/spider_watch.sh`：纯 shell 运行时看护，由 cron `*/2` 触发。检查
  spider 进程、PostgreSQL 容器可达性、交易时段 ticks 新鲜度（开盘宽限 300s、
  午休/收盘/周末/节假日不检查）；不健康时执行 `start.sh`，**永不 kill**。
  连续 3 次失败发飞书，之后每 30 分钟重复，恢复发一条；支持 `--test-alert`。
- `deploy/test_watchdog.sh`：看护脚本的纯函数自测（时段/宽限边界、告警状态机、
  恢复、配置解析、状态文件往返、消息构造），CI 的 `test` job 会跑它。

### Fixed

- `deploy/start.sh` 增加 `flock` 与 pid 守卫：不再并发/重复拉起 spider（F2），
  并保持"先确保 PG、再判断进程"的顺序，PG 恢复时不会起第二个进程。

### Known limitation

- `holidays = []` 时无法区分节假日与真故障，节假日盘中会持续报"无新鲜数据"并告警；
  维护 `holidays` 即可消除。
- 东财仍是快速失败（F8），不实现并发化。

## [0.4.2] - 2026-12-05

### Added

- 新增 `source_timeout_ms`（默认 800）与 `cycle_timeout_ms`（默认 4000）配置项，
  可用 `SPIDER_SOURCE_TIMEOUT_MS` / `SPIDER_CYCLE_TIMEOUT_MS` 覆盖；启动时校验
  `source_timeout_ms > 0` 且 `cycle_timeout_ms ≥ 3 × source_timeout_ms`，否则拒绝启动。
- `holidays` 为空时启动打一条 warn，提示节假日只依赖陈旧行情保护。

### Fixed

- **B14 源级超时**：每个行情源有独立预算，超时按 `SourceError::Transport` 处理并切换下一源。
  此前整个 cycle 被硬编码 2s 超时包住，主源挂起时 future 被直接丢弃，链层拿不到错误、
  不会切备源。
- **节假日陈旧行情防护**：来源返回非当日（东八区自然日）的 quote 时，整条数据
  （tick/quote/kline/snapshot）都不写入，并计入 `CycleStats::stale`；不再用 0 量 bar
  覆盖已收盘日线。连续 600 个 cycle 全 stale 时限频告警一次，恢复时记一条 info。

### Known limitation

- 东财批量仍是 200 只串行单请求（F8），800ms 预算下实际只能快速失败，不能作为
  可用的第三源；是否并发化留到 M3 评估（不单独立项）。

## [0.4.1] - 2026-12-04

### Fixed

- **部署自启修复**：`deploy/start.sh` 现在自己确保 PostgreSQL 容器在运行并等待就绪
  （最长 120 秒），依赖确实起不来时拒绝启动 spider 并以非零退出，不再出现
  "容器没起 → spider `PoolTimedOut` 静默退出"。
- `deploy/docker-compose.yml` 的 postgres 服务固定 `restart: unless-stopped`，
  宿主机重启后容器自行恢复。
- `deploy/start.sh` 以可执行模式（100755）入库；此前需在服务器上手工 `chmod`。
- 更新 `Cargo.lock` 至 0.4.1，修复 standalone `cargo package --locked` 失败。
- README 增加"从 main 部署"步骤与失败语义，修正 `src/symbol.rs` 的版本归属
  （该文件由 v0.4.0 引入，不是 0.4.1）。

> 背景：2026-09-21 leaf 重启后容器未自启，spider 静默退出，连续 4 个交易日无 tick。

## [0.4.0] - 2026-09-12

### Changed

- **破坏性变更**：WS 推送从 JSON text frame 改为 `market_protocol` 0.3 的 protobuf
  binary frame（`TransportFrame`/`MarketEnvelope`），消费方必须同步升级，无法与旧
  JSON 消费者共存，必须与 webserver 锁步部署。
- 依赖 `market_protocol` 从 0.1 升级到 0.3，新增 `prost` 依赖；协议 schema 由
  `proto/market_protocol/v1/market_protocol.proto` 唯一维护。
- 三源解析、落库、kline 聚合与管道适配 proto3 `optional` 的 `Option<T>` 字段。
- 配置的 `watchlist`/`periods` 改用本地类型（`SymbolConfig`/字符串），启动时映射为
  协议类型，解除配置文件与 wire 格式的耦合（prost 生成类型不实现 `serde`）。

### Added

- 新增 `src/symbol.rs`：收敛 `Symbol` 构造与市场/周期字符串映射，替代原先散在
  `db.rs` 的重复映射函数。

### Fixed

- 重新生成本仓库独立 `Cargo.lock`：此前仍锁 registry 的 `market_protocol 0.1.0`，
  导致独立 CI 的 `cargo --locked` 依赖解析失败。
- 修正 README 中迁移后残留的协议描述（`MarketMessage` →
  `TransportFrame`/`MarketEnvelope`；`failed` 指标不再包含序列化失败）。

### Tests

- 默认测试套件 90 个测试通过，数据库相关 3 个测试需通过 `TEST_DATABASE_URL` 显式执行。
- mock WebSocket 测试改为读取 binary frame 并 `TransportFrame::decode` 断言。

### Security

- 无。

---

## [0.3.0] - 2026-09-03

### Added

- 新增可选的 Prometheus-compatible `/metrics` endpoint，暴露 WS 入队、发送、丢弃、失败、连接状态和队列深度。
- 新增交易时段 orchestration 测试，覆盖午休、下午开盘、收盘任务、失败重试和周末/节假日切换。
- 新增 PostgreSQL 集成测试 schema 隔离和 CI PostgreSQL 测试 job。

### Changed

- Pipeline 将单标的一轮 tick、quote 和 Kline 写入放入同一数据库事务，数据库提交成功后才提交 serial、成交量基线和 Kline 内存状态。
- WS 推送明确采用有界 best-effort 语义：区分入队、socket 写入、队列丢弃、消息写失败、连接失败和读取失败；不提供 ACK、outbox 或断点重放。
- 行情源批量契约收紧为完整且按请求顺序返回；空、部分、重复或代码错配结果会按错误处理并触发 fallback。
- README、Rustdoc、review 和 TODO 的版本能力、盘口策略与行情源能力差异说明统一。

### Fixed

- 修复批量行情部分返回或重复代码可能导致标的错配的问题。
- 修复 Pipeline 数据库写入失败后可能留下半写状态的问题。
- 修复数据库集成测试共享 schema 和固定数据造成的测试污染问题。

### Tests

- 默认测试套件当前通过 89 个测试，数据库相关 3 个测试需通过 `TEST_DATABASE_URL` 显式执行。
- PostgreSQL 集成测试验证 migration、幂等写入、retention、事务回滚和 Pipeline 到 WebSocket 的完整链路。

### Security

- 无。

---

## [0.2.0] - 2026-09-02

### Added

- 新增 `QuoteSnapshot` 盘口快照推送：腾讯/新浪解析买卖五档，统一数量单位为股，
  通过 `MarketMessage::QuoteSnapshot` 推送到 webserver。
- 新增 source → fallback → pipeline → WS 的盘口快照集成测试、盘口边界测试和真实 fixture
  校验。

### Changed

- `QuoteSource` 增加向后兼容的 `fetch_quote_data` 扩展；不提供盘口的行情源返回明确的
  `snapshot: None`，不伪造盘口数据。
- WS 推送队列改为有界非阻塞队列，新增入队、丢弃和实际发送健康计数。
- Pipeline 的 serial、成交量基线和 K 线聚合改为数据库写入成功后提交，支持失败重试时
  保持状态不跳号。

### Fixed

- 修复午休时段误执行收盘 finalize 导致下午 K 线停止更新的问题。
- 修复 finalize/retention 失败后仍被标记为完成、后续不再重试的问题。
- 修复 PostgreSQL 集成测试之间共享固定数据导致 retention 断言污染的问题。

### Security

- 无。

---

## [0.1.2] - 2026-08-31

### Fixed

- 修复迁移脚本运行时读文件导致部署后 `NotFound`：`migrate()` 从运行时
  `CARGO_MANIFEST_DIR/migrations` 改回 `sqlx::migrate!()` 编译期嵌入，二进制自包含，
  部署无需 migrations 目录

---

## [0.1.1] - 2026-08-31

### Changed

- `reqwest` 从 `native-tls` 切换到 `rustls`，消除 openssl 系统依赖（纯 Rust TLS，部署无需 openssl）
- Linux 发布产物从 glibc（`gnu`）切换到 `musl` 静态链接，不依赖目标机器 glibc 版本，更可移植

### Security

- TLS 后端统一为 `rustls`（`sqlx` 原本已用 rustls，`reqwest` 对齐），移除 `native-tls`/`openssl` 依赖面

---

## [0.1.0] - 2026-08-31

### Added

#### M1: 行情源抽象定案 + 腾讯主源

- 新增 `QuoteSource` trait + `SourceError`（`Transport` / `Parse` / `RateLimited` /
  `Unavailable`），对象安全，fallback 链可构造为 `Vec<Box<dyn QuoteSource>>`
- 新增腾讯源 `TencentSource`：HTTP 批量拉取 → GBK 解码（`encoding_rs`）→ `~` 字段
  解析 → `Quote` 映射；字段按列位置容错，只查字段数下限
- 新增 560010 真实样本 fixture（`tests/fixtures/tencent_560010.gbk`），字段下标与
  `market_protocol` fixture 逐字段精确一致
- 新增错误路径测试：超时 / 非 200 / 乱码 / 字段数不足

#### M2: failover 链（新浪 + 东财）+ 源健康观测

- 新增新浪源 `SinaSource`：GBK `,` 分隔，请求强制携带
  `Referer: https://finance.sina.com.cn`
- 新增东财源 `EastmoneySource`：单只 JSON，内部按单只循环实现批量接口；`data:null`
  或关键字段缺失按业务空数据返回，不算错误
- 新增 `FallbackChain`：按序尝试，任何 `SourceError` 都切换，`Ok`（含空/部分）不切换
- 新增 `SourceHealth` 源健康观测：每源成功/失败原子计数 + tracing 日志
- 新增三源换算一致性测试（`tests/three_source_consistency.rs`），真实 fixture 锁定
  OHLC/amount 精确一致、volume 按手/股精度差容错、东财外盘与腾讯一致

#### M3: 实时落库 + kline 聚合 + 协议推送

- 新增 psql schema（`sqlx` 迁移）：`symbols` / `ticks` / `quotes` / `klines`，幂等键，
  可重复执行
- 新增 `Db`：幂等写入（tick `DO NOTHING` / quote·kline `DO UPDATE`）+ 保留策略 +
  重启状态恢复（`max(serial)` / 最新 quote / 当前未收 kline seed）
- 新增 `KlineAggregator`：按 `Period` 累计量差分聚合，收盘边界处理，write-through
  落库保证重启不丢未收 bar
- 新增 `PushClient`：`market_protocol` 消息帧 → WS，断线指数退避重连，只发消息帧
- 新增 `Pipeline`：先落库成功再推送，推送失败不阻塞落库；同一 `ts` 内
  Quote → Tick → Kline 全序
- 新增 `scheduler`：东八区交易时段调度，非交易时段待机 + 每日收盘 finalize + 保留清理
- 新增 `config.toml.example` + `deploy/docker-compose.yml`（固定 `postgres:16-alpine`）
- 新增 mock WS 集成测试（按序送达）、psql 集成测试（幂等/保留，默认 `#[ignore]`）

### Changed

- 无（首次发布）

### Fixed

- 无（首次发布）

### Security

- 无
