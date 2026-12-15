---
sha: 69d4f1f03e9dae920f3bf553079168625e4fa9c2
status: accepted
tdd: true
phase: P3
---

# TODO-M7: Track C——5 档盘口每日录制（已批准）+ 切换/回滚 runbook + 下游说明

> 对应 PLAN：`PLAN.md` § M7（v0.5，2026-12-15）　状态：待实现　事实基准：2026-12-15
> 依据：`docs/a-online-track-c.md` §4/§5/§7/§9、`docs/a-online-frame-contract.md`、`docs/a-online-client.md`（M5）；
> main 签核（2026-12-15）：**批准 M7 录制 5 档盘口**（不可再生能录就录；parquet/压缩 + manifest/sha/`_SUCCESS`/日导出，
> 估体积后配保留/清理；PG 7 天 + 日导 Parquet 口径对齐）；下游 M6/M7 保持读 PG 不变；D103 开发完即切、无多日影子；
> 用户澄清：仅 `crypto_lob` 双跑。执行者：test（red）→ todo（green）→ test（verify）　验收：plan
>
> **只代码/脚本+测试+文档；不部署、不改 cron、不 ssh/不动线上、不接真实源/PG/券商**。
> 前置：M5 已合并（`python/trade_cn_shm.py` + Rust SHM 布局/帧解码）。与 M6 可并行 lane（影响文件不重叠；不改 `src/**`/`docs/a-online-track-c.md`）。

## 0. 边界

