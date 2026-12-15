---
sha: 69d4f1f03e9dae920f3bf553079168625e4fa9c2
status: accepted
tdd: true
phase: P3
---

# TODO-M6: Track C——单 fetcher 发布统一帧到 SHM + 同进程单写 PG 热库 + 停旧路径

> 对应 PLAN：`PLAN.md` § M6（v0.5，2026-12-15）　状态：待实现　事实基准：2026-12-15
> 依据：`docs/a-online-track-c.md` §2/§4/§7、`docs/a-online-frame-contract.md`（main + quant-core 确认）、
> `docs/a-online-inventory.md`、M5 `docs/a-online-client.md`；D101–D103（**仅 crypto_lob 双跑；Track C 开发完即切**）。
> 执行者：test（red）→ todo（green）→ test（verify）　验收：plan
>
> **只代码+测试+文档；不部署、不改 cron、不 ssh/不动线上、不接真实源/PG（测试 mock 源 + tmp SHM + TestDb）**。
> 前置：M5 已合并（`frame`/`shm`/`symbol_table`/`python/trade_cn_shm.py`）。

## 0. 边界

- **做什么**：
  - **T1 配置 `src/config.rs` + `config.toml.example`**：
    - 新增 `[shm]`：`enabled`（默认 `true`）、`root`（缺省按平台解析 `/dev/shm/trade-cn` 或 `$TMPDIR/trade-cn`）、
      `slot_count`（默认 4096，2 的幂）、`slot_size`（默认 2048）；校验非法拒绝启动；环境变量覆盖
      `SPIDER_SHM_ENABLED` / `SPIDER_SHM_ROOT` / `SPIDER_SHM_SLOT_COUNT` / `SPIDER_SHM_SLOT_SIZE`。
    - 新增 `legacy_retention_enabled`（默认 **false**）；`keep_ticks_days`/`keep_klines_days` 保留解析但弃用（warn）；
      默认不再由 spider 删 PG（7 天清理唯一归 market_data `pg_retention`）；true 时保留旧行为用于临时回滚/测试。
    - 移除 `push` 运行语义（`[push]` 旧配置节允许存在并被忽略——**serde 忽略未知字段**，旧配置可加载；
      `SPIDER_WS_URL` 等不再生效）；`config.toml.example` 更新（去 push/metrics，加 `[shm]` 与弃用说明）。
    - **D25 热更新**：循环里按 mtime 重读配置，解析/校验失败保留旧值 + warn；安全运行参数（`poll_interval_secs`、
      `cycle_timeout_ms`、`holidays`、`shm.enabled`、`legacy_retention_enabled`）下一轮生效；结构性参数
      （`watchlist`/`periods`/`psql`/`shm.root`/`slot_*`/源 URL）变更记 warn「需重启」并保留旧值。
  - **T2 SHM 发布 `src/publisher.rs`（新）**：
    - 启动：解析 shm root（创建 0700）；`SymbolTable` 读既有 `trade-cn-symbols.json` + 合并 watchlist canonical
      (`SSE:`/`SZSE:`) append-only（新代码追加 max+1，溢出拒绝启动；复用已有 id），原子写回并把 `symbols_sha`
      写入三个 writer header（quote/tick/bar）；`ShmWriter::create`（epoch+1）。
    - 发布（每 cycle 每标的）：**先写 SHM 帧，再写 PG**；按 `docs/a-online-frame-contract.md` 构造：
      - `Quote(6)`：ts_exchange=quote.ts、ts_recv=本 cycle 接收时刻；symbol canonical；market 3=SSE/4=SZSE；
        价格 `round(f64*1e8)`；量/额/内外盘（腾讯解析后已是股/元 → 元×1e8；`in_vol+out_vol==total_vol` 由 fixtures 锁）；
        bid/ask 顶档 + 完整 5 档 `bids`/`asks`（无盘口源则空）；payload flags 按缺失/回退规则；
      - `Tick(7)`：price_e8、volume=tick 增量（股）、side=0、trade_ts_ms=quote.ts、serial（与 PG ticks 一致）；
      - `Bar(8)`：对 `feed` 返回的 finalized klines 发 `finalized=true`；对 active_klines 发 `finalized=false`；
        period 映射 `M1=1/M5=2/D1=6`；`bar_start_ms=ts`、`bar_close_ms=ts+duration`；volume/amount 同上；
        **`finalized=true` 后不得再发同 bar**（内存集合追踪 `(symbol,period,bar_start)`；`finalize_day` 同样）；
      - 每 `(kind, StreamKey)` 独立 seq 从 1 递增（id≠0→SymbolId(id)，id=0 fallback→Topic(canonical)）；
        symbol 映射未命中 → `symbol_id=0` + canonical（不丢帧，计数 `fallback_total`）；
      - writer 错误/超长丢弃 fail-open：记日志/计数，不中止 cycle；`shm.enabled=false` 时跳过发布（回滚开关）。
  - **T3 `src/pipeline.rs` / `src/main.rs`**：
    - 移除 `PushClient`/WS 推送与 `src/push.rs`、`src/metrics.rs`（及 `tokio-tungstenite` 等不再用依赖）；
      `Pipeline` 持有 publisher；`main` 负责启动时构造 publisher + 日志写入实际 shm root；
    - `run_cycle`：source 失败仍返回 Err（本轮无帧无 PG，与旧一致）；stale 标的整条跳过（无帧无 PG，stats.stale++）；
      正常标的：算 candidate aggregator/tick/klines → **发布帧** → 写 PG 事务 `persist_cycle`；
      **PG 失败记 `db_failed` 并继续其它标的/下一 cycle，不丢弃已发布帧、不补造缺行**；内存状态在帧发布后提交
      （serial/volume/aggregator 前进，避免重复序号）；
    - `finalize_day`：发布 finalized bars（只一次）+ 写 PG；PG 失败可重试但不得重发 `finalized=true` 帧；
    - 收盘 retention：仅当 `legacy_retention_enabled=true` 才调 `Db::retention`，默认 false 直接记日志并 `mark_retention_success`；
    - stats 增 `frames_quote/frames_tick/frames_bar/shm_errors/db_failed/fallback_symbols`，日志输出。
  - **T4 测试**：
    - 更新 `tests/pipeline_integration.rs`（原 mock WS 断言改为 SHM 断言；保留源 failover/stale 语义）；
    - 新增 `tests/shm_publish_integration.rs`：fake source + tmp SHM root + TestDb：每 cycle 帧内容/单位/字段/seq/serial/
      finalized 标志、stale 不发帧、source 错误不发帧、PG 行与帧对应、重启 seed/epoch、seq 单调、legacy retention 默认关；
    - 配置兼容/热更新测试（旧 TOML 无 `[shm]` 采用默认；含 `[push]` 旧节被忽略；非法 `[shm]` 拒绝启动；
      热更新合法生效/非法保留旧值）；无网络、无真实源。
    - 删除 `tests/push_integration.rs`、`tests/metrics_integration.rs`（旧 WS/metrics 路径已停）。
    - 文档：`README.md`（去 WS push/metrics，写 SHM/单写 PG/7d owner/回滚；版本 0.7.0）、`CHANGELOG.md`、
      `docs/a-online-track-c.md`（M6 状态/配置项/回滚语义）。
