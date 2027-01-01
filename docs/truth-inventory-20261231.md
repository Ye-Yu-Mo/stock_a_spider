# stock_a_spider 文档真源盘点（第一轮）

> **last_verified: 2027-01-01（M26 启动 seed 补 finalize 上一归期 bar + helper 抽取 docs-only 立项（TDD；P2；audit draw `20270101T125525Z-8ca548` FAIL-2；索引/清单同步）：代码基线 `65f72f43`（M24 merge；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` M1–M26 状态）；M25 文档基线收口（docs-only；audit draw `20270101T074029Z-0081fb` FAIL-1）历史原文保留；M24 已合并（P2 批次 1）/已收口；M23 代码基线校正（M16–M20 已合入，`813de0a`）历史原文保留不改；M22 权益新表 `public.equity_daily_env`（database `stock_a_spider` / schema `public`；OP-B `op-mybx7hkf-7b8b27` 2026-12-31 已建表，0 行）；其余正文快照日期 2026-12-31；docs-only）**
> 范围：本仓跟踪的 README / PLAN / TODO / docs 文档（docs-only；不改代码/测试/schema/DDL；未 ssh、未走 ops）。
> 执行：`plan@stock_a_spider`（M14，docs-only，`tdd: false`；item 242）；M15（docs-only；item 280）增补 `docs/index.md` 索引真源 + 权威/historical 文档头部标注（只改头部，正文未改）；M21（docs-only；audit item 341 FAIL-1）上下文对齐 HEAD-agnostic 口径 + 真源清单同步（PLAN v0.19→v0.20、M16–M21 TODO 行）；M22（docs-only；item 365）OP-B 已建表回执后的表命名校正（`public.equity_daily_env` / database `stock_a_spider`）；M23（docs-only；audit draw `20261231T223528Z-b03717` FAIL-1）代码基线校正为 `813de0a` + 校验命令同步（M16–M20 已合入）；M25（docs-only；audit draw `20270101T074029Z-0081fb` FAIL-1）代码基线同步为 `65f72f43`（M24 merge）+ `docs/index.md` §0 规则 10 收口 grep 断言 + 清单同步 M24/M25；M26（docs-only 立项；TDD；P2；audit draw `20270101T125525Z-8ca548` FAIL-2）重启旧 bar 补 finalize 立项 + `TODO-M26.md` 行 + 清单/交叉引用同步（PLAN v0.26）。
> **文档索引真源 = `docs/index.md`**（M15 新建：主题→权威文档→last_verified→owner + 文档规则）；本文件是其下的第一轮 file 级盘点记录。
> **重要**：本盘点只核验仓内文档/文件的相互一致性与仓内可查判据；**任何生产/线上事实（进程、cron、PG 行数、
> 索引/DDL 是否已执行、retention 水位等）本轮均未验证 → 一律标「待 ops 只读确认」**，不得当作已验证事实。

## 1. 文档真源清单（file → last_verified → 状态 → 权威指针）

状态取值：**current**（当前口径，可作为真源）/ **historical**（历史记录/已执行，仅作背景）/
**SUPERSEDED**（作废，禁止执行/不得引用为事实）。各行 `last_verified` 以表内该行日期为准（首轮盘点日期 2026-12-31，后续刷新见各行）。

| 文件 | last_verified | 状态 | 权威指针 / 说明 |
|---|---|---|---|
| `README.md` | 2027-01-01 | current（顶部 `last_verified` 块为 M14 新增、M21 由 main 同步 HEAD-agnostic；M22 权益新表命名校正 `public.equity_daily_env`（database `stock_a_spider`；OP-B 已建表）由 main 同步；M23 代码基线校正 `813de0a`（M18 修复；merge `67437b7`）由 main 同步；M24/M25 代码基线 `65f72f43`（M24 merge）+ PLAN v0.24 由 main 同步，commit 83f2d45；M26 立项后顶部块（PLAN v0.25→v0.26、M1–M26）待 main 用 Edit 同步；其余为部署/配置/历史说明） | 顶部块 → `PLAN.md` v0.26（M26 立项同步；README:5 由 main 同步 v0.26）、本清单、`docs/index.md`、`market_data/docs/equity-env-schema-20261230.md` §2；版本 `v0.7.0` 与 `Cargo.toml` 一致；结构树 M14 补齐 `lib.rs`/`symbol.rs`；线上部署/运行状态**待 ops 只读确认**；权益建表已有 OP-B 回执 `op-mybx7hkf-7b8b27`（2026-12-31T18:54:48Z exit 0：database `stock_a_spider` / schema `public` 建空表 `public.equity_daily_env`，14 列 / PK (trade_date, env_class, env_sub, market, account) / 2 CHECK / 0 行；旧表 `public.equity_daily` 未动 218 行；切写未执行） |
| `PLAN.md` | 2027-01-01 | current（v0.26；M26 启动 seed 补 finalize 上一归期 bar + helper 抽取立项（docs-only 立项；TDD；P2）+ v0.25 M25 文档基线收口（docs-only）+ v0.24 M24 收口（已合并 `65f72f43`）+ M23 代码基线校正（docs-only）+ M22 schema 命名校正（docs-only）+ M21 HEAD-agnostic 小修 + v0.19 M16–M20 立项） | 本仓计划真源；顶部带 HEAD-agnostic `last_verified: 2027-01-01`（代码基线 `65f72f43`（M24 merge；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验 `git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ 本文件 M1–M26 状态）；里程碑状态以 `mpt-workflow status` / TODO 工具为准（M1–M8、M11–M25 已验收/提交，其中 M10 planned 只读规划 v4、M26 planned/立项 TDD；M16–M20、M24 代码已合并；M21–M23、M25 docs-only） |
| `docs/index.md` | 2027-01-01 | current（**文档索引唯一真源**；M15 新建；M21 第 3 行/文档规则改 HEAD-agnostic + 索引同步；M22 权益新表命名/OP-B 建表回执同步；M23 代码基线校正 `813de0a` + §0 规则 6 示例 + 索引同步；M25 代码基线同步 `65f72f43` + §0 规则 10 收口 grep 断言 + 索引同步；M26 立项索引同步 + `PLAN.md` M1–M26 状态） | 主题→权威文档→`last_verified`→owner + 文档规则（PLAN 状态真源 / handoff 冻结 / evidence 机器写入 / 历史归档口径 / HEAD-agnostic last_verified / 只改真源 / SUPERSEDED / 收口只读 grep 断言）；本文档清单为其下的 file 级盘点 |
| `TODO-M14.md` | 2026-12-31 | historical（已验收/提交；M14 契约/验收记录） | `PLAN.md` § M14；本清单 |
| `TODO-M15.md` | 2026-12-31 | historical（已验收/提交；M15 契约/验收记录） | `PLAN.md` § M15；`docs/index.md` |
| `TODO-M16.md` … `TODO-M20.md` | 2027-01-01 | historical（已验收/已提交；audit item 309 P0/P1 TDD 修复） | `PLAN.md` § M16–M20；`docs/evidence/M16.jsonl`…`M20.jsonl`（已归档） |
| `TODO-M21.md` | 2027-01-01 | current（本轮 docs-only 小修：文档基准 HEAD-agnostic） | `PLAN.md` § M21；`docs/index.md` |
| `TODO-M22.md` | 2027-01-01 | current（docs-only：权益新表 schema 命名校正 `public.equity_daily_env`（database `stock_a_spider`）；OP-B 已建表） | `PLAN.md` § M22；`docs/index.md` |
| `TODO-M23.md` | 2027-01-01 | historical（已验收/提交；M23 docs-only：代码基线校正为 `813de0a`（M18 修复；merge `67437b7`）+ 校验命令；audit draw `20261231T223528Z-b03717` FAIL-1） | `PLAN.md` § M23；`docs/index.md` |
| `TODO-M24.md` | 2027-01-01 | historical（已验收/已提交/已合并 `65f72f43`；M24 P2 批次 1：finalized 去重裁剪 + seed 量基线同日校验 + WaitUntil 分段待机；TDD） | `PLAN.md` § M24；`docs/evidence/M24.jsonl` |
| `TODO-M25.md` | 2027-01-01 | current（本轮 docs-only：文档基线收口——代码基线同步为 `65f72f43`（M24 merge）+ 收口只读 grep 断言；audit draw `20270101T074029Z-0081fb` FAIL-1） | `PLAN.md` § M25；`docs/index.md` §0 规则 10 |
| `TODO-M26.md` | 2027-01-01 | current / planned（docs-only 立项；TDD；P2：重启跨分钟/跨日边界后旧 bar 补发 `finalized=true`（启动 seed 恢复未收口 bar）+ `valid_price`/`cn_day_start` helper 抽取；audit draw `20270101T125525Z-8ca548` FAIL-2；Proxy 21:0x CST handoff `msg_7d04adb4f5d2`；item 543 FAIL-2） | `PLAN.md` § M26；`docs/a-online-frame-contract.md:130-133`；cargo lane build.lock 目录票队列规则 + 21:05 CST 判死票口径见 `TODO-M26.md` §4 与 `PLAN.md` §6 第 17 条 |
| `docs/truth-inventory-20261231.md` | 2027-01-01 | current（本文件；M26 立项 `TODO-M26` 行 + 索引/PLAN 口径同步；M25 代码基线同步 `65f72f43` + M24/M25 行增补） | 第一轮真源清单；后续盘点续写本文件或新增日期版 |
| `docs/equity-daily-env-schema.md` | 2027-01-01 | **SUPERSEDED**（G18；历史/口径参考，M12 草案原文；M22 头部指针命名校正） | 权威 DDL/契约 = `market_data/docs/equity-env-schema-20261230.md` §2（方案 A 新表 `public.equity_daily_env`——database `stock_a_spider` / schema `public`；OP-B `op-mybx7hkf-7b8b27` 2026-12-31 已建表）+ `market_data/docs/equity-read-interface-20261230.md`；旧表 `public.equity_daily` 冻结只读、不 ALTER |
| `docs/sql/0003_equity_daily_env.sql` | 2027-01-01 | **SUPERSEDED**（G18；禁止执行；含 fail-closed `RAISE EXCEPTION` 安全门；M22 注释/指针命名校正，DDL 未改） | 同上；不进 `migrations/`；任何执行都属误操作。生产已建表 `public.equity_daily_env`（database `stock_a_spider` / schema `public`；OP-B `op-mybx7hkf-7b8b27` 2026-12-31T18:54:48Z exit 0：14 列 / PK (trade_date, env_class, env_sub, market, account) / 2 CHECK / 0 行；旧表 `public.equity_daily` 未动 218 行；切写未执行） |
| `docs/sql/0003_equity_daily_env_rollback.sql` | 2027-01-01 | **SUPERSEDED**（G18；禁止执行；含 fail-closed `RAISE EXCEPTION` 安全门；M22 注释/指针命名校正，DDL 未改） | 同上；方案 A 回滚见 `market_data/docs/equity-env-schema-20261230.md` §2（DROP `public.equity_daily_env` 草稿，默认不执行） |
| `docs/klines-tw-1m-index.md` | 2026-12-31 | current / 规划（M10 v4，**planned**；只读规划，未改 schema） | `PLAN.md` § M10；`docs/sql/0002_*`；索引 DDL 是否已执行、TW 1m `pg_retention` 清理是否正常**待 ops 只读确认**（12-15/12-16 过期日是否已删仍无日志证据，fail-closed） |
| `docs/sql/0002_klines_tw_1m_idx.sql` | 2026-12-31 | ACTIVE DRAFT（待 ops 低峰 `ops_request→批准→ops_apply`；本轮未执行） | `docs/klines-tw-1m-index.md` §7 / `PLAN.md` § M10；生产索引状态**待 ops 只读确认** |
| `docs/sql/0002_klines_tw_1m_idx_rollback.sql` | 2026-12-31 | ACTIVE（回滚/清理 INVALID 残留；本轮未执行） | 同上 |
| `docs/agent-questions.md` | 2026-12-31 | tracked、**本轮未改动**（历史/已关闭问答记录；plan 无写权限） | 最近改动 `7d4f8c7`；不纳入 M14 commit；问题状态以 workflow 问答板为准（本仓 M5/M6 问题均 closed） |
| `docs/a-online-frame-contract.md` | 2026-12-31 | current（Track C wire 契约 schema=1，2026-12-15 签核；§8 已知源差异；M15 头部加 `last_verified`） | kind/schema 唯一登记 `quant-core` `qc-dist`；实现 `src/frame.rs`；配套 `docs/a-online-client.md` |
| `docs/a-online-client.md` | 2026-12-31 | current（M5 Rust/Python 客户端用法；M15 头部加 `last_verified`） | `docs/a-online-frame-contract.md`；实现 `src/{frame,shm,symbol_table}.rs`、`python/trade_cn_shm.py` |
| `docs/a-online-track-c.md` | 2026-12-31 | current（Track C 设计与签核，M4；§10/§11 为接口实现状态记录；M15 头部加 `last_verified`） | `docs/a-online-frame-contract.md`；`PLAN.md` § M4–M7 |
| `docs/a-online-recording.md` | 2026-12-31 | current（M7 5 档录制器规格；M15 头部加 `last_verified`） | 实现 `scripts/trade_cn_book_recorder.py`；上线/运行状态**待 ops 只读确认** |
| `docs/a-online-inventory.md` | 2026-12-31 | historical（M4 只读盘点快照，基于 2026-12-10 inventory/文档；**不是当前线上事实**；M15 头部加状态行） | 现行设计 `docs/a-online-track-c.md`；线上事实以 `infra/inventory/` + ops 只读确认为准 |
| `docs/a-online-switch.md` | 2026-12-31 | historical（D103 切换/回滚 runbook，2026-12-15 编写；切换已于 12-16 验收，旧 1 周回滚窗已过；M15 头部加状态行） | 验收记录 `docs/a-online-activation.md` §5 / `PLAN.md` §6.7–6.8；当前运行与 OP-S3 清理状态**待 ops 只读确认** |
| `docs/a-online-activation.md` | 2026-12-31 | historical（M6 v3 失败复盘 + S1–S3 验收记录，含 12-22 M8 进展注记；M15 头部加状态行） | `PLAN.md` §6.7–6.8；后续 M8/M10 见 `PLAN.md` 对应章节 |
| `docs/a-online-s2-close-checklist.md` | 2026-12-31 | historical（2026-12-16 收盘后验收清单，已执行通过；M15 头部加状态行） | 验收记录 `docs/a-online-activation.md` §5（W1/W1b/W2 通过，`op-mxpt0che-7bcb92` 等） |
| `TODO-M1.md` … `TODO-M8.md` | 2026-12-31 | historical（已验收/提交里程碑的 TODO 记录） | `PLAN.md` §4 对应小节；状态以 `mpt-workflow status` 为准 |
| `TODO-M10.md` | 2026-12-31 | current / planned（M10 v4 只读规划；待 ops 执行/核实） | `PLAN.md` § M10；`docs/klines-tw-1m-index.md` v4 |
| `TODO-M11.md` / `TODO-M12.md` / `TODO-M13.md` | 2026-12-31 | historical（已验收/提交；M12 离线实现、M13 SUPERSEDED 标注） | `PLAN.md` § M11–M13；`docs/evidence/M11.jsonl`、`M12.jsonl`、`M13.jsonl` |
| `docs/milestones/M*/handoff.md` | 2026-12-31 | historical（机器生成 TDD handoff；M5–M8、M12） | 对应 `TODO-Mn.md` / `docs/evidence/Mn.jsonl`；不手工编辑 |
| `docs/evidence/M*.jsonl` | 2026-12-31 | historical（各里程碑机器记录证据；plan 只读，仅 `evidence_run` 写入） | 不手工编辑；对应 `TODO-Mn.md` |
| `CHANGELOG.md` | 2026-12-31 | current（版本历史；当前版本 `0.7.0`，最新条目 `[Unreleased] — M8 Part A`） | `Cargo.toml` `version = "0.7.0"`；发版流程以 main/用户 push + tag 为准 |