- **做什么**：
  - **T1 `scripts/trade_cn_book_recorder.py`（新，Python）**：
    - 输入：`/dev/shm/trade-cn/trade-cn-quote.shm`（只读，经 `python/trade_cn_shm.py` 解码 kind=6 Quote；
      兼容 `symbol_id=0` fallback：按 payload.symbol 键控，不丢帧）。只录 **quote 帧（含 5 档）**；不录 tick/bar（PG/日导已有）。
    - 运行：配置来自 JSON 配置文件（`--config`，D25：文件 mtime 变化重读；非法/缺字段保留旧值+告警；默认值齐全），
      至少：`shm_root`、`out_root`（默认 `/home/jas/data/online/trade_cn/book`）、`flush_secs`（默认 5）、
      `retention_days`（默认 30，按体量可调）、`poll_ms`（默认 200）、`shard_rows`/`max_part_rows`（默认 20000）。
      连续轮询：按 `StreamKey`（interned id / fallback canonical topic）维护 last seq/epoch，读增量；
      日期按 `ts_exchange_ms` 的 Asia/Shanghai 交易日（缺失/0 用 `ts_recv_ms`）；日期切换时 finalize 前一日。
      支持 `--once`（读当前增量后退出，测试/手工）、`--finalize-date YYYY-MM-DD`（收盘后写 `_SUCCESS`）、
      `--prune`（清理过期日）、`--status`（只读摘要 JSON）。
    - 输出布局（Parquet + 压缩 zstd）：
      `<out_root>/<YYYY-MM-DD>/part-<seq-start>-<seq-end>.parquet`（增量 part，原子写 tmp→rename）；
      列（与 `Quote` 字段语义一致，定点不用 float 丢精度）：`ts_exchange_ms`, `ts_recv_ms`, `seq`, `symbol_id`,
      `symbol`, `market`, `price_e8`, `open_e8`, `high_e8`, `low_e8`, `prev_close_e8`, `total_vol`, `total_amount_e8`,
      `in_vol`, `out_vol`, `bid_e8`, `ask_e8`, `bid_qty`, `ask_qty`,
      扁平五档：`bid1_price_e8..bid5_price_e8`, `bid1_vol..bid5_vol`, `ask1_price_e8..ask5_price_e8`, `ask1_vol..ask5_vol`
      （缺档 NULL/0 按语义；document），`flags`；
      每日 `manifest.json`：schema_version、dataset=`cn/book_quote_5l`、date、files[{name,rows,sha256,min_ts,max_ts}]、
      total_rows、min/max ts_exchange/recv、symbols、created_at、tool/version；`_SUCCESS`（最后原子写，内容含 manifest sha256/rows）；
      支持重启续录：`<date>/_cursor.json` 原子持久化各 StreamKey 的 epoch/seq + 已写行数；重启按游标继续；重复帧去重
      （同 epoch/stream/seq 不重复写；游标丢失时扫描当前环并按已存在 part 范围去重/不重复）。
    - 保留/清理：仅删除 `retention_days` 之前且带 `_SUCCESS` 的日期目录（fail-closed：无 `_SUCCESS` 不删，记 warn）；
      默认 30 天（运行时日志/manifest 报告当日行数与文件大小供上量调整）。
    - 错误：short read/损坏 shm/坏帧按 M5 reader 规则报错计数，不 panic；shm 文件重建/epoch 变化重新同步；
      parquet 写入失败保留内存/临时文件并告警，不写半截 `_SUCCESS`。
  - **T2 测试 `tests/python/test_trade_cn_book_recorder.py`（unittest，用 duckdb 读回 Parquet；纯离线）**：
    合成 SHM 文件（按 `docs/a-online-frame-contract.md`/`market-shm.md` 字节布局）或注入帧→recorder：
    列/定点/五档扁平/fallback symbol_id=0；Parquet 用 duckdb 读回列/值一致；manifest rows/sha256 与文件 bytes 一致；
    `_SUCCESS` 最后写且含 manifest sha；日期切换 finalize；重启游标续录/重复帧去重；`--finalize-date` 幂等；
    `--prune` 只删超期且 `_SUCCESS` 的日；配置热更新（非法保留旧值）；无网络/无 PG。
  - **T3 文档**：
    - `docs/a-online-recording.md`：录制范围/字段/路径/manifest/`_SUCCESS`/游标/保留清理；体积估算
      （~74 万帧/日，10 档列 + 元数据，zstd parquet 估约 30–80 MB/日 量级，以首日实测校准；30 天 ≈ 1–2.5 GB；
      leaf 764G 空闲）；与 PG 7 天热库/`market_data archive_daily` 日导口径对齐（同源 Quote 字段/内部盘/五档；
      canonical 仍归 market_data）；运行方式（建议 ops cron/systemd 用市场已有 duckdb 的 python；
      如 `/home/jas/apps/market_data/.venv/bin/python`；停/启/回滚命令；不新增入站口）。
    - `docs/a-online-switch.md`：给 ops 的 D103 切换/回滚 runbook（可直接执行）：
      前置（M5–M7 测试绿；main/user 批准的 read-only 复核结果；`market_data` 恢复 `archive_daily` 每日导出（不带 `--clean`）
      与 `quotes`/`klines_1d` 口径由 main/market_data 确认；**仅 crypto_lob 双跑，Track C 开发完即切、不设多日影子**）；
      部署（非交易时段备份旧二进制/配置 → 校验 sha256 → 启动 → 检查 `/dev/shm/trade-cn` 文件/符号表/epoch/权限/磁盘；
      `spider_watch.sh` 看护；recorder 启动）；当日对齐清单（SHM write_count/latest age/seq 无意外 gap/dropped=0；
      PG `ticks`/`klines`/`quotes` 行数/新鲜度/字段抽查与旧语义一致；factor_maker/console/factor-research 读 PG 正常；
      recorder parquet/manifest/`_SUCCESS` 连续；收盘后 archive_daily canonical 产出 + 次日 `pg_retention` 无 `verify_failed`；
      外部只有一个连续 A 股拉取点（除 ex_monitor v1 例外）；WS 8080 不再有重连日志）；
      回滚（1 周内：停 recorder/新进程 → 还原旧 binary/config → `start.sh` → 验证 PG 写入；表结构未变）；
      1 周后清理（删备份/旧 push 残留/更新 inventory/docs）。
  - **T4 CI**：`.github/workflows/ci.yml` 更新 Python 测试步骤（安装 `duckdb` wheel 后运行
    `python3 -m unittest discover -s tests/python -p 'test_*.py' -v`），确保 M5+M7 Python 测试都在 CI 跑。
- **不做什么**：不改 `src/**`/`Cargo.*`/`python/trade_cn_shm.py`/`README.md`/`docs/a-online-track-c.md`（M6 并行 lane 占用）；
  不改 market_data 导出脚本/cron、不改 PG schema；不动 broker/THS/真钱/EC/ex_monitor；不部署/不改线上/cron（runbook 交 ops）。
- **禁止改动**：`src/**`、`tests/*.rs`、`Cargo.toml`、`Cargo.lock`、`docs/a-online-client.md`、`docs/a-online-frame-contract.md`、
  `docs/a-online-track-c.md`、`migrations/**`、`deploy/**`、其它仓、M1–M6 证据。