- **不做什么**：不改 M5 `frame/shm/symbol_table/python` 公共签名（如需小修先问 plan 扩影响文件）；不实现 M7 录制/runbook；
  不改 broker/THS/真钱/EC；不改 `market_data` 代码/cron；不改 `deploy/**`；不部署/不 ssh。
- **禁止改动**：`scripts/**`、`tests/python/**`、`docs/a-online-switch.md`、`docs/a-online-recording.md`、
  `docs/a-online-client.md`、`.github/workflows/ci.yml`、`migrations/**`、其它仓、M1–M5 证据。

### 0.1 影响文件

- **影响文件**:
  - `Cargo.toml`
  - `Cargo.lock`
  - `CHANGELOG.md`
  - `README.md`
  - `config.toml.example`
  - `src/config.rs`
  - `src/db.rs`
  - `src/lib.rs`
  - `src/main.rs`
  - `src/pipeline.rs`
  - `src/publisher.rs`
  - `src/push.rs`
  - `src/metrics.rs`
  - `tests/pipeline_integration.rs`
  - `tests/push_integration.rs`
  - `tests/metrics_integration.rs`
  - `tests/shm_publish_integration.rs`
  - `tests/config_reload.rs`
  - `docs/a-online-track-c.md`

## 1. 任务要点（red → green）

- **red 先行**：先写 frame/pipeline 集成与 config 测试（按 `a-online-frame-contract.md` 字段/单位断言）→ 运行失败；
  red 证据后再交 todo green。