> 说明：本仓**文档索引真源 = `docs/index.md`**（M15 新建：主题→权威文档→`last_verified`→owner + 文档规则）；
> 本清单为其下的第一轮 file 级盘点记录；README 顶部块为运行入口摘要。本仓无 `docs/archive/`（历史文档原位标 historical/SUPERSEDED，不搬家）。
> `AGENTS.md` 为 mpt-workflow 本地生成/未跟踪文件，不在本清单范围。

## 2. README 关键断言核对（第一轮）

| README 断言 | 仓内核对（2026-12-31，docs-only） | 结论 |
|---|---|---|
| `当前版本：v0.7.0` | `Cargo.toml` `version = "0.7.0"` | 一致 |
| 配置表默认值（`poll_interval_secs=1`、`source_timeout_ms=800`、`cycle_timeout_ms=4000`、`periods=["1m","5m","1d"]`、`holidays=[]`、`legacy_retention_enabled=false`、`[shm] enabled=true`/`slot_count=4096`/`slot_size=2048`、`metrics_path="cycle_metrics.json"` 等） | `config.toml.example` | 一致（字段与默认值） |
| 环境变量覆盖表（`SPIDER_*`） | `config.toml.example` 头注释 | 一致 |
| 项目结构树 | `src/` 实际文件 | 本轮补齐遗漏的 `lib.rs`、`symbol.rs`（最小修正） |
| 旧 WS 推送/metrics 已移除；M8 起 `src/metrics.rs` 为新指标模块 | `PLAN.md` v0.7/v0.8、`README.md` M8 Part A 段（自洽） | 文档自洽；源码细节未在本轮逐行复核 |
| 实时行情统一帧（Quote 6/Tick 7/Bar 8，schema=1）与 SHM/PG 单写 | `docs/a-online-frame-contract.md`、`docs/a-online-client.md`、`PLAN.md` M5–M6 | 一致（文档级） |
| 部署目标 leaf `/home/jas/apps/stock_a_spider`、cron `spider_watch.sh`、PG 容器 `stock_a_spider_pg`、7 天热库清理归 `market_data` `pg_retention` | 本仓 `deploy/` 与文档 | **待 ops 只读确认**（本轮未 ssh/未走 ops） |
| `spider_watch.sh` 判据、阈值、状态文件、`holidays=[]` 限制 | `deploy/spider_watch.sh`、`deploy/test_watchdog.sh`（仓内文件存在） | 仓内文件在；线上 cron/行为**待 ops 只读确认** |
| 二进制无 `--version`、用 sha256 + 进程 + ticks 判据 | `README.md` 自身与 `PLAN.md` M1 | 文档级一致；线上 sha/进程**待 ops 只读确认** |