### 0.1 影响文件

- **影响文件**:
  - `scripts/trade_cn_book_recorder.py`
  - `tests/python/test_trade_cn_book_recorder.py`
  - `docs/a-online-recording.md`
  - `docs/a-online-switch.md`
  - `.github/workflows/ci.yml`

## 1. 任务要点（red → green）

- **red 先行**：先写 unittest（合成 SHM/注入帧→断言 parquet/manifest/sha/`_SUCCESS`/游标/保留）→ 失败；
  记录 red 后再交 todo green。
- **只读 SHM**：recorder 不写 `trade-cn-*.shm`、不改 `trade-cn-symbols.json`；不新增网络端口；不改 PG。
- **日界/幂等**：日期按东八区交易日；同日重启不重复行（cursor + seq 去重）；`--finalize-date` 可重入；
  只有所有 part 成功写入并校验 rows/sha 后才写 `_SUCCESS`。
- **体积/保留**：manifest/status 报告 rows/bytes；默认 retention 30 天；清理只删带 `_SUCCESS` 的过期目录。
- **列口径**：定点 `*_e8` 全程整数；`in_vol+out_vol=total_vol` 在帧侧契约已锁，recorder 原样落列；缺档 NULL/0 规则写入文档/测试。
- **duckdb 测试依赖**：测试可用 `duckdb`（CI 安装；本地已有）；不引 pyarrow。

## 2. 测试计划

- **测试命令**：`python3 -m unittest discover -s tests/python -p 'test_*.py' -v`
- **回归命令**：`python3 -m unittest discover -s tests/python -p 'test_*.py' -v`
- Python：`python3 -m unittest discover -s tests/python -p 'test_*.py' -v`（含 M5 shm client + M7 recorder）
- Rust 回归：`cargo test --locked --all-targets`、`cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`
- 脚本：`python3 -m py_compile scripts/trade_cn_book_recorder.py`

## 3. 验收标准

- [x] recorder 可从 SHM quote 环（含 `symbol_id=0` fallback）读取增量并写 zstd Parquet（列/五档/定点正确，duckdb 读回一致）。
- [x] 每日目录 `part-*.parquet` + `manifest.json`（rows/sha256/范围/symbols/schema）+ `_SUCCESS`（最后写，含 manifest sha）；
      重启游标续录/去重；日期切换 finalize；`--finalize-date`/`--prune` 行为与 fail-closed 正确。
- [x] 配置 JSON + 热更新（非法保留旧值+告警）；保留默认 30 天且只删 `_SUCCESS` 过期日；无网络/无端口/无 PG 写。
- [x] `docs/a-online-recording.md` 含字段/路径/体积估算/保留/运行方式/与 PG+日导口径对齐；
      `docs/a-online-switch.md` 含前置/部署/当日对齐/回滚/清理/停旧线清单（可直接给 ops）。
- [x] CI Python 步骤安装 duckdb 并跑 pytest/unittest 全绿；`scope_check(M7)` PASS；未改 M6 文件/未部署/未联网。

## 4. 证据要求

```text
evidence_run(command="python3 -m py_compile scripts/trade_cn_book_recorder.py")
evidence_run(command="python3 -m unittest discover -s tests/python -p 'test_*.py' -v")
evidence_run(command="cargo test --locked --all-targets")
```

## 5. 兼容性与回滚

- 纯新增脚本/测试/文档 + CI 步骤；不改运行时二进制/PG/旧路径；不部署前无线上影响。
  recorder 可随时停（新进程）；已写 parquet/manifest 保留可读；不影响 PG/下游。

## 6. 提交与交付

- lane：`a-online-recording`（M7）；test red → todo green → test verify → plan accept → commit_request。
- 与 M6 并行（影响文件不重叠）；合并后 ops 按 `docs/a-online-switch.md` 执行切换/回滚（开发完即切，无多日影子）。

## 验收记录

- 2026-12-15T11:27:26.540Z **通过** by plan — head 69d4f1f0 (dirty)
  - 依据: cargo test --locked --all-targets (exit 0)
  - 说明: plan 验收 M7：verify 证据 E5–E7 全绿（py_compile、unittest 28 tests、cargo test），测试 hash 与 handoff 一致，scope_check PASS；recorder/文档/CI 符合 TODO-M7 与 main 批准（5档录制/runbook）。