- **帧先行、PG 失败不阻塞**：测试注入 PG 写入失败（如 invalid schema/关闭池；不可行则单元测 publisher/stats），
  断言帧已写 SHM、cycle 返回 Ok（带 `db_failed`）、下一 cycle 继续；source 错误仍无帧。
- **stale 不变**：非当日 quote 整条不写帧也不写 PG；`quotes`/`klines` 的 `A` 市标签、字段单位与旧版完全一致。
- **不重发 finalized**：`feed` 边界和 `finalize_day` 各发一次 `finalized=true`；重复 close 重试只补 PG 不重发帧。
- **旧配置/旧二进制回滚**：新 Config 接受旧 TOML（含 `[push]`）；新二进制写出的 `[shm]` 对旧二进制应为未知字段被忽略
  （在 README/测试中说明验证方法；不影响 PG schema）。
- **依赖清理**：移除 `tokio-tungstenite`/`futures-util` 等仅推送用依赖（以 clippy/cargo 为准）；不引入新依赖。

## 2. 测试计划

- **测试命令**：`cargo test --locked --all-targets`
- **回归命令**：`cargo test --locked --all-targets`
- 额外：`cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、
  `cargo package --locked --no-verify`
- PG 集成：`TEST_DATABASE_URL=... cargo test --locked --test pipeline_integration -- --ignored --test-threads=1`
- 回归：既有 scheduler/db/三源一致性/quote_snapshot 测试保持绿；`bash deploy/test_watchdog.sh`。
- Q-M6-001 记录（2026-12-15 plan 答 A）：冻结测试 `finalize_day_publishes_finalized_bar_only_once_on_pg_retry`
  在 cycle 断言后、`ADD CONSTRAINT` 前补 `DELETE FROM klines`（失败注入可建立且 `kline_count==0` 断言成立），
  其余断言实现不改；Cargo.toml 全局 `[lints.clippy]` allow 移除，改为三个触发测试文件顶部最小
  `#![allow(...)]`（未放宽实现源码 lint）；测试 hash drift 已由 verify handoff_note 接受。

## 3. 验收标准

- [x] `main` 启动构造 publisher（日志实际 shm root），每 cycle 先发帧后写 PG；`push`/`metrics` 旧路径移除无残留。
- [x] Quote/Tick/Bar 帧字段/单位/5 档/serial/finalized/seq/fallback 符合契约；stale/source 错误不产帧；
      PG 事务/表/单位与旧版一致；PG 失败不阻塞帧与下一 cycle；serial/volume 状态不在帧后回退。
- [x] 内部 retention 默认停用（`legacy_retention_enabled=false`）；true 时旧行为可测；7 天清理归 market_data。
- [x] 配置：`[shm]` 默认/环境变量/校验/热更新（非法保留旧值）；旧配置含 `[push]` 可加载；`config.toml.example` 同步。
- [x] README/CHANGELOG/版本 0.7.0 与 track-c 文档更新；`scope_check(M6)` PASS；未改 M7 文件/未部署/未联网。

## 4. 证据要求

```text
evidence_run(command="cargo fmt --all -- --check")
evidence_run(command="cargo clippy --locked --all-targets -- -D warnings")
evidence_run(command="cargo test --locked --all-targets")
evidence_run(command="bash deploy/test_watchdog.sh")
evidence_run(command="cargo package --locked --no-verify")
```

（PG 集成测试按既有 CI 命令由 test/todo 记录。）

## 5. 兼容性与回滚

- PG schema 不变；旧二进制可接管同一 PG。回滚：停新 → 还原 `stock_a_spider.backup-<日期>` + 旧 config → `start.sh`；
  `[shm]` 未知字段被旧 binary 忽略（运行时确认）。`shm.enabled=false` 可作为软件级回滚开关（保留 PG 单写）。

## 6. 提交与交付

- lane：`a-online-fetcher`（M6）；test red → todo green → test verify → plan accept → commit_request。
- 合并后与 M7 并行；部署/切换由 ops 按 M7 `docs/a-online-switch.md` 执行（**开发完即切，不设双跑**）。

## 验收记录

- 2026-12-15T12:02:50.792Z **通过** by plan — head 69d4f1f0 (dirty)
  - 依据: TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test --locked --test shm_publish_integration -- --ignored --test-threads=1 (exit 0)
  - 说明: plan 验收 M6：verify 证据 E15–E23 全绿（fmt/clippy/cargo test/python/package/watchdog + PG 32 用例），scope_check PASS，Q-M6-001 测试 drift 已接受；接受并请 todo commit_request。证据见 docs/evidence/M6.jsonl。