## 3. 未决 / 待 ops 只读确认（不声称已验证）

- 线上 spider 二进制 sha/进程、`spider_watch.sh` cron、`stock_a_spider_pg` 容器状态与 `ticks` 水位；
- PG 中 `public.equity_daily`（database `stock_a_spider`；旧表冻结只读；OP-B 回执基线 218 行）与 `public.equity_daily_env`（database `stock_a_spider` / schema `public`；OP-B `op-mybx7hkf-7b8b27` 2026-12-31T18:54:48Z exit 0 已建空表：14 列 / PK / 2 CHECK / 0 行）的建表与基线行数已有 ops 回执；仍待 ops 只读确认：后续行数/水位、writer/cron 切写状态（切写未执行）；
- `klines` TW 1m 部分覆盖索引（`idx_klines_tw_1m_ts_code`）是否已创建且 valid；TW 1m `pg_retention` 是否正常删除（12-15/12-16 过期日）；
- Track C 切换后的 OP-S3 清理（旧二进制/配置、旧线）是否完成；M7 recorder 当前运行状态；
- 以上均需 `ops@infra` 只读确认并回填 `infra/docs/evidence/OPS.jsonl` 后，再更新本清单。

## 4. 变更记录

- 2026-12-31：第一轮盘点（M14，docs-only；item 242）——`README.md` 顶部 `last_verified` 块 + 结构树最小修正 + 本清单 + `PLAN.md` v0.17 / `TODO-M14.md`；不改代码/测试/schema/DDL，不 ssh/不部署/不 push。
- 2026-12-31：M15 docs 真源收口（docs-only；item 280）——新建 `docs/index.md`（文档索引唯一真源：真源表 + 文档规则）；权威/现行文档头部加 `last_verified: 2026-12-31`（`PLAN.md`、`docs/a-online-frame-contract.md`、`a-online-client.md`、`a-online-track-c.md`、`a-online-recording.md`、`klines-tw-1m-index.md`；`README.md` M14 已有）；historical 文档头部加状态行（`a-online-inventory.md`、`a-online-switch.md`、`a-online-activation.md`、`a-online-s2-close-checklist.md`；`equity-daily-env-schema.md` + `docs/sql/0003_*` 已在 M13 标 SUPERSEDED）；本清单增补；`PLAN.md` v0.18 / `TODO-M15.md`；不删不搬文件、不改 `docs/evidence/*` 与 `docs/milestones/*`、不改代码/测试/schema/DDL，不 ssh/不部署/不 push。
- 2027-01-01：M21 文档基准 HEAD-agnostic 小修（docs-only；audit item 341 FAIL-1）——`docs/index.md` 第 3 行/文档规则、`PLAN.md` 头部去写死 canonical HEAD `79b7118`，统一「代码基线 `ebbd4c7`（M12 离线实现；`git show --stat 79b7118` 为 M14 docs-only）；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` 与 `PLAN.md` M1–M21 状态」；本清单增补 `TODO-M16..M21` 行与 README/PLAN/docs/index 口径；`README.md` 头部由 main 用 Edit 同步；不改代码/测试/schema/DDL、不动冻结 handoff/evidence、不 ssh/不部署/不 push。
- 2027-01-01：M22 权益新表 schema 命名校正（docs-only；item 365）——OP-B `op-mybx7hkf-7b8b27`（2026-12-31T18:54:48Z exit 0）已在 leaf PG database `stock_a_spider` / schema `public` 建空表 `public.equity_daily_env`（14 列 / PK (trade_date, env_class, env_sub, market, account) / 2 CHECK / 0 行；旧表 `public.equity_daily` 未动 218 行；切写未执行）；校正 `stock_a_spider.equity_daily_env` 误读（易当成 schema）为 `public.equity_daily_env`（database `stock_a_spider` / schema `public`）；同步 `docs/equity-daily-env-schema.md` 头部指针、`docs/sql/0003_*` 注释/指针（DDL 未改、fail-closed RAISE 门保留）、本清单、`docs/index.md`、`PLAN.md` v0.21；`README.md` 顶部块由 main 用 Edit 同步；不改代码/测试/DDL、不动既有 evidence/handoff、不 ssh/不部署/不 push。
- 2027-01-01：M23 代码基线校正（docs-only；audit draw `20261231T223528Z-b03717` FAIL-1）——`git log --oneline ebbd4c7..HEAD -- src tests Cargo.toml Cargo.lock` 实有 5 个代码里程碑合并（M16 `915224f`/`e8a6a68`、M17 `0663f6e`/`bea2351`、M18 `813de0a`/`67437b7`、M19 `cddd904`/`3af54d4`、M20 `2a27ff9`/`92409ad`），最新改码提交 `813de0a`（M18 修复；merge `67437b7`）；其后 `31adab8`/`dda4e1b`/`edfd1d1` docs-only，`git log --oneline 813de0a..HEAD -- src tests Cargo.toml Cargo.lock` 为空；统一口径「代码基线 `813de0a`（M18 修复；merge `67437b7`）；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` 状态」；同步 `docs/index.md`（第 3 行/§0 规则 6 示例/索引表）、本清单、`PLAN.md` v0.22；M21 历史原文保留不改；`README.md` 顶部块由 main 用 Edit 同步；不改代码/测试/DDL、不动既有 evidence/handoff、不 ssh/不部署/不 push。
- 2027-01-01：M24 收口（docs-only closeout；TDD 主体已由 lane 合并 `65f72f43`）——`PLAN.md` v0.24 标 M24 已验收/已提交/已合并（lane commits `88e10a9d` + `6986ae34`；approvals ap-mycjl3mu-ef38d3 + ap-mycjqgkv-a09578）+ 代码基线 `65f72f43`；`TODO-M24.md` 合并记录（D-3 重放去重不支持 / `next<=now→30s` / phase P2）；本清单随之在 M25 同步。
- 2027-01-01：M25 文档基线收口（docs-only；audit draw `20270101T074029Z-0081fb` FAIL-1）——`README.md:3` 已由 main 更新为 `65f72f43`/PLAN v0.24（commit 83f2d45），但 `docs/index.md:3` 仍写 `813de0a`（M18 修复；merge `67437b7`）与 `PLAN.md` M1–M23 状态，且缺收口只读 grep 断言；本 M 同步 `docs/index.md:3` 为「代码基线 `65f72f43`（M24 merge；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` M1–M25 状态」+ §0 规则 6 M24 注记 + 新增 §0 规则 10（收口自检只读 grep 断言：三处 README:3/docs/index:3/PLAN:3 基线一致且等于 `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`；经 lane merge 合入时 plain 命令取到 lane 内提交 `88e10a9`，main 基线是 merge `65f72f43`，故带 `--first-parent`）；同步本清单（README/PLAN/docs/index/TODO-M24/TODO-M25 行）、`PLAN.md` v0.25；M21/M23/M24 历史原文保留不改（加 M25 注记：M24 合并后基线 `65f72f43`）；`README.md` 不在 plan ACL，未改（main 已于 83f2d45 同步）；`git log --oneline 65f72f43..HEAD -- src tests Cargo.toml Cargo.lock` 为空；不改代码/测试/DDL、不动冻结 handoff/既有 evidence 行、不 ssh/不部署/不 push。
- 2027-01-01：M26 立项（docs-only；TDD；P2；broker-main 定时审核 draw `20270101T125525Z-8ca548` FAIL-2；Proxy 21:0x CST handoff `msg_7d04adb4f5d2`；item 543 FAIL-2）——事实：重启跨分钟/跨日边界后旧 bar 只留 `finalized=false`、永不发 `finalized=true` 帧（`src/db.rs:302-305` 启动 seed 只装载 `record.ts == 当前 bar`；`src/kline.rs:162-198` feed / `src/pipeline.rs:314-326` finalize_day 只作用内存聚合器；`src/scheduler.rs:29,49,67-69` `last_finalize_day` 仅内存；PG 不丢行；违 `docs/a-online-frame-contract.md:130-133`）；方案 A 推荐：启动 `seed_at(now)` 对 PG 最新 stale 行（`ts < bar_start_for(period, now)`）补发一次 `finalized=true`（值取 PG 现有行；只读 PG 不写 PG；当前行 guard 跳过已 rollover 上一 bar；同进程/同 epoch 去重；跨 epoch 每启动每 `(symbol, period)` 至多 1 帧重述；多日缺失只补最新一行不造行），备选 B 仅文档化（不推荐）；顺带抽 `valid_price` 三处重复谓词 + `cn_day_start_for_date`（main `day_start_epoch_ms` 复用，行为零变化）；产物 `TODO-M26.md` + `PLAN.md` v0.26（M26 行/节/§5/§6/§7 + M1–M26 状态）+ 索引/本清单同步 + cargo lane build.lock 目录票队列规则与 21:05 CST 判死票口径（`TODO-M26.md` §4、`PLAN.md` §6 第 17 条）；`README.md` 顶部块（PLAN v0.25→v0.26、M26）由 main 用 Edit 同步；不改代码/测试/DDL/schema/帧格式/config/CLI/equity，不动冻结 handoff/既有 evidence 行，不 ssh/不部署/不 push；不影响已发结论、不阻 01-04 GO。
