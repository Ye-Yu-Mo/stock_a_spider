# stock_a_spider 文档真源索引（Truth-Source Index）

> **last_verified: 2027-01-01**（代码基线 `65f72f43`（M24 merge；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` M1–M26 状态；M26 启动 seed 补 finalize 上一归期 bar + `valid_price`/`cn_day_start` helper 抽取立项（TDD；P2；docs-only 立项，audit draw `20270101T125525Z-8ca548` FAIL-2；不影响已发结论、不阻 01-04 GO）+ 索引同步；M25 文档基线收口（docs-only，audit draw `20270101T074029Z-0081fb` FAIL-1）：基线同步为 `65f72f43` + §0 规则 10 收口 grep 断言 + 索引同步；M24 已合并（P2 批次 1）；M23 代码基线校正（M16–M20 已合入）+ 索引同步；M22 权益新表命名校正 `public.equity_daily_env`（database `stock_a_spider`；OP-B 已建表）+ 索引同步；M21 小修：去写死 canonical HEAD + 索引核对：全部链接目标存在；本页只核对文档路径/状态，不改各文档正文语义） · owner: `plan@stock_a_spider`
> 本页是 `stock_a_spider` 仓的**文档索引唯一真源**（主题 → 权威文档 → `last_verified` → owner）；新增/修改权威文档必须同步本页。
> 事实优先级：**代码 / git / 线上实测 > 本页与各权威文档**；生产/线上事实本仓未验证的一律标「待 ops 只读确认」，不得写成已验证事实。

## 0. 文档规则（真源口径）

1. **PLAN 里程碑状态真源**：`PLAN.md`（里程碑表 / § 与变更记录；状态只由 mpt-workflow `milestone_*` 工具维护，**不手改状态行**）；每个里程碑的契约/验收记录在 `TODO-M<M>.md`，状态以 `mpt-workflow status` 为准。
2. **文档索引真源**：`docs/index.md`（本页）。主题 → 权威文档 → `last_verified` → owner；重复/过时文档原位文首标 `SUPERSEDED`（指向现行真源）或标 `historical`，不删除历史/审计记录。
3. **handoff 冻结证据**：`docs/milestones/<M>/handoff.md`（TDD red 冻结测试文件 sha256；mpt 工具生成，**不手改、不改写**）。
4. **evidence 机器写入**：`docs/evidence/M<M>.jsonl` 仅由 `evidence_run` 追加（**不手写、不改历史行**）。
5. **历史归档口径**：历史设计/验收/盘点文档是**历史与审计记录**（保留原文，不按当前实现重新验证）；被替代的旧方案原位文首标 SUPERSEDED → 现行真源；已验收/提交的 `TODO-M*.md` 只在索引标 historical，不逐个改；**不删历史/审计记录、不物理搬家**（保留 git history 引用与 evidence 路径），本仓不建 `docs/archive/`。
6. **`last_verified`**：新增/修改权威文档头部必须带 `last_verified: YYYY-MM-DD`（**实际核实日期，不编造**）；仅索引核对、不改正文时，索引日期为核对日，文档自身内容日期保留；口径必须 **HEAD-agnostic**：写**代码基线** SHA（示例：`813de0a`（M18 修复；merge `67437b7`））+ 「其后仅 docs-only 提交，HEAD 以 `git log -1` 为准」+ 校验方式（`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` 状态），**不写死 canonical HEAD**；M16–M20 合并后基线更新为 `813de0a`，见 M22/M23 注记（M21 历史原文写 `ebbd4c7` 为当时事实，保留不改）；M24 合并后基线更新为 `65f72f43`，见 M25 注记（M23 历史原文写 `813de0a` 为当时事实，保留不改）。
7. **只改真源，不新增平行文档**：同一主题先改权威文档并同步本页；新增文档必须在本页登记 owner/状态。
8. **过时文档**：标 `SUPERSEDED` 并指向现行真源；禁止执行/不得引用为事实。
9. **源码/配置编辑硬规则**（根 `CLAUDE.md` §6.15）：只用 Claude Code `Edit` / `apply_patch` / 可审查补丁；禁止 `sed -i`/`awk`/python heredoc/重定向回写；提交前查 `git diff`。
10. **收口自检只读 grep 断言（M25，2027-01-01；audit draw `20270101T074029Z-0081fb` FAIL-1）**：收口时对三处（`README.md:3`、`docs/index.md:3`、`PLAN.md:3`）做只读 grep 断言——三处代码基线必须一致，且等于 main 第一父链上最近非 docs-only 提交 sha：`git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`（经 lane merge 合入的代码，plain `git log -1 --format=%h -- src tests Cargo.toml Cargo.lock` 会取到 lane 内非合并提交，如 M24 为 `88e10a9`，而 main 上的代码基线是 merge `65f72f43`，故必须带 `--first-parent`；取 7 位前缀与三处文档的 8 位 sha 前缀比较）；收口时 grep 核验并落 `evidence_run`，不一致则阻断收口并回填；命令见 `TODO-M25.md` §3 与 `docs/evidence/M25.jsonl`。

## 1. 当前真源（current / planned）

| 主题 | 权威文档 | last_verified | owner | 状态 / 说明 |
|---|---|---|---|---|
| 仓库总览 / 职责 / 配置 / 部署入口 | [`README.md`](../README.md) | 2027-01-01（M14 加顶部 `last_verified` 块；M15 索引核对；M21 头部由 main 同步 HEAD-agnostic；M22 权益新表命名校正由 main 同步；M23 代码基线校正 `813de0a` 由 main 同步；M24/M25 代码基线 `65f72f43`（M24 merge）+ PLAN v0.24 由 main 同步，commit 83f2d45） | plan@stock_a_spider | current；线上部署/运行状态**待 ops 只读确认** |
| 里程碑状态 / 路线 / 变更记录（唯一真源） | [`PLAN.md`](../PLAN.md) | 2027-01-01（v0.26，M26 启动 seed 补 finalize 上一归期 bar + helper 抽取立项（docs-only 立项；TDD；P2）；v0.25 M25 文档基线收口：代码基线 `65f72f43`（M24 merge）+ §0 规则 10 收口 grep 断言；v0.24 M24 收口（已合并 `65f72f43`）；v0.23 M24 立项；v0.22 M23 代码基线校正为 `813de0a`（M18 修复；merge `67437b7`）；v0.21 M22 schema 命名校正（docs-only）；v0.20 M21 HEAD-agnostic 小修；v0.19 M16–M20 立项） | plan@stock_a_spider | current；状态以 `mpt-workflow status` 为准 |
| 文档索引 / 规则（唯一真源，本页） | [`docs/index.md`](index.md) | 2027-01-01（M26 立项索引同步 + `PLAN.md` M1–M26 状态；M25 代码基线同步 `65f72f43` + §0 规则 10 收口 grep 断言 + 索引同步；M24/M23 代码基线校正 `813de0a` + §0 规则 6 示例 + 索引同步；M22 权益新表命名/OP-B 建表回执同步；M21 HEAD-agnostic 对齐 + 索引同步；M15 新建） | plan@stock_a_spider | current |
| 文档真源盘点（第一轮） | [`docs/truth-inventory-20261231.md`](truth-inventory-20261231.md) | 2027-01-01（M26 立项 `TODO-M26` 行 + 索引/PLAN 口径同步；M25 代码基线同步 `65f72f43` + `TODO-M24`/`TODO-M25` 行；M23 代码基线校正 `813de0a` 增补；M22 权益命名/OP-B 建表回执增补；M21 增补 README/PLAN/docs/index 口径） | plan@stock_a_spider | current；file → last_verified → 状态 → 权威指针；生产状态「待 ops 只读确认」（OP-B 建表回执除外） |
| Track C 统一帧 wire 契约（schema=1；kind 6/7/8） | [`docs/a-online-frame-contract.md`](a-online-frame-contract.md) | 2026-12-31（M15 头部标注；正文 2026-12-15 签核） | plan@stock_a_spider | current；kind/schema 唯一登记在 `quant-core` `qc-dist`；实现 `src/frame.rs` |
| 统一帧 / 本地 SHM 客户端用法（Rust / Python） | [`docs/a-online-client.md`](a-online-client.md) | 2026-12-31（M15 头部标注；M5） | plan@stock_a_spider | current；实现 `src/{frame,shm,symbol_table}.rs`、`python/trade_cn_shm.py` |
| Track C 设计 / 签核（内网单源 + SHM + 录制） | [`docs/a-online-track-c.md`](a-online-track-c.md) | 2026-12-31（M15 头部标注；M4） | plan@stock_a_spider | current；§10/§11 为接口实现状态记录 |
| A 股 5 档盘口每日录制规格（M7） | [`docs/a-online-recording.md`](a-online-recording.md) | 2026-12-31（M15 头部标注；M7） | plan@stock_a_spider | current；实现 `scripts/trade_cn_book_recorder.py`；运行状态**待 ops 只读确认** |
| `klines` TW 1m 索引规划（M10 v4，planned）+ TW 1m `pg_retention` 核实 | [`docs/klines-tw-1m-index.md`](klines-tw-1m-index.md) | 2026-12-31（M15 头部标注；正文 2026-12-24 v4） | plan@stock_a_spider | current / planned（只读规划，未改 schema）；索引/retention 生产状态**待 ops 只读确认** |
| 索引 DDL 草案（ACTIVE DRAFT） | [`docs/sql/0002_klines_tw_1m_idx.sql`](sql/0002_klines_tw_1m_idx.sql) / [`_rollback.sql`](sql/0002_klines_tw_1m_idx_rollback.sql) | 2026-12-31（M15 索引核对；内容 2026-12-24 v4） | plan@stock_a_spider | ACTIVE DRAFT；待 ops@infra 低峰 `ops_request → 批准 → ops_apply`；本轮未执行；不进 `migrations/` |
| 权益 DDL / 读契约（跨仓权威；方案 A 新表 `public.equity_daily_env`——database `stock_a_spider` / schema `public`） | [`market_data/docs/equity-env-schema-20261230.md` §2](../../market_data/docs/equity-env-schema-20261230.md) + [`equity-read-interface-20261230.md`](../../market_data/docs/equity-read-interface-20261230.md) | 2027-01-01（M22 命名/OP-B 建表回执同步；源属 market_data；跨仓链接） | plan@market_data / main@data | 跨仓权威；旧表 `public.equity_daily` 冻结只读、不 ALTER；OP-B `op-mybx7hkf-7b8b27`（2026-12-31T18:54:48Z exit 0）已建空表 `public.equity_daily_env`（14 列 / PK (trade_date, env_class, env_sub, market, account) / 2 CHECK / 0 行；旧表未动 218 行）；切写/writer 未部署（待 ops） |
| 当前里程碑契约 / 验收记录（M26 重启旧 bar 补 finalize 立项 TDD；M25 docs-only 文档基线收口；M24 P2 批次 1 TDD；M23 docs-only 代码基线校正；M22 docs-only；M16–M20 TDD；M21 docs-only） | [`TODO-M26.md`](../TODO-M26.md)、[`TODO-M25.md`](../TODO-M25.md)、[`TODO-M24.md`](../TODO-M24.md)、[`TODO-M23.md`](../TODO-M23.md)、[`TODO-M22.md`](../TODO-M22.md)、[`TODO-M21.md`](../TODO-M21.md)、[`TODO-M16.md`](../TODO-M16.md) … [`TODO-M20.md`](../TODO-M20.md) | 2027-01-01（M26 本轮 docs-only 立项（planned）；M25 docs-only；M24 已验收/已提交/已合并） | plan@stock_a_spider | current；状态以 `mpt-workflow status` 为准 |
| 当前规划中里程碑（M10 planned；M26 planned/立项 TDD） | [`TODO-M10.md`](../TODO-M10.md)、[`TODO-M26.md`](../TODO-M26.md) | 2027-01-01（M26 立项；M10 2026-12-31 M15 索引核对；内容 2026-12-24） | plan@stock_a_spider | planned / current（M10 待 ops 执行/核实；M26 待 test/todo 实现 lane） |
| 版本历史 | [`CHANGELOG.md`](../CHANGELOG.md) | 2026-12-31（M15 索引核对；当前版本 `0.7.0`） | plan@stock_a_spider | current |
| TDD handoff 冻结证据 | [`docs/milestones/`](milestones/)（M5–M8、M12） | — | mpt tools | 机器生成，**不手改** |
| 里程碑证据日志 | [`docs/evidence/`](evidence/)（`M*.jsonl`） | — | evidence_run | 机器写入，**不手改** |
| 流程问答记录（mpt board） | [`docs/agent-questions.md`](agent-questions.md) | 2026-12-31（M15 未改；plan 只读） | mpt-workflow | 流程记录，不作事实索引；问题状态以 workflow 问答板为准 |

## 2. 历史 / SUPERSEDED（原位标注，保留供审计；不得引用为现行事实）

| 文件 | 状态（头部已标） | 现行真源 / 说明 |
|---|---|---|
| [`docs/a-online-inventory.md`](a-online-inventory.md) | **historical**（M4 只读盘点快照，基于 2026-12-10 inventory/文档；不是当前线上事实） | 现行设计 `docs/a-online-track-c.md`；线上事实以 `infra/inventory/` + ops 只读确认为准 |
| [`docs/a-online-switch.md`](a-online-switch.md) | **historical**（D103 切换/回滚 runbook，2026-12-15；切换已于 12-16 验收，旧 1 周回滚窗已过） | 验收记录 `docs/a-online-activation.md` §5 / `PLAN.md` §6.7–6.8；当前运行与 OP-S3 清理状态待 ops 只读确认 |
| [`docs/a-online-activation.md`](a-online-activation.md) | **historical**（M6 v3 失败复盘 + S1–S3 验收记录，含 12-22 M8 进展注记） | `PLAN.md` §6.7–6.8；后续 M8/M10 见 `PLAN.md` 对应章节 |
| [`docs/a-online-s2-close-checklist.md`](a-online-s2-close-checklist.md) | **historical**（2026-12-16 收盘后验收清单，已执行通过） | 验收记录 `docs/a-online-activation.md` §5（W1/W1b/W2 通过） |
| [`docs/equity-daily-env-schema.md`](equity-daily-env-schema.md) | **SUPERSEDED**（G18，2026-12-31；M12 草案原文，禁止执行其 S1/ALTER 方案；M22 头部指针命名校正） | 权威 = `market_data/docs/equity-env-schema-20261230.md` §2（方案 A 新表 `public.equity_daily_env`——database `stock_a_spider` / schema `public`；OP-B 已建表）+ `equity-read-interface-20261230.md`；旧表 `public.equity_daily` 冻结只读、不 ALTER |
| [`docs/sql/0003_equity_daily_env.sql`](sql/0003_equity_daily_env.sql) / [`_rollback.sql`](sql/0003_equity_daily_env_rollback.sql) | **SUPERSEDED**（G18，禁止执行；含 fail-closed `RAISE EXCEPTION` 安全门；不进 `migrations/`；M22 注释/指针命名校正，DDL 未改） | 同上；回滚见 `market_data/docs/equity-env-schema-20261230.md` |
| `TODO-M1.md` … `TODO-M8.md`、`TODO-M11.md` … `TODO-M15.md` | historical（已验收/提交里程碑的契约/验收记录；只在本页标注，不逐个改） | `PLAN.md` 对应小节；状态以 `mpt-workflow status` 为准 |
| `TODO-M24.md` | historical（已验收/已提交/已合并 `65f72f43`；P2 批次 1 契约/验收记录；只在本页标注，不改正文） | `PLAN.md` § M24；`docs/evidence/M24.jsonl` |

## 3. 待 ops 只读确认（本仓未验证，不声称）

线上 spider 二进制 sha/进程、`spider_watch.sh` cron、`stock_a_spider_pg` 容器与 ticks 水位；PG `public.equity_daily` / `public.equity_daily_env` 的建表与基线行数已有 OP-B `op-mybx7hkf-7b8b27` 回执（database `stock_a_spider` / schema `public`；旧表 218 行未动、新表 0 行），writer/切写/后续行数仍待 ops 只读确认；`idx_klines_tw_1m_ts_code` 是否已建且 valid、TW 1m `pg_retention` 清理是否正常；Track C 切换后 OP-S3 清理与 M7 recorder 运行状态 —— 明细见 `docs/truth-inventory-20261231.md` §3；需 `ops@infra` 只读确认后回填 `infra/docs/evidence/OPS.jsonl` 再更新本页。

## 4. 变更记录

- 2026-12-31：M15 新建本页（docs-only；item 280）——一页真源表 + 文档规则段；权威/现行文档头部加 `last_verified: 2026-12-31`；historical 文档头部加状态行；`docs/truth-inventory-20261231.md` 增补；不改代码/测试/schema/DDL，不删不搬文件，不 ssh/不部署/不 push。
- 2027-01-01：M21（docs-only；audit item 341 FAIL-1）——第 3 行与文档规则去写死 canonical HEAD `79b7118`，改 HEAD-agnostic（代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` 与 `PLAN.md` M1–M21 状态）；索引表同步 README/PLAN/本页/truth-inventory/M16–M21 TODO；不改代码/测试/schema/DDL，不动冻结 handoff/evidence，不 ssh/不部署/不 push。
- 2027-01-01：M22（docs-only；item 365）——权益新表 schema 命名校正：OP-B `op-mybx7hkf-7b8b27`（2026-12-31T18:54:48Z exit 0）已在 database `stock_a_spider` / schema `public` 建空表 `public.equity_daily_env`（14 列 / PK / 2 CHECK / 0 行；旧表 `public.equity_daily` 未动 218 行）；索引表同步 README/PLAN/本页/truth-inventory/SUPERSEDED 表与待 ops 清单（`stock_a_spider.equity_daily_env` → `public.equity_daily_env`（database `stock_a_spider`））；不改代码/测试/DDL，不动冻结 handoff/evidence，不 ssh/不部署/不 push。
- 2027-01-01：M23（docs-only；audit draw `20261231T223528Z-b03717` FAIL-1）——代码基线校正为 `813de0a`（M18 修复；merge `67437b7`；M16–M20 已合入；`git log --oneline 813de0a..HEAD -- src tests Cargo.toml Cargo.lock` 为空）；第 3 行与 §0 规则 6 加示例 + 校验命令（`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` 状态）；索引表同步 README/PLAN/本页/truth-inventory/`TODO-M23.md`；M21 历史原文保留不改；`README.md` 由 main 用 Edit 同步；不改代码/测试/DDL，不动冻结 handoff/evidence，不 ssh/不部署/不 push。
- 2027-01-01：M25（docs-only；audit draw `20270101T074029Z-0081fb` FAIL-1）——代码基线同步为 `65f72f43`（M24 merge；`git log --oneline 65f72f43..HEAD -- src tests Cargo.toml Cargo.lock` 为空）；第 3 行改「代码基线 `65f72f43`（M24 merge；…）+ `PLAN.md` M1–M25 状态」；§0 规则 6 加 M24 注记 + 新增规则 10「收口自检只读 grep 断言」（三处基线一致且等于 `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`）；索引表同步 README/PLAN/本页/truth-inventory/`TODO-M25.md`；`PLAN.md` v0.25 + M25 行/节 + `TODO-M25.md`；`README.md` 已由 main 于 83f2d45 同步（plan 只读核对、不改）；不改代码/测试/DDL，不动冻结 handoff/既有 evidence 行，不 ssh/不部署/不 push。
- 2027-01-01：M26（docs-only 立项；TDD；P2；audit draw `20270101T125525Z-8ca548` FAIL-2；Proxy 21:0x CST handoff `msg_7d04adb4f5d2`；item 543 FAIL-2）——重启跨分钟/跨日边界后旧 bar 只留 `finalized=false`、永不发 `finalized=true` 帧（`src/db.rs:302-305` 只 seed 当前 bar；feed/finalize_day 只作用内存聚合器；`scheduler.last_finalize_day` 仅内存；PG 不丢行；违 `docs/a-online-frame-contract.md:130-133`）；立项方案 A（推荐）：启动 `seed_at` 对 PG 最新 stale 行补发一次 `finalized=true`（只读 PG 不写 PG；当前行 guard；同进程/同 epoch 去重；跨 epoch 每启动 ≤1 帧重述；多日缺失只补最新一行）+ 备选 B 仅文档化（不推荐）+ `valid_price`/`cn_day_start_for_date` helper 抽取；`TODO-M26.md`、`PLAN.md` v0.26（M26 行/节/§5/§6/§7 + `PLAN.md` M1–M26 状态）、本页第 3 行/索引表/本记录、`docs/truth-inventory-20261231.md` 同步；cargo lane build.lock 目录票队列规则 + 21:05 CST 判死票口径记入 `TODO-M26.md` §4/PLAN §6；`README.md` 顶部块（PLAN v0.25→v0.26、M26）由 main 用 Edit 同步（plan ACL 不可写）；不改代码/测试/DDL/schema/帧格式/config/CLI/equity，不动冻结 handoff/既有 evidence 行，不 ssh/不部署/不 push；不影响已发结论、不阻 01-04 GO。
