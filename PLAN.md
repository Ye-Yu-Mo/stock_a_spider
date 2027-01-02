# PLAN: stock_a_spider — A 股实时行情抓取

> last_verified: 2027-01-02（v0.29；M27 收口：已验收/已提交/已合并 `1554e91e`（lane commit `b9e1d026` + approval `ap-myehfx1z-75ee3d` + Q docs `b2ad2e2`；受验 `79ea310a`；E1 red rc=101 → E6 lane verify exit=0 → E7 canonical 复跑 exit=0；Q-stock_a_spider-001=A；lane_merge local 首试缺字面回归命令被拒→main --force 放行并在 TODO §4 补字面回归命令）+ M27 立项：紧急·CI 红修复——`pipeline_integration` stale_quote 测试对齐 M26 §3.2 契约（最小测试适配；Q-stock_a_spider-001=A；测试-only；`tdd: false`；Proxy item 591 / 用户报告；CI runs 53302633153 @20a32d6、53302707047 @8ce6aaf 仅 PostgreSQL job `Pipeline integration test` 失败 `tests/pipeline_integration.rs:293` `write_count(Bar)` left:1 right:0；本地 PG 已复现；docs-only 立项）+ M26 收口（已验收/已提交/已合并 `f3df3024`；lane commit `9b41da61` + TODO docs `970dd28d`；E7/E8 red exit101 → E10/E11 green → E12 §4 回归 exit 0 REGRESSION_OK / E13 4 passed / E14 PG 7 passed；Q-stock_a_spider-M26-001 答 A 测试文件级 allow 重冻结；§4 产物 mtime gate 修正））+ M26 启动 seed 补 finalize 上一归期 bar + `valid_price`/`cn_day_start` helper 抽取立项（TDD；P2；audit draw `20270101T125525Z-8ca548` FAIL-2；docs-only 立项）+ M25 文档基线收口（docs-only，audit draw `20270101T074029Z-0081fb` FAIL-1）——代码基线 `1554e91`（M27 merge；M26 merge 为 `f3df3024`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ 本文件 M1–M27 状态）+ 收口只读 grep 断言（`docs/index.md` §0 规则 10）；M24 P2 批次 1 已验收/已提交/已合并 `65f72f43`（lane commit `88e10a9d` + gate 修复 `6986ae34`）+ M23 代码基线校正为 `813de0a`（M18 修复；merge `67437b7`；M16–M20 已合入）+ M22 权益新表 schema 命名校正（docs-only，OP-B 已建表 `public.equity_daily_env`）+ M21 文档基准 HEAD-agnostic 小修；生产/线上状态未验证的一律「待 ops 只读确认」）
> v0.27 / M26 收口（TDD lane 已验收/已提交/已合并 `f3df3024`；2027-01-02）——lane commit `9b41da61324b34aedb5208375f95848a3bba42ce`（10 files +1219/-41；approval `ap-myefgph9-08f050`）+ canonical TODO docs `970dd28d67b225e3e366aba0c665831ddda4c450`（approval `ap-myef4z1k-66da30`）→ main P12 `lane_merge local` merge `f3df3024`（回归 exit 0；lane `stock_a_spider-M26-6bf8a6` released）；证据 E7（非 PG red exit101 E0432）/E8（PG red exit101 5 failed 2 passed）→ E10（PG 7/7）/E11（all-targets）→ E12（§4 回归 exit 0 REGRESSION_OK）/E13（4 passed）/E14（PG 7 passed）；Q-stock_a_spider-M26-001 答 A：test 文件级 allow(clippy::too_many_arguments)（tests/startup_finalize_recovery.rs sha aa5df866→830741aa；plan handoff_note 接受 drift 重冻结）；收口注记写入 `docs/a-online-frame-contract.md` §3.2（跨 epoch 重述边界 + current 行 guard + 同 epoch 去重）；§4 产物 mtime gate 修正为 `debug/build/stock_a_spider/*/out` 与 `debug/deps` 双路径；未 push/未部署/未 ssh。
> v0.28 / 新增 M27（紧急·CI 红修复——`pipeline_integration` stale_quote 测试对齐 M26 §3.2 契约；最小测试适配；Q-stock_a_spider-001=A；测试-only；`tdd: false`；Proxy item 591 / 用户报告；2027-01-02 docs-only 立项）——
> 事实：GitHub CI run 53302633153 @20a32d6 / run 53302707047 @8ce6aaf 仅 PostgreSQL job `Pipeline integration test`（`cargo test --locked --test pipeline_integration -- --ignored --test-threads=1`）失败：`stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames` panicked at `tests/pipeline_integration.rs:293` `write_count(Bar)` left:1 right:0（本地 PG `stock_a_spider_m6_test` 复现 rc=101/同行同值；同文件另一用例 passed）。
> 根因：M26（`9b41da6` / merge `f3df3024`）`seed_at` 对 PG 昨日 D1 stale bar 补发 1 帧 `finalized=true`（已验收契约 `docs/a-online-frame-contract.md` §3.2：「跨日重启无 current 行时前一日最新 D1/最后 M1 各补发 1 帧；跨 epoch 每启动 ≤1 帧重述」；M26 冻结测试 `b_cross_day_restart_finalizes_previous_day_d1_and_last_m1` 显式断言同场景 2 帧）；stale_quote 的累计 `write_count(Bar)==0` 是 M26 前旧期望，二者逻辑互斥；PG `klines` 无 finalized 列，无干净代码判据可区分已收/未收昨日 D1。M26 验收只跑 `--all-targets`（`#[ignore]` 用例未跑）故遗漏。
> 方案（Q-stock_a_spider-001=A，main@data 裁定）：最小测试适配 `tests/pipeline_integration.rs`（不改 `src/**`/不改 M26 契约/不加 allow/不放松断言）：① seed 后断言恰 1 帧 finalized D1 重述（`bar_start_ms=prev_day_start`、`close=3.20`、`volume=999`、`seq=1`、Quote/Tick 帧=0）；② stale cycle 增量 0 帧（write_count/bar seq）、PG ticks/quotes=0、已收盘 D1 volume 仍 999；③ fresh cycle 新增 Quote/Tick/Bar 各 1、今日 klines 行=1、Bar 累计=2；④ 记录旧/新 sha256+diff；⑤ 完整 PG integration（`db_integration` + `pipeline_integration` 全量 `--ignored --test-threads=1`）+ `--all-targets` + fmt + clippy + `git diff --check` 全 rc0；⑥ lane commit → main `lane_merge` → 收口 docs → data-main 批准 push → GitHub CI success。
> 测试（实现时）：`tests/pipeline_integration.rs`（仅 stale_quote 用例）；影响文件 `tests/pipeline_integration.rs`、`docs/a-online-frame-contract.md`（收口注记）、`TODO-M27.md`、`PLAN.md`、`docs/index.md`、`docs/truth-inventory-20261231.md`；不改 DDL/schema/帧 schema=1/config/CLI/equity；不部署/不 ssh/不 push（push 由 main 按规则执行）；不阻 01-04 GO。
> v0.26 / 新增 M26（启动 seed 补 finalize 上一归期 bar；TDD lane；P2；broker-main 定时审核 draw `20270101T125525Z-8ca548` **FAIL-2**，Proxy 21:0x CST handoff `msg_7d04adb4f5d2`；item 543 FAIL-2；docs-only 立项，不影响已发结论、不阻 01-04 GO）——
> 缺口：重启跨分钟/跨日边界后旧 bar 只留 `finalized=false`、永不发 `finalized=true` 帧（`src/db.rs:302-305` 启动 seed 只装载 `record.ts == 当前 bar`；`src/kline.rs:162-198` feed rollover 只作用内存聚合器；`src/pipeline.rs:314-326` finalize_day 只收内存 bar；`src/scheduler.rs:29,49,67-69` `last_finalize_day` 仅内存；PG 不丢行，影响 SHM 封口帧/下游；违 `docs/a-online-frame-contract.md:130-133`）。
> 方案 A（推荐）：启动 `seed_at(now)` 时对 PG 中上一归期 stale bar（`ts < bar_start_for(period, now)`）补发 `finalized=true`（只读 PG、不改 DDL/schema；当前行 guard 跳过已 rollover 的上一 bar；同进程/同 epoch 去重；跨 epoch 每启动至多 1 帧重述）；附 `valid_price`/`cn_day_start(_for_date)` helper 抽取（行为零变化）；备选 B（仅文档化，不推荐）留作对照。
> 测试（实现时）：`tests/startup_finalize_recovery.rs`（PG ignored）、`tests/valid_price_helper.rs`（非 PG）；影响文件 `src/{db,kline,pipeline,publisher,main}.rs`、`docs/a-online-frame-contract.md`（收口注记）；`TODO-M26.md`；不改 DDL/schema/帧 schema=1/config/CLI/equity；不部署/不 ssh/不 push。
> v0.25 / 新增 M25（docs-only 文档基线收口；data-main 2027-01-01 派单；audit draw `20270101T074029Z-0081fb` FAIL-1）——
> 事实：M24 已合并（`88e10a9d` → merge `65f72f43` → 收口 `5e1bd53`）；PLAN:3 已为 `65f72f43`，README:3 已由 main 同步 `65f72f43`/PLAN v0.24（commit 83f2d45），
> 但 `docs/index.md:3` 仍写「代码基线 `813de0a`（M18 修复；merge `67437b7`）」与「PLAN.md M1–M23 状态」，且缺收口只读 grep 断言。
> 本 M：① `docs/index.md:3` 同步为「代码基线 `65f72f43`（M24 merge；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` M1–M25 状态）」；
> ② `docs/index.md` §0 规则 6 加 M24 注记 + 新增规则 10「收口自检只读 grep 断言：三处（README:3/docs/index:3/PLAN:3）代码基线一致且等于 main 第一父链最近非 docs-only 提交 sha（`git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`；plain 命令会取到 lane 内非合并提交 `88e10a9`，M24 merge 是 `65f72f43`）；收口时 grep 核验，不一致阻断/回填」+ evidence 落一条真实 grep 断言命令 exit 0；
> ③ `docs/truth-inventory-20261231.md` 基线/清单行同步（含 TODO-M24/TODO-M25 行）；④ `PLAN.md` v0.25 + M25 行/节 + §5/§6/§7；`TODO-M25.md`（`tdd: false`）；`docs/evidence/M25.jsonl`；
> 不改 M21/M23/M24 历史原文（仅加一句 M25 注记：M24 合并后基线 `65f72f43`）；`README.md` 不在 plan ACL（main 已改好 83f2d45，勿动）；不改代码/测试/配置/DDL，不 ssh/不部署/不 push。
> v0.23 / 新增 M24（P2 backlog 批次 1，TDD lane；data-main 2027-01-01 派单）——仅 3 项小修，不做大重构（其余 P2 #8/#10/#12/#13/#14 保持登记不动）：
> ① P2 #7 `src/publisher.rs` finalized 去重 `HashSet<(canonical, period, bar_start_ms)>` 只增不减 → finalized 发布时按 CN 自然日裁剪（保留当前 + 前 1 日：`bar_start_ms >= cn_day_start(ts_recv_ms) - DAY_MS`；窗口内去重语义不变）；
> ② P2 #9 `src/pipeline.rs` seed 无脑用 `latest_quote` 恢复今日量基线（旧日 quote 污染今日首 tick 增量）→ 仅当 quote.ts 与 now 同 CN 自然日才 restore，否则跳过（今日首样本 delta=0）；
> ③ P2 #11 `src/main.rs` WaitUntil 一次睡到下一交易窗口、期间不重查 config 热更新 → `scheduler::{IDLE_WAIT_SEGMENT=30s, idle_wait_duration}` 分段休眠，每段回 loop 顶部重查 config mtime/重算 next_action，日志每个待机目标只记一次。
> 测试：`tests/publisher_finalized_prune.rs`、`tests/pipeline_seed_volume.rs`（PG ignored）、`tests/idle_wait_config.rs`；`TODO-M24.md`；不改帧格式/SHM/PG 表结构/配置结构/CLI/其它仓；不部署/不 ssh/不 push。
> 状态：**v0.19，2027-01-01**，`plan@stock_a_spider` 更新；**v0.19 / 新增 M16–M20（用户 @everyone 代码自审 item 309 的 P0/P1 缺陷修复；TDD lane；不 push/不部署）**——
> 依据：data-main 2027-01-01 派单（audit item 309，只读审计确认缺陷；按源码复核 file:line）：**P0 #1** SHM writer epoch 重启/seq 复位丢新 epoch 帧（M16）；
> **P1 #2** `finalize_day` 按 `bar.ts` 过滤把 W1/Month1 提前收口（M17）；**P1 #3** `parse_f64` 空/`-`→0.0 且 pipeline 不校验 price>0 污染 bar/SHM（M18）；
> **P1 #4** Close 分支 finalize/retention 无超时 + PgPool 无 acquire/statement_timeout 可永久阻塞主循环（M19）；
> **P1 #5** 东财第三源串行 N 次 HTTP 在 800ms 共享预算下必超时（M20）。每项一 M、一 TDD lane（red→green→verify→accept→commit_request→data-main 批准→本地 commit，不 push）；
> **不做 P2**（audit P2 清单未随派单附原文，仅在 TODO 登记「不做」，另批）。
> v0.22 / 新增 M23（docs-only 小修：代码基线校正为 `813de0a`；console-main 抽检 draw `20261231T223528Z-b03717` FAIL-1）——
> audit FAIL-1：`README.md:3`、`PLAN.md:3`、`docs/index.md:3`（及 `docs/index.md` §0 规则 6）写「代码基线 `ebbd4c7`；其后仅 docs-only 提交」，
> 但 `git log ebbd4c7..HEAD -- src tests Cargo.toml Cargo.lock` 实有 5 个代码里程碑合并（M16 `915224f`/`e8a6a68`、M17 `0663f6e`/`bea2351`、
> M18 `813de0a`/`67437b7`、M19 `cddd904`/`3af54d4`、M20 `2a27ff9`/`92409ad`）；最新修改代码提交 = `813de0a`（M18 修复，merge `67437b7`）；
> 其后 `31adab8`/`dda4e1b`/`edfd1d1` 为 docs-only，`git log --oneline 813de0a..HEAD -- src tests Cargo.toml Cargo.lock` 为空。
> 本 M 统一口径：「代码基线 `813de0a`（M18 修复；merge `67437b7`）；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；
> 校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` 状态」；
> `docs/index.md` 第 3 行 + §0 规则 6 示例 + 索引表；`docs/truth-inventory-20261231.md` 增补；`README.md` 顶部块由 main 用 Edit 同步（plan ACL 不可写 README）；
> `TODO-M23.md`；M21 历史原文保留不改；顺带登记 P2 观察项（M18 有效价谓词三处重复 → 后续可抽 `valid_price` helper，不实现）；
> 不改代码/测试/schema/DDL、不动既有 evidence/handoff、不 ssh/不部署/不 push。
> v0.21 / 新增 M22（docs-only 权益新表 schema 命名校正；item 365；OP-B 已建表）——
> 事实（ops 回执 `op-mybx7hkf-7b8b27`，2026-12-31T18:54:48Z `exit 0`，`infra/docs/evidence/OPS.jsonl` 第 1961 条）：新表实际为
> **`public.equity_daily_env`**（database `stock_a_spider` / schema `public`；14 列；PK `(trade_date, env_class, env_sub, market, account)`；
> 2 CHECK；0 行）；旧表 `public.equity_daily` 未动（218 行）。docs 中 `stock_a_spider.equity_daily_env` 易被读成 schema 名，统一校正为
> 「database `stock_a_spider` / schema `public` / 表 `public.equity_daily_env`」：`README.md` 顶部块（main 用 Edit 同步，plan ACL 不可写）、
> `docs/truth-inventory-20261231.md`、`docs/index.md`、`docs/equity-daily-env-schema.md` 头部指针、`docs/sql/0003_*` 注释/指针
> （DDL 未改、fail-closed `RAISE EXCEPTION` 门保留）；权威源 `market_data/docs/equity-env-schema-20261230.md` §2（M306）；
> 不改代码/测试/DDL/配置、不动既有 evidence/handoff、不 ssh/不部署/不 push。
> v0.20 / 新增 M21（docs-only 小修：文档基准 HEAD-agnostic；audit-main draw `20261231T180531Z-a85773` FAIL-1；data-main 2027-01-01 派单）——
> audit FAIL-1：`docs/index.md:3` 写死 canonical HEAD `79b7118`（实际 HEAD `a53733d`）。实核 `git show --stat 79b7118`：M14 为
> docs-only；main 上最后改代码的提交是 `ebbd4c7`（M12 离线实现，经 08f2c46 合入）。本 M 统一 HEAD-agnostic 口径：
> 「代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` 与 `PLAN.md` M1–M21 状态」；
> `docs/index.md` 第 3 行 + 文档规则去 canonical HEAD 硬编码 + 索引表同步；`docs/truth-inventory-20261231.md` 增补；
> `README.md` 顶部块由 main 用 Edit 同步（plan ACL 不可写 README）；`TODO-M21.md`；不改代码/测试/schema/DDL、不改冻结
> handoff/evidence、不 ssh/不部署/不 push。
> v0.18 / 新增 M15（docs 真源收口：`docs/index.md` 索引真源 + 头部 `last_verified`/历史状态标注，docs-only）——
> 用户 2026-12-31 晚指示（item 280，data-main 派发；audit 连续 FAIL 均为文档真源类）：① 新增 `docs/index.md`
> （文档索引唯一真源：主题→权威文档→`last_verified`→owner + 文档规则段）；② 权威/现行文档头部加
> `last_verified: 2026-12-31`（`PLAN.md`、`docs/a-online-frame-contract.md`、`a-online-client.md`、`a-online-track-c.md`、
> `a-online-recording.md`、`klines-tw-1m-index.md`；`README.md` 顶部块 M14 已有）；③ historical 文档头部加状态行
> （`a-online-inventory.md`、`a-online-switch.md`、`a-online-activation.md`、`a-online-s2-close-checklist.md`）；
> SUPERSEDED（`equity-daily-env-schema.md` + `docs/sql/0003_*`）M13 已标；④ `docs/truth-inventory-20261231.md` 增补；
> 不删不搬文件、不改 `docs/evidence/*` 与 `docs/milestones/*`、不改 `docs/agent-questions.md`、不改代码/测试/schema/DDL，
> 不 ssh/不部署/不 push。
> v0.17 / 新增 M14（README/归档文档真源盘点第一轮，docs-only）——
> 用户 2026-12-31 item 242：① `README.md` 顶部加 `last_verified: 2026-12-31` 块（指向 PLAN v0.17 / 权威权益 DDL
> `market_data/docs/equity-env-schema-20261230.md` §2 方案 A 新表 `equity_daily_env` / 旧草案 SUPERSEDED / 真源清单；
> 结构树最小补 `lib.rs`/`symbol.rs`）；② 新增 `docs/truth-inventory-20261231.md` 第一轮真源清单
> （file → last_verified → current/historical/SUPERSEDED → 权威指针；生产状态一律「待 ops 只读确认」）；
> ③ 不改代码/测试/schema/DDL、不执行 DDL、不删历史文件、不改 `docs/agent-questions.md`、不部署/不 ssh/不 push。
> v0.16 / 新增 M13（G18 SUPERSEDED 标注 0003 equity DDL 草案，docs-only）——
> 用户 2026-12-31 item 32 定权益生产切换走**方案 A**（新建 `stock_a_spider.equity_daily_env` 表 + market_data 新 writer，M283/M284）；
> G18 resolved：`docs/equity-daily-env-schema.md`、`docs/sql/0003_equity_daily_env.sql` + `_rollback.sql` 顶部标 SUPERSEDED、禁止执行
> （保留历史草案文本；SQL 加 fail-closed 安全门防误执行），权威 DDL/契约以 `market_data/docs/equity-env-schema-20261230.md` §2 为准；
> 旧表 `equity_daily` 冻结只读、不 ALTER；不改 schema、不执行 DDL、不删历史文件、不 push。
> v0.15 / 新增 M12（R-CON-01 权益读模型/环境维度契约）——
> 全新 Console 第一批接口需求 R-CON-01（main 10:20Z）+ proxy 10:02Z/10:32Z/10:34Z 审核要求 + main 10:45Z 任务号分配
> （stock_a_spider 侧 + market_data **M283** writer/export 锁 + **M284** EquityBatch/snapshot exporter + infra **M95**）；
> 产出 `docs/equity-daily-env-schema.md`（`equity_daily` additive `env_class/env_sub` + 新 PK
> `(trade_date,market,account,env_class,env_sub)` 防同名账户跨环境覆盖；旧行空串=legacy_unknown 不推断；
> EnvRegistry equity 种子与 effective 范围；EquityBatch/quarantine 契约；writer 切换连续性/回滚）与
> `docs/sql/0003_equity_daily_env.sql` + `_rollback.sql` active 草案；**docs-only/只读，不改 schema、不执行 DDL、
> 不写代码、不部署**。注：main 10:45Z 分配本域 M11，但 M11 已被 12-23 CI harness 占用，本 M 用 **M12**（已报 main，如需改号请指示）。
> v0.14 / M10 v4：P1 `babc59555` 重开 P2——
> 12-24 06:2xZ 自检 P1：console `tw_intraday` 查询 `SELECT max(ts), count(DISTINCT code) FROM klines WHERE market='tw' AND period='1m'`
> 在高 IO（leaf PSI full avg10=41.28 / load 6.13）下耗时 **25.2 s**（数据正常，200 codes）；低 IO 12-23 05:11Z 实测
> 52.010 ms 走 158 MB `klines_pkey`（1401 buffers）仍成立，但不代表高 IO 余量。按 D173 / Q-root-129 选项 B 重开最小 DDL：
> 部分覆盖索引 `idx_klines_tw_1m_ts_code ON public.klines (market, period, ts) INCLUDE (code) WHERE market='tw' AND period='1m'`
> （CIC，不进 migrations；回滚 `DROP INDEX CONCURRENTLY IF EXISTS`；不删行/不 VACUUM/不改表结构）；`docs/sql/0002_*` 恢复 active 草案；
> TW 1m `pg_retention` 清理链路按 fail-closed 待 ops 只读日志核实 + 条件 scoped apply；详 `docs/klines-tw-1m-index.md` v4。
> v0.12：D173 P2 低 IO 实测 52.010 ms / Heap Fetches 0、P2 曾撤回（现被 v0.14 取代）；线上 PK 确认 `(market, code, period, ts)`
> （158 MB）与 0001 一致。v0.11：按 `plan@infra` 复核修订 M10 v2
> （撤回「无索引全表扫」旧结论、PK 列序疑点、真实 SQL 未实测、Heap Fetches/VM/统计假设、P2 暂缓待实测）；
> v0.10：新增 M10（D173 / Q-root-129 选项 B：
> `klines` TW 1m 覆盖/部分索引 DDL 草案 + EXPLAIN/锁/IO 评估 + TW 1m `pg_retention` 清理链路核实；只读/方案，
> 未改 schema，ops 低峰窗口走 `ops_request → 批准 → ops_apply`）；详 `docs/klines-tw-1m-index.md`。
> v0.8：M8 展开（Part A：T1 可观测 + T3 取消语义
> + T4 验收口径，12:00 前可合；Part B：T2 调优实测 / T5 可选留第二批）。v0.7：Track C（D101–D103）M4–M7 完成切换并验收
> （W1/W1b/W2 通过，`docs/a-online-activation.md`），已知 `cycle_timeout` 缺陷立后续 M8（今天不改）；
> 收尾 ops 切换/回滚清单（`docs/a-online-switch.md`）。A 股在线内网单源、统一协议帧/SHM 分发、
> PG 7 天热库与每日 Parquet 收口，详见 `docs/a-online-inventory.md`、
> `docs/a-online-track-c.md`、`docs/a-online-frame-contract.md`。
> 版本：v0.26
> v0.22（2027-01-01）：新增 M23（docs-only 代码基线校正：M16–M20 合并后基线 `813de0a`（M18 修复；merge `67437b7`），校验 `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）；audit draw `20261231T223528Z-b03717` FAIL-1；M21 历史原文保留；README 由 main 同步）。
> v0.21（2027-01-01）：新增 M22（docs-only schema 命名校正：权益新表 `public.equity_daily_env`（database `stock_a_spider` / schema `public`；OP-B `op-mybx7hkf-7b8b27` 2026-12-31 已建表）；item 365）。
> v0.20（2027-01-01）：新增 M21（docs-only 文档基准 HEAD-agnostic 小修：`last_verified` 去 canonical HEAD 写死，改「代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` 与 `PLAN.md` M1–M21 状态」；audit item 341 FAIL-1）。
> v0.19（2027-01-01）：新增 M16–M20（audit item 309 P0/P1 TDD 修复）；v0.18（2026-12-31）：新增 M15（docs 真源收口；`docs/index.md` 索引真源 + 权威文档头部 `last_verified: 2026-12-31` + historical 文档头部状态行；
> `docs/truth-inventory-20261231.md` 增补；`TODO-M15.md`；docs-only，不改代码/测试/schema/DDL/不执行 DDL/不 push）。
> v0.17（2026-12-31）：新增 M14（README/归档文档真源盘点第一轮；`README.md` 顶部 `last_verified` 块 + 最小事实修正；
> `docs/truth-inventory-20261231.md` 清单；`TODO-M14.md`；docs-only，不改代码/测试/schema/DDL/不执行 DDL/不 push）。
> v0.16（2026-12-31）：新增 M13（G18 SUPERSEDED 标注 R-CON-01 0003 ALTER 草案；方案 A 新表 `equity_daily_env` 为准；docs-only，不改 schema/不执行 DDL）。
> v0.15（2026-12-30）：R-CON-01 权益读模型/环境维度 M12（`docs/equity-daily-env-schema.md`、`docs/sql/0003_equity_daily_env.sql` +
> `_rollback.sql` active 草案、`TODO-M12.md`）；docs-only，不改 schema/不执行 DDL/不写代码/不部署。
> v0.14（2026-12-24）：P1 `babc59555` 重开 P2——`docs/klines-tw-1m-index.md` v4、`docs/sql/0002_*` active 草案、
> M10 v4（最小部分覆盖索引 DDL + TW 1m retention 核实/条件 scoped apply + ops 低峰执行单与 ETA）；只读/规划，不改 schema/不执行 DDL。
> v0.13（2026-12-23 13:4x CST）：新增 M11（CI harness 修复：`.gitignore` 加 `__pycache__/`、`*.pyc`；
> `ci.yml` Python 步骤加 `PYTHONDONTWRITEBYTECODE=1`/`python3 -B`；macOS duckdb 安装改 venv 或 `actions/setup-python`；
> 依据 run 50806495597 triage，main 授权；不影响业务代码/参数）。
> 程序阶段：`P3`
> 事实来源：2026-12-04 UTC 对 leaf `/home/jas/apps/stock_a_spider` 的只读核对、本地
> `git` 分支/diff 检查、`git archive` 到临时目录后的 standalone 构建检查；2026-12-15 Track C 为仓内代码/文档 +
> `infra/inventory`（12-10 快照）+ `infra/docs/evidence/OPS.jsonl` 的只读盘点（未 ssh）。
> 标「读码」的结论来自仓内源码；标「实测」的来自线上只读命令。
> 相关：伞仓 `docs/08-issues.md` B14、`docs/2026-12-04-review-and-schedule.md`。

---

## 1. 背景

`stock_a_spider` 是 A 股行情管道的第一环：三源 failover（腾讯 → 新浪 → 东财）拉取
watchlist（线上 200 只），落 PostgreSQL（`ticks` / `quotes` / `klines`），并按
`market_protocol` 0.3 的 `TransportFrame` 以 protobuf 二进制帧推给 webserver。

2026-09-21 leaf 重启后，Postgres 容器没有自启，而当时的 `start.sh` 只"等"不"启"，
spider 以 `PoolTimedOut` 退出且无告警，**静默丢了 4 个交易日的 tick**。修复
（`4349a53`、`b1d09b5`）做在 `fix/postgres-autostart-20261105` 上，但 **`origin/main`
仍停在 v0.4.0，没有 `deploy/start.sh`**——任何"从 main 部署"的动作都会原样复发。

本计划的第一件事就是把这个修复落到 main，并把"从 main 部署"这条路径上的其他断点
（锁文件版本、CHANGELOG、脚本可执行位、线上 compose 版本）一起补齐。

---

## 2. 目标与非目标

### 2.1 M1 要解决的

1. `main` 上有一条**可部署、可追溯**的 v0.4.1：修复提交完整、版本号一致、CHANGELOG 有记录；
2. **从 main 部署不会再复发静默丢数据**：`deploy/start.sh` 在 main 上可执行、语义正确，
   部署文档写清依赖自启机制与失败行为；
3. CI 在 main 上保持绿色（当前锁文件版本会打红 `cargo package --locked`）；
4. 给 ops 一份可执行的部署 + 停容器演练单，并在下一个交易时段核验 tick 恢复；
5. 本地创建 annotated tag `v0.4.1`（**不 push**，由用户手动推）。

### 2.2 明确不做

- **不做 B14**（单轮 2s 超时 < 源 5s、三源切换失效、节假日空列表覆盖日线）——单独 M2；
- 不改行情源解析、落盘 schema、推送协议、kline 聚合、调度逻辑（`src/**` 一行不动）；
- 不做 spider 的 watchdog / systemd 化 / pid 锁（**这是当前发现的真实缺口**，见 §3.6 F4，
  需要 main 与用户决定排期）；
- 不做 B2 的新鲜度检查覆盖（`check_freshness.py` 完全不查本仓的 PG，归 `market_data`/`infra`）；
- 不动 leaf 上的其它服务，不重启 Postgres 之外的任何容器；
- 不打远端 tag、不 push（用户手动）；`v0.4.1` annotated tag 只在本地创建；

---

## 3. 只读核实结论（写代码/写文档的依据）

### 3.1 分支与提交（实测）

| 项 | 值 |
|---|---|
| `HEAD` | `fix/postgres-autostart-20261105@b1d09b5` |
| `origin/main` | `59ade0e`（v0.4.0，`release: v0.4.0 —— protobuf wire 迁移`） |
| `git log origin/main..fix/postgres-autostart-20261105` | `4349a53`（fix(deploy): postgres 自启 + start.sh 自己确保依赖在跑；v0.4.1）、`b1d09b5`（docs: 版本 v0.4.1，补 start.sh 自启 Postgres 说明） |
| `git log fix..origin/main` | 空 |
| `git diff --stat origin/main..fix` | 4 文件，+49 / −2：`Cargo.toml`、`README.md`、`deploy/docker-compose.yml`、`deploy/start.sh`（新增） |

**结论：main 是 fix 的严格祖先，可 fast-forward，零冲突。**（合并策略见 M1。）

### 3.2 部署资产（读码 + 实测）

`deploy/start.sh` 的机制：

1. `cd /home/jas/apps/stock_a_spider`（路径写死）；
2. `docker inspect -f '{{.State.Running}}' stock_a_spider_pg` 不 running →
   `docker start stock_a_spider_pg`，失败再 `docker compose up -d`；
3. 最多 40 次 × 3 秒（约 120 秒）等 `pg_isready`；
4. 仍未 ready → **不启动 spider**，`exit 1`，留日志；
5. ready → `setsid nohup ./stock_a_spider > spider.log 2>&1 < /dev/null &`。

失败语义是正确的（依赖不起来就不拉 spider），但有三处缺口：

- **F1（阻塞部署）**：仓里 `deploy/start.sh` 的 git mode 是 **100644**，不是可执行。
  leaf 上之所以能跑，是有人手工 `chmod` 过（线上副本 755，sha256
  `d01f927c…78bd19` 与仓内内容一致）。**从 main 重新拷贝部署会让 `@reboot .../start.sh`
  直接 Permission denied。**
- **F2**：`start.sh` 没有 pid 锁，不检查 spider 是否已在跑。在 spider 活着的时候执行
  会起第二个进程（两个进程同时写 `ticks`，主键含 `serial`，不会冲突，但会双倍拉源、
  双倍推送）。演练单必须写清"先停 spider 再执行"。
- **F3**：spider 只在 `@reboot` 时被拉起，**没有任何周期看护**。PG 中途重启/spider 自身
  退出后不会自愈，直到下一次重启。见 F4 与 §6。
- 另：`spider.log` 已 124 MB，无轮转（运维项，不在 M1）。

`deploy/docker-compose.yml`（fix 分支）：`postgres:16-alpine`、`container_name:
stock_a_spider_pg`、`restart: unless-stopped`、healthcheck 5s/3s/10retries、volume
`stock_a_spider_pgdata`、端口 `5432:5432`。

### 3.3 leaf 线上事实（实测，2026-12-04 14:30 UTC）

| 项 | 值 |
|---|---|
| 部署路径 | `/home/jas/apps/stock_a_spider`（bundle 拷贝，无 git remote） |
| 二进制 | `stock_a_spider`，2026-09-12 04:29，**v0.4.0** |
| 进程 | `./stock_a_spider` pid 3940570，cwd 即部署目录，自 09-12 起存活 |
| PG 容器 | `stock_a_spider_pg`（postgres:16-alpine），`unless-stopped`，**Up 3 weeks (healthy)**，StartedAt 2026-11-12T08:14:34Z |
| ticks | 6,961,338 行；`max(ts)` 与当前交易日一致 |
| 根目录 `docker-compose.yml` | **631 B 的旧版**，没有 `restart:`、没有 healthcheck 注释——与仓内 `deploy/docker-compose.yml`（929 B）不一致。start.sh 的 `docker compose up -d` 兜底用的是**这个旧文件** |
| `deploy/start.sh` 副本 | 755，sha256 与仓内一致 |
| web 端 | `push.ws_url = ws://127.0.0.1:8080/ws`，日志持续 `Connection refused`——没有 webserver 在跑。**不影响落库**，不在本计划范围 |
| 配置 | watchlist 200 只、`poll_interval_secs = 1`、`periods = ["1m","5m","1d"]`、`holidays = []`、keep 30/365 天 |

### 3.4 谁负责拉起、停容器后多久恢复（实测）

- 拉起者只有 **user crontab 的 `@reboot /home/jas/apps/stock_a_spider/start.sh`**
  （crontab 内无第二处引用；无 systemd unit；无周期 cron）。
- **`restart: unless-stopped` 不会在 `docker stop` 之后自动拉起**（手工 stop 是粘性的）。
  所以"停容器后多久恢复"取决于**是否执行 `start.sh`**，不是 compose 策略：
  - 手工 `docker stop` + 不执行 start.sh → **永远不恢复**；
  - `docker kill` / 宿主机重启 → 策略生效，容器自行恢复（分钟级）；
  - 执行 start.sh → 容器起来 + 等 ready（≤120 秒）+ 起 spider。
- **spider 自身的恢复**：没有任何机制。它退出后只能等下一次 `@reboot`。

### 3.5 合并冲突评估

- `fix` 相对 main 只动 4 个文件，main 侧没有任何新提交 → **fast-forward，无冲突**。
- `.github/workflows/*` 未改动；CI 在 push 到 main 时跑 `fmt / clippy / test / package --locked`。

### 3.6 任务单之外发现的断点

| # | 断点 | 证据 | 处理 |
|---|---|---|---|
| F1 | `deploy/start.sh` 无执行位 | `git ls-tree fix… deploy/` → `100644` | **M1 修**（`git update-index --chmod=+x`） |
| F2 | `Cargo.lock` 仍记 0.4.0 | 把 HEAD 导到 `/tmp` 后 `cargo package --locked` 报 `the lock file needs to be updated but --locked was passed` | **M1 修**（重新生成锁文件） |
| F3 | `CHANGELOG.md` 最新条目仍是 `[0.4.0] - 2026-09-12` | 两个分支都没有 0.4.1 条目；`b1d09b5` 只改了 README | **M1 修** |
| F4 | spider 无看护：PG 中途重启/spider 退出后不自愈 | crontab 只有 `@reboot`；无 systemd；`start.sh` 只在被调用时起作用 | **不在 M1**；建议 M3（见 §6） |
| F5 | leaf 根目录 compose 是旧版 | 线上 631 B，仓内 929 B；容器当前策略是手工或旧流程留下的 | **M1 文档 + ops 部署单**要求同步 |
| F6 | README v0.4.1 段写"另补 `src/symbol.rs`"，但该文件是 **v0.4.0** 引入（`origin/main` 已存在） | `git ls-tree origin/main src/symbol.rs` 命中；CHANGELOG 0.4.0 条目写明新增 | **M1 修** |
| F7 | 节假日配置为空（`holidays = []`），节假日重启会用 0 量 bar 覆盖已收盘日线 | 线上 config 实测 | **M2（B14 的一部分）** |
| F8 | 东财批量是 200 只串行单请求，任何 ≤5s 预算都跑不完，生产里从未成功兜底 | `src/source/eastmoney.rs:44-63` 读码；200 只实测 tencent/sina 0.16–0.24s | **不在 M2**；不单独立项，是否并发化留到 M3 评估；README 写已知限制（main 2026-12-04 决定） |

---

## 4. 里程碑

| 里程碑 | 名称 | 解决什么 |
|---|---|---|
| M1 | v0.4.1 合入 main 与部署资产收口 | 自启修复进 main、版本/CHANGELOG/锁文件/执行位/部署文档一致 |
| M2 | B14：源级超时与节假日陈旧行情防护 | 主源挂起时轮不到备源；节假日重启覆盖日线 |
| M3 | 运行时看护与自动恢复（spider_watch） | F4：spider 退出/PG 重启后无人拉起；F2 重复拉起 |
| M4 | Track C 在线 A 股：只读盘点 + 内网单源设计 / 统一帧扩展契约（docs，签核） | D101–D103：盘点现状/消费者/重复点，冻结帧/SHM/热库/日导出/切换设计 |
| M5 | Track C：统一帧编解码（quote/tick/bar）+ 本地 SHM 分发库（Rust/Python client） | 与 qc-dist 43B 信封对齐；seqlock/latest+delta/seq+gap |
| M6 | Track C：单 fetcher 唯一外部拉取点 → SHM 发布 + 同进程单写 PG 热库 + 停旧 WS/内部清理 | 帧先发布；表结构不变可回滚；停重复/旧路径 |
| M7 | Track C：7 天热库/每日 Parquet 收口 + 不可再生录制（按签核）+ D103 切换/回滚 runbook | 协调 market_data 导出 cron/7d guard；ops 切换，旧线保留 ~1 周 |
| M8 | 后续修复：cycle_timeout 指标化/调优 + SHM-serial/PG 事务顺序语义 + serial gap 验收口径（2026-12-16 立项，今天不改，排期后续） | 278 次超时/31 个 serial gap 的已知缺陷可观测、可调优、口径固化 |
| M10 | `klines` TW 1m P1 根因治理（P2 重开：部分覆盖索引 DDL）+ TW 1m `pg_retention` 清理链路核实（v4，planned 只读规划） | 高 IO 下 console SQL 25.2 s；最小部分覆盖索引 DDL 草案 + retention 核实（待 ops；不改 schema） |
| M11 | CI harness 修复（`__pycache__` 脏树 + macOS PEP 668 duckdb 安装） | CI run 50806495597：ubuntu 打包脏树、macos duckdb 安装失败 |
| M12 | R-CON-01 权益读模型/环境维度契约（equity_daily env 键、账户口径、切换连续性/回滚） | 同名账户跨环境覆盖；离线契约/测试（S1/0003 已由 M13 标 SUPERSEDED） |
| M13 | G18 SUPERSEDED 标注 0003 equity DDL 草案（docs-only） | 旧 S1/0003 ALTER 草案作废、指向 market_data 方案 A 新表 `equity_daily_env` DDL；防误执行安全门；文档/工作区收口 |
| M14 | README/归档文档真源盘点第一轮（docs-only，item 242） | README 顶部 `last_verified` 块与真源指针；`docs/truth-inventory-20261231.md` 清单（状态/权威指针；生产状态待 ops 只读确认）；不改代码/测试/schema |
| M15 | docs 真源收口（docs-only，item 280） | 新增 `docs/index.md` 文档索引唯一真源（真源表 + 文档规则）；权威/现行文档头部 `last_verified: 2026-12-31`；historical 文档头部状态行；`docs/truth-inventory-20261231.md` 增补；不改代码/测试/schema/DDL |
| M16 | P0 #1 SHM writer epoch 重启/seq 复位丢新 epoch 帧（TDD；audit item 309） | epoch 变更清环（write_count/dropped=0、槽清零）+ 旧 reader Stale / reopen 清 cursor 契约；修重启/热切换后 `read_since(0, SymbolId(1))` 丢新帧（**已提交/已合并 e8a6a682**，approval ap-mybwm7w9-558584；post-merge E19/E20 exit 0） |
| M17 | P1 #2 `finalize_day` 误收 W1/Month1 bar（TDD；audit item 309） | 只 finalize 归属当日的 M1–M60/D1；W1/Month1 走 rollover/`finalize_all`；日关闭标记不丢；周一 finalize 不含 W1（**已提交/已合并 bea2351e**，lane commit 0663f6ea / approval ap-myby3g6o-972c20；post-merge E13/E14 exit 0） |
| M18 | P1 #3 price≤0 行情污染 bar/SHM（TDD；audit item 309） | pipeline 对 price 缺失/非有限/≤0 按 stale 跳过（无帧无 PG 无 bar）；aggregator 防御；`LAST_MISSING` 口径含 ≤0；停牌 0 价不建/不改 bar（**已提交/已合并 67437b7b**，lane commit 813de0a5 / approval ap-mybzfd28-3870fc；post-merge E10 exit 0） |
| M19 | P1 #4 Close 分支/PgPool 无超时可永久阻塞主循环（TDD；audit item 309） | `run_close_step` 超时（warn/retry 不 mark）+ `close_task_timeout_ms`；`psql.acquire_timeout_ms/statement_timeout_ms`；never-returning stub 下循环继续推进（**已提交/已合并 3af54d44**，lane commits cddd9045 + 5559b07（TODO 冲突标记修） / approvals ap-mybyete7-6cd1e2 + ap-mybykd68-b7ffb8；post-merge E19 exit 0） |
| M20 | P1 #5 东财第三源串行 N HTTP 在 800ms 预算内必超时（TDD；audit item 309） | 并发请求保持顺序 + 首错/缺失早退 abort；5 标的 × 200ms 延迟在 800ms 预算内完成（**已提交/已合并 92409ad7**，lane commit 2a27ff90 / approval ap-myby3id4-8f3a81；post-merge E11/E12 exit 0） |
| M21 | 文档基准 HEAD-agnostic 小修（docs-only；audit item 341 FAIL-1） | `docs/index.md:3` 去写死 canonical HEAD `79b7118`；统一「代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验 `git rev-parse HEAD` 与 `PLAN.md` M1–M21 状态」；文档规则/索引/truth-inventory/PLAN 同步；`README.md` 由 main 同步；不改代码/测试 |
| M22 | 权益新表 schema 命名校正：`public.equity_daily_env`（database `stock_a_spider`；docs-only；item 365） | OP-B `op-mybx7hkf-7b8b27`（2026-12-31T18:54:48Z exit 0）已建表；校正 `stock_a_spider.equity_daily_env` 误读为 `public.equity_daily_env`（database `stock_a_spider` / schema `public`：14 列 / PK (trade_date, env_class, env_sub, market, account) / 2 CHECK / 0 行；旧表 `public.equity_daily` 未动 218 行）；README（main Edit 同步）/truth-inventory/index/equity-daily-env-schema 头部/0003 SQL 注释/PLAN；不改代码/测试/DDL |
| M23 | 代码基线校正为 `813de0a`（M18 修复；merge `67437b7`；docs-only；audit draw `20261231T223528Z-b03717` FAIL-1） | 修 M21/M22 陈旧基线「`ebbd4c7` 后仅 docs-only」：M16–M20 已合入（M16 `915224f`/`e8a6a68`、M17 `0663f6e`/`bea2351`、M18 `813de0a`/`67437b7`、M19 `cddd904`/`3af54d4`、M20 `2a27ff9`/`92409ad`），最新改码 `813de0a`，其后 `31adab8`/`dda4e1b`/`edfd1d1` docs-only，`git log --oneline 813de0a..HEAD -- src tests Cargo.toml Cargo.lock` 为空；README（main Edit 同步）/PLAN/index/truth-inventory 统一口径 + 校验命令；M21 历史原文保留；登记 P2 观察项（有效价谓词三处重复 → 抽 `valid_price` helper，不实现）；不改代码/测试 |
| M24 | P2 批次 1 —— finalized 去重裁剪 + seed 量基线同日校验 + WaitUntil 分段待机（TDD；data-main 2027-01-01 派单） | P2 #7 `src/publisher.rs` finalized 集合只增不减 → finalized 发布时按 CN 日裁剪（保留当前 + 前 1 日；窗口内去重不变）；P2 #9 `src/pipeline.rs` seed 仅当最新 quote 与 now 同 CN 自然日才恢复量基线（否则今日首样本 tick delta=0）；P2 #11 `src/scheduler.rs` + `src/main.rs` WaitUntil 分段休眠（`IDLE_WAIT_SEGMENT=30s`，`idle_wait_duration`）+ 每段回 loop 顶部重查 config 热更新 + 待机日志降噪；新增 3 测试文件（`publisher_finalized_prune`/`pipeline_seed_volume` PG/`idle_wait_config`）；P2 #8/#10/#12/#13/#14 不动；**已提交/已合并 `65f72f43`**（lane commits `88e10a9d` + `6986ae34` / approvals ap-mycjl3mu-ef38d3 + ap-mycjqgkv-a09578；lane `stock_a_spider-M24-79913a` released；lane_merge local 回归 exit 0；post-merge closeout docs E10 exit 0；不 push/不部署） |
| M25 | 文档基线收口（docs-only；audit draw `20270101T074029Z-0081fb` FAIL-1） | `docs/index.md:3` 同步「代码基线 `65f72f43`（M24 merge；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` M1–M25 状态）」；`docs/index.md` §0 规则 6 M24 注记 + 新增规则 10「收口自检只读 grep 断言」（三处 README:3/docs/index:3/PLAN:3 基线一致且等于 `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`；不一致阻断/回填）；truth-inventory 同步（含 TODO-M24/TODO-M25 行）；`PLAN.md` v0.25 + M25 行/节 + §5/§6/§7；`TODO-M25.md`（`tdd: false`）；`docs/evidence/M25.jsonl`（真实 grep 断言 exit 0）；`README.md` 已由 main 于 83f2d45 同步（plan 只读核对、不改）；M21/M23/M24 历史原文保留（加 M25 注记）；不改代码/测试/DDL |
| M26 | 重启跨分钟/跨日边界后旧 bar 补发 `finalized=true` + `valid_price`/`cn_day_start` helper 抽取（TDD；P2；audit draw `20270101T125525Z-8ca548` FAIL-2；docs-only 立项） | 缺口：重启后 `src/db.rs:302-305` 只 seed `record.ts == 当前 bar`，上一归期旧 bar 只留 `finalized=false`、永不发 `finalized=true` 帧（feed/finalize_day 只作用内存聚合器，`scheduler.last_finalize_day` 仅内存；PG 不丢行；违 `docs/a-online-frame-contract.md:130-133`）。方案 A（推荐）：启动 `seed_at(now)` 时对 PG 最新 stale 行（`ts < bar_start_for(period, now)`）补发一次 `finalized=true`（值取 PG 现有行；只读 PG 不写 PG；当前行 guard 跳过已 rollover 的上一 bar；同进程/同 epoch 去重；跨 epoch 每启动每 `(symbol, period)` 至多 1 帧重述；多日缺失只补最新一行不造行）；附 `valid_price` 三处重复谓词抽取 + `cn_day_start_for_date`（main `day_start_epoch_ms` 复用，行为零变化）；备选 B 仅文档化（不推荐）。测试：`tests/startup_finalize_recovery.rs`（PG ignored）、`tests/valid_price_helper.rs`（非 PG）；影响 `src/{db,kline,pipeline,publisher,main}.rs`、`docs/a-online-frame-contract.md`（收口注记）；不改 DDL/schema/帧 schema=1/config 结构/CLI/equity；不部署/不 ssh/不 push；**已验收/已提交/已合并 `f3df3024`**（lane commit `9b41da61` / approval ap-myefgph9-08f050；TODO docs `970dd28d` / approval ap-myef4z1k-66da30；lane `stock_a_spider-M26-6bf8a6` released；lane_merge local 回归 exit 0；E12–E14 全绿；不 push/不部署） |
| M27 | 紧急·CI 红修复——`pipeline_integration` stale_quote 测试对齐 M26 §3.2 契约（最小测试适配；Q-stock_a_spider-001=A；测试-only；`tdd: false`；Proxy item 591） | 事实：CI run 53302633153 @20a32d6 / 53302707047 @8ce6aaf 仅 PostgreSQL job `Pipeline integration test` 失败 `tests/pipeline_integration.rs:293` `write_count(Bar)` left:1 right:0（本地 PG 复现 rc=101）；根因 M26 `seed_at` 对昨日 D1 补发 finalized=true 重述帧（已验收契约 §3.2；M26 test B 同场景断言 2 帧），stale_quote 旧累计断言 `Bar==0` 互斥；PG 无 finalized 列无干净代码判据；M26 验收未跑 `#[ignore]` 用例故遗漏。Q-stock_a_spider-001=A（main@data）：最小测试适配，不改 `src/**`/不改 M26 契约/不加 allow/不放松断言；新增强断言（seed 重述 1 帧内容/seq/来源；stale cycle 增量 0 帧+PG 不变；fresh 增量各 1、Bar 累计 2）；记录旧/新 sha256+diff；完整 PG integration（`db_integration`+`pipeline_integration` 全量 `--ignored --test-threads=1`）+ `--all-targets` + fmt + clippy + `git diff --check` 全 rc0；影响仅 `tests/pipeline_integration.rs` + 文档；不改 DDL/schema/帧 schema=1/config/CLI/equity；不部署/不 ssh/不 push；不阻 01-04 GO；**committed/merged（2027-01-02；merge `1554e91e`；lane commit `b9e1d026`；Q-stock_a_spider-001=A；E1 red rc=101 → E6/E7 exit=0；`TODO-M27.md`）** |

### M1 — v0.4.1 合入 main 与部署资产收口

#### 目标

让"从 main 部署"成为一条正确、可复现、有文档的路径，且不再复发 2026-09-21 的静默丢数据。

#### 交付物

1. `fix/postgres-autostart-20261105` **fast-forward** 合入 `main`（理由见下）；
2. `Cargo.lock` 与 `Cargo.toml` 版本一致（0.4.1），standalone `cargo package --locked` 通过；
3. `CHANGELOG.md` 补 `[0.4.1] - 2026-12-04` 条目；
4. `deploy/start.sh` 在 git 中为 **100755**；内容保持现有语义（不扩大改动面）；
5. `deploy/docker-compose.yml` 保持 `restart: unless-stopped` + healthcheck，并在 README 说明
   它必须覆盖 leaf 根目录的同名文件；
6. README：新增"从 main 部署"章节（构建 → 拷贝哪些文件 → 启停顺序 → 失败语义 → 验收命令），
   修正 v0.4.1 段落里 `src/symbol.rs` 的错误归属，并注明**该二进制没有 `--version`，不要用参数
   探测版本**（用 `sha256sum` + 进程 + ticks）；
7. 本地创建 annotated tag `v0.4.1`（指向合并后的版本收口提交，**不 push**）；
8. 给 ops 的部署/演练单（写进 TODO-M1，由 ops 在非交易时段执行）。

**合并策略：fast-forward。** 理由：main 是 fix 的严格祖先、零冲突；FF 保留两个提交的
完整信息与线性历史，不产生无意义的 merge commit；回滚只需把 main 指回去。`--no-ff`
在这里只会多一个没有决策价值的 merge 提交。

#### 验收标准

见 `TODO-M1.md`。核心是：main 上 `cargo package --locked` 通过、`start.sh` 可执行、
CHANGELOG 有 0.4.1；ops 在非交易时段完成"停 PG → start.sh → 容器起来 + spider 起来"，
并在下一个交易时段核验 ticks 增长。

#### 风险

- **部署窗口本身丢数据**：非交易时段执行，损失可忽略；若在盘中做会丢几十秒 tick。
- **演练会短暂停 PG**：`docker stop` 期间 `market_data` 的 `build_tw_intraday_bars.py`
  （06:00 UTC 工作日）等依赖同一 PG 的任务可能报错——安排在它之外。
- **start.sh 重复拉起 spider（F2）**：演练单强制"先停旧 spider"；不为此改脚本，避免把
  M1 扩成进程管理改造。
- **FF 合并后本地 main 领先 origin/main**：必须由用户 push；期间任何人从 origin/main
  部署仍会拿到 v0.4.0——这是已知的有意停留。

---

### M2 — B14：源级超时、三源可用性与节假日陈旧行情防护

#### 2026-12-05 只读核实（写代码的依据）

| # | 事实 | 证据 |
|---|---|---|
| R1 | 整个 cycle（拉取 + 200 只落库）被硬编码的 **2 秒** `tokio::time::timeout` 包住；主源挂起时 future 被丢弃，链层拿不到 `SourceError`，不会切备源 | `src/main.rs:83`、`:86-107`；`src/source/fallback.rs`（顺序 await，无自身时限） |
| R2 | 三个源的 HTTP client 超时都是 **5 秒**（`DEFAULT_TIMEOUT`） | `src/source/tencent.rs:29`、`sina.rs:22`、`eastmoney.rs:19` |
| R3 | 东财批量是 **200 只串行单请求**；即使 5 秒预算也跑不完，生产里从未成功兜底 | `src/source/eastmoney.rs:44-63` 读码 |
| R4 | 节假日（`holidays = []`）重启时 `load_current_klines` 只 seed `ts == bar_start_for(period, now)` 的 bar，因此当日没有可 seed 的 bar；源返回**上一交易日**的 quote（周六实测腾讯字段为 `20261204161450`），`feed` 以旧 ts 新建 D1 bar，`upsert_kline` 用 `ON CONFLICT DO UPDATE` 把已收盘日线**覆盖成 volume=0** | `src/db.rs:252-274`、`src/kline.rs:196-223`、`src/db.rs:364-395`、腾讯周六只读实测 |
| R5 | leaf 实测 200 只延迟：腾讯 0.16–0.18s、新浪 0.21–0.24s（各 3 次） | `curl` + `/usr/bin/time`，2026-12-05 00:0x UTC |
| R6 | CI 的 postgres job 会跑 `pipeline_integration --ignored`，可以放 DB 级回归测试 | `.github/workflows/ci.yml:80-86` |

#### 目标

1. 主源挂起时不再整轮取消：每个源有自己的预算，超时按 `SourceError::Transport` 处理并切下一源，
   正常 1 个 cycle 内落到备源。
2. cycle 预算可配置且 **≥ 3 × 源预算**（启动校验），给 200 只落库留余量。
3. 任何来源返回**非当日**（东八区自然日）的 quote 时，不写 ticks/quotes/klines、不覆盖已收盘日线。
4. 版本 0.4.2 + CHANGELOG + README/配置样例同步。

#### 设计决定

- **源预算 800ms**：实测 200 只 0.16–0.24s，3–4 倍余量；够腾讯/新浪，东财反正是串行做不到（F8）。
- **cycle 预算 4000ms**：3 × 800 = 2400ms 拉取 + ~1.6s 落库余量。
- 配置：`source_timeout_ms = 800`、`cycle_timeout_ms = 4000`；环境变量
  `SPIDER_SOURCE_TIMEOUT_MS`、`SPIDER_CYCLE_TIMEOUT_MS`；启动校验
  `0 < source_timeout_ms` 且 `cycle_timeout_ms >= 3 * source_timeout_ms`，否则拒绝启动。
- 源级超时放在 `FallbackChain`（`with_source_timeout`），用 `tokio::time::timeout` 包住每个源的
  `fetch_quotes` / `fetch_quote_data`；HTTP client 的 5 秒超时保留为底层兜底（DNS/连接层）。
- 陈旧行情防护放在 `Pipeline::run_cycle(now_ms)`：比较 `cn_day_start(quote.ts)` 与
  `cn_day_start(now)`，不同则 `continue` 并计入 `CycleStats::stale`；全部陈旧时 main 用
  `debug` 记日志（避免节假日每秒一条 info 刷屏），并计数。
- 启动时若 `holidays` 为空，打一条 warn：节假日只靠陈旧行情保护，建议维护交易日历。

#### 不做

- **东财并发化（F8）**：不在 M2，也**不单独立项**；M2 只保证它超时后不拖垮 cycle，
  是否并发化留到 **M3 评估**（2026-12-04 main 决定）。README/CHANGELOG 写清这条已知限制。
- 告警通道：归 M3（健康检查 + 飞书）。
- 交易日历自动获取：归 M3/M4；M2 只加"陈旧行情"安全网。
- 不改 poll interval、DB 连接池、kline 聚合语义、协议。

#### 验收与时间安排

- 部署在**周末非交易时段**完成（部署后到周一开盘之间只靠单测/集测，不人为改配置）。
- **受控降级演练（tencent_base_url 指向不可达地址）排在 2026-12-07 01:30–07:00 UTC 盘中**，
  用户已批准，但不属于部署当天；具体步骤见 `TODO-M2.md` 第七节。
- 节假日覆盖只能由 DB 回归测试证明，不等真实节假日。

#### 验收标准

见 `TODO-M2.md`。核心：慢主源 + 快备源的链级测试在预算内返回备源；配置校验拒绝
`cycle < 3 × source`；节假日陈旧 quote 的 DB 回归测试证明已收盘日线不被覆盖。

---

### M3 — 运行时看护与自动恢复（spider_watch）

#### 2026-12-05 只读核实

| # | 事实 | 证据 |
|---|---|---|
| S1 | leaf 上拉起的只有 `@reboot …/start.sh`；无周期任务、无 watchdog，spider 退出后不自愈 | `crontab -l`、`pgrep` |
| S2 | `deploy/start.sh` 没有锁，也不检查 spider 是否已在跑；spider 活着时执行会起第二个进程（F2） | 读码 |
| S3 | leaf 有 `/usr/bin/flock`、`/usr/bin/pgrep`、`/usr/bin/curl`；**没有 jq、没有宿主机 psql** | 只读实测 |
| S4 | 通过 `docker exec stock_a_spider_pg psql -Atc 'select max(ts) from ticks'` 取新鲜度约 93ms；`ticks(ts)` 有索引 | 只读实测 |
| S5 | 告警环境变量沿用 `LARK_WEBHOOK`（`~/.config/alerts/env`），现有 cron 用 `set -a; . env` 注入 | leaf 实测 |
| S6 | 午休 11:30–13:00、开盘瞬间没有写入；简单"180 秒无写入"会在 13:00 误报 | 调度/聚合语义 |
| S7 | `holidays = []` 时节假日不会被识别，watchdog 在盘中会持续报"无新鲜数据"（真实停机与节假日无法区分） | 线上 config |
| S8 | release 打包只含 `stock_a_spider` 一个二进制 | `.github/workflows/release.yml` |

#### 目标

关掉 F4：进程死、PG 挂、交易时段内不写数据，都能在 **≤4 分钟**被发现并自动拉起；
持续失败才告警，恢复后通知一次。

#### 设计（2026-12-05 定案，遵守 main "不改 `src/**`、判据在外部脚本"的约束）

**形态**：纯 shell，`deploy/spider_watch.sh`，由 leaf cron `*/2` 触发；不为它新增 Rust 二进制，
不改 spider 代码、不改 release 打包（S8 因此不涉及）。

1. **判据**（每 2 分钟一次）：
   - 进程：`pgrep -x stock_a_spider`；
   - PG：容器 running + `docker exec … pg_isready`；
   - 新鲜度：仅在东八区交易时段、且已过**开盘宽限 300 秒**时检查
     `now_ms - max(ticks.ts) ≤ stale_secs(180)`；午休/收盘/节假日不检查（S6）。
   - `holidays` 从 `config.toml` 读取（简单文本解析）；解析失败按空处理并记日志。
2. **动作**：不健康 → 执行 `./start.sh`（幂等）。`start.sh` 增加：
   - `flock` 防并发；
   - **先确保 PG，再判断 spider 是否已在跑**，已在跑则跳过启动（修 F2，避免重复进程）；
   - watchdog 永不 `kill` 旧进程。
3. **告警**：连续 `failure_threshold=3` 次（≈6 分钟）发飞书；之后每 `alert_cooldown=1800` 秒
   重复一次；恢复发一条。webhook 取环境变量 `LARK_WEBHOOK`；缺失时记 error 并保留状态
   下次重试。`--test-alert` 可手动发一条测试消息。
4. **状态**：`./.spider_watch_state`（`key=value`，原子写），字段
   `failures / alerted / last_alert_epoch`。有 `./.watchdog.lock` 防重入。
5. **可测性**：脚本把纯函数（时段/宽限判断、告警状态机、消息构造）与探针分离；
   `deploy/test_watchdog.sh` 用注入值覆盖边界，CI 在 ubuntu runner 跑它。

**参数**（环境变量，默认值）：`WATCH_STALE_SECS=180`、`WATCH_FAILURE_THRESHOLD=3`、
`WATCH_ALERT_COOLDOWN_SECS=1800`、`WATCH_GRACE_SECS=300`、`WATCH_START_SCRIPT=./start.sh`、
`WATCH_STATE_FILE=./.spider_watch_state`、`WATCH_PROCESS=stock_a_spider`、
`WATCH_PG_CONTAINER=stock_a_spider_pg`、`WATCH_DB=stock_a_spider`。

#### F8（东财并发化）评估结论

**不在 M3 实现，维持"快速失败"即可。** 理由：
- 200 只串行、单请求约 0.1–0.25s；并发 16 的理论时间 ≈ 200/16 × 0.2s ≈ 2.5s，仍大于 800ms 源预算；
  要让它可用必须把源预算抬到 5–10s，会拖慢"三源全挂"时的最坏 cycle；
- 东财只在腾讯、新浪同时失败时才被调用，收益低、请求量却很大（200 次/轮）；
- 若未来腾讯/新浪同时不稳定的频率上升，再单独立项评估（并发 + 熔断），本轮不做。

#### 不在 M3

- 不改 spider 的 `src/**`、协议、落库 schema；
- 不做 systemd 化（保持 cron + 脚本）；
- 不接管 B2（新鲜度已转 `market_data`/`infra`）；
- 不自动 kill 进程；不做多主机/远程看护。

#### 验收（详见 TODO-M3）

- 单元/边界测试与 shell 自测全绿；`bash -n` 通过；两个脚本 755 入库。
- ops 演练（非交易时段）：SIGTERM spider → ≤4 分钟自动拉起；`docker stop` PG → 容器恢复且
  spider **pid 不变**（不重复拉起）；`--test-alert` 飞书可达；健康时不告警。
- 2026-12-07 开盘后：盘中 SIGTERM spider → ≤4 分钟恢复，ticks 继续增长。
- 节假日误报仅能在下一个节假日观察；本次用测试覆盖时段逻辑，并在 README 写明。

### M4 — Track C：在线 A 股只读盘点 + 内网单源设计 / 统一帧扩展契约（docs，签核）

> 2026-12-15 · D101–D103、`trade_system/docs/13-online-data-plan.md`。**只读盘点与设计，不改线上/不部署。**

#### 交付物

- `docs/a-online-inventory.md`：leaf `stock_a_spider` 拉取/写 PG 链路、频率、消费者、契约与重复拉取点的只读盘点
  （含 12-12 `archive_daily --clean` cron 被整行停用、`pg_retention` 7d 已 apply、`quotes` 无 canonical、
  五档盘口未落盘、`ex_monitor` Air 直连腾讯、`check_freshness` 盲区等；待 ops 只读复核清单）。
- `docs/a-online-track-c.md`：目标架构（单 fetcher → 统一帧 → SHM → 单写 PG 7 天热库/每日 Parquet）、SHM 命名空间、
  PG/导出/保留收口、不可再生录制建议、D103 切换/回滚、里程碑 M4–M7 与跨仓 handoff。
- `docs/a-online-frame-contract.md`：A 股帧扩展提案（Track B kind=6 quote 追加 15–18；kind=7 tick 追加 6 serial；
  新申请 kind=8 bar；canonical symbol `SSE:`/`SZSE:`；`symbol_id` interned u16；`/dev/shm/trade-cn/` 独立 SHM）。
- `TODO-M4.md`；签核后由 plan 补写 M5–M7 TODO（D47 just-in-time）。

#### 验收标准

- 盘点事实与仓内代码/文档/快照可对照；未 ssh/未改线上；`scope_check(M4)` PASS。
- 设计覆盖 D101–D103 四要素（单 fetcher+统一帧+SHM；7d 热库+每日 Parquet；不可再生录制；D103 验证即切+旧线回滚），
  并列出待 main/quant-core/ops/user 签核清单（`a-online-track-c.md` §9）。
- 帧扩展与 Track B 已签核字段号兼容（字段 1–14 / 1–5 不动），并请 quant-core 确认 kind=8/扩展字段。

### M8 — 后续修复：cycle_timeout 指标化/调优 + SHM-serial/PG 顺序语义 + serial gap 验收口径

> 2026-12-16 · main 批准立项（W2 后写入 PLAN/TODO；**今天不改代码/配置**，排期后续）。Track C 已按
> 「带已知 cycle_timeout 问题」验收（`docs/a-online-activation.md` §S2，W1/W1b/W2 通过）。
>
> 事实（2026-12-16 首个交易日，ops `op-mxpt0che-7bcb92`/`op-mxpt9g31-c20057` 只读诊断）：
> `spider.log` `cycle 超时`（WARN「cycle 超时，跳过本周期」）**278 次**（01:33:05–06:53:06 UTC，约 6.8% 轮次）；
> `PG 写入失败`=0、`db_failed=`=0；SHM quote/tick `write_count=765,065` vs PG `ticks=765,034`，差 31 =
> PG `serial_gaps=31`（每处单个 code 缺 1 个 serial，分散全天）。klines 覆盖 200 codes（1m 235–242、5m 49–50、1d=200），
> OHLC bad=0。机制：正常 cycle ≈2.5s（+1s sleep）vs `cycle_timeout_ms=4000`；超时在 fetch 阶段（约 247 次）→ 整轮无帧无 PG
> （无 serial gap）；超时在循环内 `persist_cycle().await`（约 31 次）→ 在途标的已发 SHM 帧并提交内存 serial、PG 事务被取消
> → 1 个 serial gap（M6 为 fail-open 把 serial/SHM 发布放在 PG 前；旧代码先 PG 后 commit serial）。

#### 目标 / 交付物

1. **超时/部分 cycle 可观测**：`cycle 超时` 计数、取消阶段（fetch/persist）、丢弃标的/行数、超时持续时间进入日志字段/指标，
   可被巡检与验收脚本读取（不再只有一条 WARN）。
2. **超时频率与预算调优**：基于实测（278 次日分布、fetch 慢在哪一源、persist 耗时、连接池/事务批量化空间）给出方案：
   cycle/source 预算参数（D25 热更新 + 用户批准，不硬编码）、per-symbol PG 事务耗时优化或批量策略；
   保持源级超时、cycle 预算校验（≥3×源预算）与陈旧防护语义；更新 `config.toml.example`/README/测试。
3. **超时取消时的 SHM/serial 与 PG 语义**：明确并实现（保留 gap 并计数/告警，或调整提交顺序避免「SHM 已发 / PG 缺行」；
   不破坏 `seq`/`serial` 契约、不补造缺行、不双写）；更新 `docs/a-online-frame-contract.md` / `docs/a-online-track-c.md`。
4. **验收口径固化**：`docs/a-online-s2-close-checklist.md`：serial gap 必须可解释为「单 code 单 serial + `cycle 超时` 证据」
   或 PG 写失败 fail-open；未解释 gap / 值损坏 / OHLC 异常仍硬门失败。
5. **可选评估**：M7 recorder 首日 2,621 parts / 98.4 MB 的小文件数量（flush_secs/分片参数，热更新）是否调整（可另列）。

#### 设计决定（v0.8，2026-12-22 展开 Part A）

- **可取消安全进度**：`Pipeline` 直接持有 `CyclePhase`/`CycleProgress`（fetch → persist → Idle，in_flight_symbol、
  symbols_committed/symbols_done），硬取消 drop future 后仍可读；抽成公开类型 + `CycleProgress::timeout_report`。
- **结构化日志 + 指标文件**：每次超时一条 `cycle 超时` WARN（`phase`/`cooperative`/`elapsed_ms`/`symbols_*`/
  `pg_rows_dropped`/`expected_serial_gaps`/`inflight_symbol`/`timeouts_total`）；每轮结束原子写
  `metrics_path`（默认 `cycle_metrics.json`，D25 可配置/环境变量/热更新，空串禁用，写失败 fail-open）。
- **取消语义：保留 gap + 计数 + 定位 in-flight + 不补造**，不改变 M6「SHM → 内存 serial → PG」顺序。
  新增**协作停止** `run_cycle_until(now_ms, deadline)`：逐标的循环顶部检查 deadline，到期在**标的边界**停
  （不发帧/不提交 serial/不写 PG，`timeout_stopped=true`、`symbols_skipped`），常规超时因此 0 gap；
  `tokio::time::timeout` 保留为硬取消兜底：fetch 阶段 0 gap；persist 在途 1 code 缺 1 serial（PG 缺行），
  由日志/指标解释，不重放不双写。`run_cycle(now_ms)` 签名与语义不变（= deadline None）。
- **不改默认运行参数**（`cycle_timeout_ms=4000`、`source_timeout_ms=800`）；T2 调优需 ops 诊断 + user 批准，
  T5 可选，均列 Part B 第二批。契约细节见 `TODO-M8.md` §2。

#### 不做

- 不改 broker/THS/EC/真钱参数；不改 PG schema；不扩 watchlist；不引入新外部拉取点/新入站端口；
  不在本 M 直接部署（需 ops 按流程）；不改 `docs/a-online-frame-contract.md` 已签核字段号/语义（除取消语义澄清）。

#### 验收标准

- 单测/集成测试覆盖超时取消场景（fetch 阶段整轮取消、persist 阶段取消），断言可观测计数与 serial/SHM/PG 一致性行为；
  一个交易时段实测验证超时计数、丢弃量、gap 数与日志/指标一致；配置热更新/非法值保留旧值有测试。
- 文档同步（frame-contract / activation / close-checklist / README/CHANGELOG）；`scope_check(M8)` PASS；证据入 `docs/evidence/M8.jsonl`。
- 详细 TODO 见 `TODO-M8.md`（排期开工前由 plan 展开/签核）。
- **分批与验收（2026-12-22）**：Part A（T1 结构化日志+`cycle_metrics.json`、T3 协作停止/保留 gap 语义、
  T4 验收口径 + 测试/文档）已 red→green→verify 通过并验收；**Part B（T2 预算/耗时调优与交易时段实测、
  T5 recorder 分片评估可选）转后续 M9 第二批**（依赖 ops 只读诊断 + user 批准预算变更，默认 4000/800ms 未改）。
  Cargo 版本保持 0.7.0（冻结测试断言），CHANGELOG/README 以「M8 Part A（基于 0.7.0）」说明，不 bump。

---

### M10 — `klines` TW 1m P1 根因治理（P2 重开：部分覆盖索引 DDL）+ TW 1m `pg_retention` 清理链路核实（v4）

> 2026-12-24 · D173 / Q-root-129（用户批准 Q-console-030 选项 B）+ main 12-24 告警 `msg-20261224-357915-7x7v`（P1 `babc59555`）。
> **v4 结论（P2 重开）**：12-24 06:2xZ 自检 P1：console `tw_intraday` 真实 SQL
> `SELECT max(ts), count(DISTINCT code) FROM klines WHERE market='tw' AND period='1m'` 在高 IO
> （leaf PSI full avg10=41.28 / load 6.13）下耗时 **25.2 s**（数据正常，05:30Z=TW 收盘 200 codes；`op-my16l44o` 06:33Z
> PSI some avg10=42.31 / full avg10=32.58 / load 6.68 / `SELECT 1` 88 ms/489 ms）。12-23 05:11Z 低 IO 52.010 ms 走
> 158 MB `klines_pkey`（Heap Fetches 0 / shared hit=1401）仍成立，但高 IO 下无足够余量；v3「P2 撤回/取消」被取代。
> **最小 DDL**：`CREATE INDEX CONCURRENTLY idx_klines_tw_1m_ts_code ON public.klines (market, period, ts) INCLUDE (code)
> WHERE market='tw' AND period='1m'`（不进 migrations、psql 事务外；无 `IF NOT EXISTS` 以免跳过 INVALID 残留；
> 回滚 `DROP INDEX CONCURRENTLY IF EXISTS public.idx_klines_tw_1m_ts_code`；只加索引、不删行、不 VACUUM、不改表结构）。
> **当前只读/规划阶段：不改 schema、不执行 DDL、不跑写 SQL、不改代码、不部署；执行只能由 `ops@infra` 低峰
> `ops_request → 批准 → ops_apply`。**

#### 背景与实测（v4）

- console `/api/v2/ops` `freshness[source=tw_intraday]` 查询（psycopg 服务端聚合，5 s 预算）：
  `SELECT max(ts), count(DISTINCT code) FROM klines WHERE market='tw' AND period='1m'`。
  - 12-23 01:57:55Z P1（`psql 查询超过 5 s`，当时 P4 历史下载高 IO）；12-23 05:11Z 低 IO 实测 52.010 ms
    （`Index Only Scan using klines_pkey`，Index Cond market/period，rows=155548，Heap Fetches 0，shared hit=1401；
    表 448 MB = heap 257 / indexes 192；`klines_pkey` 158 MB `(market, code, period, ts)`；`idx_klines_ts` 34 MB；
    allvis 0.9741，autoanalyze 05:01Z）；`max(ts)` 单查 759.767 ms 更慢，不建议改写。
  - **12-24 06:2xZ P1 `babc59555`：同一 SQL 25.2 s**（PSI full avg10=41.28 / load 6.13；数据正常）→ P2 重开。
- **TW 1m `pg_retention` 清理链路（§8）**：policy `klines:1m:tw` 7 天 / enabled / allow_migrating / batch 10000 /
  `verify_existing`（canonical `tw/bars_1m` 8 列）；`pg-retention.timer` 每日 10:20 UTC → `/home/jas/bin/pg_retention_daily.sh`
  → `pg_retention.py --config docs/retention-policy.yaml --json --start "$S" --end "$E" --apply --status-file
  /home/jas/data/state/pg_retention_status.json`（S=21 天前/E=昨天；**已是 `--apply`，非 dry-run**）。
  `op-my0xm7hd` 12-24 02:21Z 只读：状态生成于 12-23 10:44:46Z，`mode=apply`、`exit_code=3`、
  `summary={empty:83, migrating:9, no_dataset:21, verified:5, verify_failed:3, within_retention:26}`（3 项 verify_failed
  属其它表，明细及 `klines:1m:tw` 分项待只读解析）；12-22 轮次 `exit 3`（verify_failed=2/migrating=8）。
  **`klines:1m:tw` 是否正常删除、12-15/12-16 过期日是否仍保留：尚无日志证据，按 fail-closed 待核实**；
  只有只读 verify-only 全 `verified` 且确认未删，才允许同窗口独立 scoped apply（不改 7 天、不绕过守卫）。

#### 目标 / 交付物（v4）

1. **plan v4 文档/DDL 草案（本次，已完成）**：`docs/klines-tw-1m-index.md` v4（P2 重开理由、最小 DDL + rollback、
   锁/IO/失败残留、预检→基线→应用→复核→回滚执行单、`ops_request` 建议、retention 核实结论/对齐点、ETA/分工）；
   `docs/sql/0002_klines_tw_1m_idx.sql` + `_rollback.sql` 恢复 active 草案；`PLAN.md` v0.14 / `TODO-M10.md` v4。
2. **ops 索引 DDL（T8，待 ops@infra 低峰条件窗口执行）**：只读预检（无同名/INVALID 索引、无进行中 CIC、无长事务、
   PSI full avg10 < 15% + load 回落）→ 基线 EXPLAIN → `CREATE INDEX CONCURRENTLY`（首选 2026-12-24 11:00–12:30Z /
   19:00–20:30 CST；备选 12-25 00:30–01:15Z 或周末；避开 05:55–06:15Z TW 重建、07:00Z A 股 finalize、
   09:40–10:40Z archive/export/retention；不与 VACUUM/retention 并发）→ 只读复核（valid/ready、大小约 7–12 MB、
   行数/范围不变、真实 SQL 走新索引、低负载 <0.2 s（目标 <100 ms）、Heap Fetches 接近 0、shared hit 显著 <1401、
   `/api/v2/ops` 200 + `tw_intraday.latest` 非空）→ 失败先回滚（只删索引）再上报。
3. **TW 1m 清理链路（T5，待 ops 只读 + 条件 scoped apply）**：只读解析 `pg_retention.log`/状态 JSON 中
   `klines:1m:tw` 分项 + 当前水位 + `--verify-only --json`；仅全部过期日 `verified` 且确认未删才 scoped `--apply`
   （独立 status 文件 `/home/jas/data/state/pg_retention_tw_apply_20261224.json`；按执行日 `today-7` 重算日期；
   任何 `verify_failed/missing_unit/failed` 停止并上报）；受控定期 apply 机制维持现状不变（加固另报批）。
4. **对齐与收口（T9/T10）**：与 plan@market_data 对齐（经 main 转达；§8.5：retention 现状/待修项/同窗口动作/
   `period` vs `interval` 文档漂移/owner ETA）；apply 后 1h 内只读复核 + 下一 selfcheck tick + 12-25 06:00Z 后/下一高 IO
   时段复测同一 SQL；证据回填 `docs/klines-tw-1m-index.md`。

#### 分工与 ETA（2026-12-24 UTC）

- plan@stock_a_spider：DDL/文档 v4 **已完成**（~07:00Z 交 main）。
- main：转达对齐点到 plan@market_data，转 ops@infra 发起独立 `ops_request`（DDL 与 retention 分开）。
- ops@infra 只读预检/基线 EXPLAIN/日志解析/verify-only：可立即做，ETA 今日 08:00Z 前。
- ops@infra 索引 DDL：前置 PSI/load 达标，**首选今日 11:00–12:30Z（19:00–20:30 CST）**；不达标顺延至下一个低峰。
- TW 1m scoped apply：与索引同窗口、索引后 15–30min，仅条件满足时；verify 失败则停并转 plan@market_data。
- 收口：apply 后 1h 内 + 次日 06:00Z TW 重建后复测（12-25 上午）。

#### 不做

- 不执行 DDL（由 ops 走审批执行）、不 `VACUUM (ANALYZE)`/`VACUUM FULL`、不改 schema/`migrations/0001_init.sql`；
  不改 console 接口字段/超时语义、不加 expected；不改 `retention_days`（7 天）、不绕过 retention 守卫、不删行/不手改 DB；
  本 M 不改 `src/**`/`tests/**`/`Cargo.*`/config；不碰其它仓；不 push、不部署。
- 本 M docs/ops-only，`tdd: false`，无需 spawn todo/test 写代码。

#### 验收标准

- [x] `docs/klines-tw-1m-index.md` v4 含 25.2 s 证据/PSI/load、低 IO 52.010 ms 基线、P2 重开理由、最小 DDL + rollback、
  锁/IO/失败残留评估、ops 执行单与 `ops_request` 建议（target/command/reason/rollback）、retention 核实结论与未证实缺口、
  与 plan@market_data 对齐点、ETA/分工；`docs/sql/0002_*` active 一致；`PLAN.md` v0.14 / `TODO-M10.md` v4；`scope_check(M10)` PASS。
- [x] 无 schema 改动、未执行 DDL、未跑写 SQL、无 VACUUM 执行、未部署/未 push。
- [ ] ops T8：预检 + 基线 EXPLAIN + CIC exit0 + valid/ready/大小 + 行数不变 + 复核 EXPLAIN/`/api/v2/ops`。
- [ ] ops T5：`klines:1m:tw` 日志/状态明细 + 水位 + verify-only；scoped apply 仅在全部 `verified` 时执行（失败 fail-closed 上报）。
- [ ] T9 高 IO 复验与只读收口；T10 与 plan@market_data 对齐答复回写。

### M11 — CI harness 修复（`__pycache__` 脏树 + macOS PEP 668 duckdb 安装）

> 2026-12-23 · CI run 50806495597（head `fbe0358`）triage + main 授权（msg-20261223-465511-f1ut）。
> **范围仅 CI/仓库卫生：不改业务源码、不改运行参数、不部署、不 push。**

#### 背景（只读 triage）

- ubuntu `Test` job 的 `Verify package`（`cargo package --locked`，ci.yml:51）exit 101：前一步
  `python3 -m unittest discover -s tests/python -p 'test_*.py' -v` 生成 3 个 `__pycache__/*.pyc`
  （`python/__pycache__/trade_cn_shm.cpython-314.pyc`、`tests/python/__pycache__/test_trade_cn_book_recorder.cpython-314.pyc`、
  `tests/python/__pycache__/test_trade_cn_shm.cpython-314.pyc`），而 `.gitignore` 仅 `/target`、`/config.toml`
  → 工作树变脏，`cargo package --locked` 拒打包。
- macos `Test` job 的 `Install duckdb`（`python3 -m pip install duckdb`，ci.yml:42）exit 1：
  `error: externally-managed-environment`（PEP 668，Homebrew Python），后续步骤全部 skip。
- `PostgreSQL integration tests` success；rerun 同一 commit 会复现 → 需新 commit 修复。

#### 目标 / 交付物

1. `.gitignore` 追加 `__pycache__/` 与 `*.pyc`。
2. `ci.yml`：Python 测试步骤加 `PYTHONDONTWRITEBYTECODE: 1`（或 `python3 -B`）；duckdb 安装改用 venv
   （`python3 -m venv ...` + `.venv-ci/bin/python -m pip install duckdb`）或 `actions/setup-python`；
   不使用 `--break-system-packages`；`cargo package --locked` 不改 `--allow-dirty`；ubuntu 与 macos 都要绿。
3. 本地验证（todo lane）：Python 测试后工作树无残留、干净树 `cargo package --locked` exit 0、`cargo test` 不回归、
   `ci.yml` YAML 语法检查；证据 `docs/evidence/M11.jsonl`。

#### 不做

- 不改 `src/**`、`tests/**`、`Cargo.*`、`migrations/**`、`config.toml.example`、`release.yml`；不改业务逻辑/依赖版本/运行参数；
  不 push、不部署。

#### 验收标准

- `.gitignore` 与 `ci.yml` 改动符合上述；本地验证证据入 `docs/evidence/M11.jsonl`；`scope_check(M11)` PASS；
- commit 经用户/main 批准（CI 绿由用户 push 后新 run 验证）。

---

### M12 — R-CON-01 权益读模型/环境维度契约（equity_daily env 键、账户口径、切换连续性/回滚）

> 2026-12-30 · main 10:20Z 全新 Console 接口需求第一批 R-CON-01 + proxy 10:02Z/10:32Z/10:34Z 审核要求 +
> main 10:45Z 任务号分配 + main 11:00Z 批准离线契约（用户已授权模块间提/实现必要接口；离线 TDD；不部署/不改 live/PAUSE/ARM）。
> **任务号**：main 10:45Z 分配 plan@stock_a_spider M11，但 M11 已被 12-23 CI harness 占用（`TODO-M11.md`）；
> 本 M 使用 **M12**（已报 main；如需改号按 main 指示）。关联：market_data **M283**（export 锁/重试/告警 + 最小 writer 规格）+
> **M284**（EquityBatch/snapshot exporter + equity EnvRegistry seed）；infra **M95**（EnvRegistry 格式 + 快照交付）。
> **核心结论**：`equity_daily` 现 10 列、PK `(trade_date,market,account)` 无法区分同名账户跨环境（`crypto/perp_combo` = paper + 150U live）；
> 采用 additive `env_class/env_sub` + 新 PK `(trade_date,market,account,env_class,env_sub)`（S1），旧 215 行空串=legacy_unknown
> 不推断、不进 sim/live 视图；新 writer（market_data）按配置 env 键 UPSERT，防跨环境覆盖；旧 console 唯一写者（leaf 8501）在
> OP-CLEAN-1 hold 下保持，切换走 shadow 只读比对→审批→≤1 writer 原子切换→多日核验→回滚（保留历史行，旧 console 恢复须用户明批）；
> 不批新 writer 则冻结口径 B（展示实际日期 ≤2026-12-30）。

#### 交付物

1. `docs/equity-daily-env-schema.md`：现状（ops 10:58Z 实测：count=215、max 12-30、活跃 5/休眠 3 账户）、S1/S2/S3 键方案、
   env 账户映射与 effective 范围、历史 env 规则（不推断/legacy_unknown/quarantine）、EquityBatch/quarantine/错误语义、
   切换连续性与回滚、验收清单、分工/依赖/U。
2. `docs/sql/0003_equity_daily_env.sql` + `0003_equity_daily_env_rollback.sql`：active 草案（不进 migrations；
   回滚含跨 env 重复行 RAISE 保护，不删行；仅 ops 审批后执行）。（**2026-12-31 G18：S1/0003 已 SUPERSEDED、禁止执行；权威 DDL 改为 market_data §2 新表 `equity_daily_env`，见 § M13；本项仅作历史记录。**）
3. **离线契约实现与测试（离线 TDD，不连 PG/不写生产 DB）**：只读契约校验器/样例 fixtures（EquityBatch Envelope/rows/coverage/
   quarantine、EnvRegistry equity seed 含 effective 范围、legacy_unknown 规则、跨环境同名账户/同 COID 隔离、脱敏、回放）
   + Python 测试与证据 `docs/evidence/M12.jsonl`；不部署、不改 live/PAUSE/ARM、不 push。
4. 与 M283/M284/M95 双向确认（经 main 转达；注册表/快照包格式引用 M95，不另造平行文档）。

#### 不做

- 不执行 DDL/不改 schema/不跑写 SQL/不删行；不改 `migrations/**`；不部署/不 ssh/不 push；
- 不写生产 writer/exporter（归 market_data M283/M284）；不恢复旧 console；不顺带执行 OP-CLEAN-1；
- 不改 live/PAUSE/ARM；不阻塞 ops 窗。

#### 验收标准

- [x] `docs/equity-daily-env-schema.md` + `docs/sql/0003_*` active 草案 + `PLAN.md` v0.15 / `TODO-M12.md` 落盘；`scope_check(M12)` PASS。
- [ ] 离线契约实现 + TDD 测试 green + `docs/evidence/M12.jsonl`（离线、无生产 DB、无部署）；目标 ≤2026-12-30 15:00Z。
- [ ] 与 market_data M283/M284、infra M95 双向确认；ops T2 只读抽取 console 配置与基线（待 proxy/user 明批或只读快照）；
  T5 DDL 迁移与 T7 切换核验另走 ops（本 M 只交契约/离线验收）。

---

### M13 — G18 SUPERSEDED 标注 0003 equity DDL 草案（docs-only）

> 2026-12-31 · 用户 item 32 决定（权益生产切换走方案 A：新建 `equity_daily_env` 表 + market_data 新 writer）+
> G18 resolved（data-main 04:30Z 标 SUPERSEDED；infra/ops-main 03:00Z 确认不执行旧 DDL）+ data-main item 234。
> **结论**：stock_a_spider M12 的 S1 方案（ALTER 旧 `equity_daily` 加 `env_class/env_sub` + 换 PK）与旧 `equity_daily` 冻结只读的方案 A 互斥；
> 用户已批方案 A，权威 DDL/契约为 `market_data/docs/equity-env-schema-20261230.md` §2（`CREATE TABLE stock_a_spider.equity_daily_env`，
> PK `(trade_date, env_class, env_sub, market, account)`）；本仓 0003 ALTER 草案整体作废、仅留历史参考、禁止执行。
> （2027-01-01 M22 命名校正注：实际对象为 database `stock_a_spider` / schema `public` / 表 `public.equity_daily_env`，OP-B `op-mybx7hkf-7b8b27` 2026-12-31 已建表；上文为 M13 原文，不改写。）

#### 交付物

1. `docs/equity-daily-env-schema.md`：顶部 SUPERSEDED（G18）横幅与指针（保留历史文本；修正「推荐 S1 / active draft / S2 不推荐」等与方案 A 冲突的措辞）。
2. `docs/sql/0003_equity_daily_env.sql` + `0003_equity_daily_env_rollback.sql`：文件头 SUPERSEDED 标注 + fail-closed 安全门
   （`DO $$ RAISE EXCEPTION ... $$` 置于 `BEGIN;` 后，即使误执行也立即中止、不执行任何历史 DDL）；保留历史 DDL 文本。
3. `PLAN.md` v0.16 / `TODO-M13.md`；证据 `docs/evidence/M13.jsonl`；docs-only 本地提交（不 push，经 commit_request 由 data-main 审批）。

#### 不做

- 不执行 DDL / 不改 schema / 不改旧表 / 不删行 / 不删历史文件；不改 `src/**`、`tests/**`、`migrations/**`、`python/**`；
- 不改 `docs/agent-questions.md`（已跟踪且无改动，plan 无写权限）；不部署/不 ssh/不 push；不碰其它仓。

#### 验收标准

- [x] 三份文件按 G18 明确标 SUPERSEDED 并指向 `market_data/docs/equity-env-schema-20261230.md` §2（方案 A 新表 `equity_daily_env`），历史草案文本保留。
- [x] SQL 加 fail-closed 安全门；现有离线契约测试（`tests/python/test_equity_contract.py`）仍全绿；无 schema/代码/测试改动。
- [x] `scope_check(M13)` PASS；证据 `docs/evidence/M13.jsonl` exit 0；不 push。

---

### M14 — README/归档文档真源盘点第一轮（docs-only）

> 2026-12-31 · 用户 item 242（data-main 派发）：第一轮真源盘点 README / 归档与历史文档（docs-only）。
> **结论/范围**：`README.md` 顶部加 `last_verified: 2026-12-31` 块与当前真源指针（`PLAN.md` v0.17；权威权益 DDL/契约
> `market_data/docs/equity-env-schema-20261230.md` §2 方案 A 新表 `equity_daily_env`；旧 `docs/equity-daily-env-schema.md` +
> `docs/sql/0003_equity_daily_env*.sql` = SUPERSEDED、禁止执行；真源清单与关键文档）；新增第一轮清单
> `docs/truth-inventory-20261231.md`（file → last_verified → current/historical/SUPERSEDED → 权威指针；生产状态一律「待 ops 只读确认」）；
> 仅最小修正 README 事实缺漏（结构树补 `lib.rs`/`symbol.rs`），不重写全文。

#### 交付物

1. `README.md` 顶部 `last_verified` 块 + 最小事实修正（不改写历史章节）。
2. `docs/truth-inventory-20261231.md`：覆盖 README、PLAN、`docs/equity-daily-env-schema.md`、`docs/sql/0003_*`、
   `docs/klines-tw-1m-index.md`、`docs/sql/0002_*`、`docs/agent-questions.md`（tracked 未改动，仅列清单）、Track C `docs/a-online-*.md`、
   TODO/handoff/evidence/`CHANGELOG.md` 等；注明本仓无 `docs/index.md`、无 `docs/archive/`；生产状态一律标「待 ops 只读确认」。
3. `PLAN.md` v0.17 / `TODO-M14.md`；证据 `docs/evidence/M14.jsonl`（grep / diff-check / 文档存在性核对）；
   `scope_check(M14)` PASS；本地 docs-only 提交经 `commit_request` 由 data-main 批准（不 push）。

#### 不做

- 不改 `src/**`、`tests/**`、`Cargo.*`、`migrations/**`、`python/**`、`config.toml.example`；不改 schema/不执行 DDL；
- 不改 `docs/agent-questions.md`（tracked 未改动，plan 无写权限）；不改既有 `docs/evidence/**` / handoff；不删历史文件；
- 不重写 README 历史章节；不部署/不 ssh/不 push；不碰其它仓；不主张任何生产状态（全部「待 ops 只读确认」）。

#### 验收标准

- [x] `README.md` 顶部 `last_verified: 2026-12-31` 块含 PLAN 指针（M1–M13 已验收/提交；M10 planned 只读规划 v4；M12 R-CON-01 契约；M13 G18 SUPERSEDED 标注）、权威权益 DDL 指针（`market_data/docs/equity-env-schema-20261230.md` §2 方案 A 新表 `equity_daily_env`；旧表冻结只读）、SUPERSEDED 警示（禁止执行；fail-closed RAISE gate）与真源清单/关键文档指针。
- [x] `docs/truth-inventory-20261231.md` 覆盖指定文件，逐行含 last_verified=2026-12-31 / 状态 / 权威指针；生产状态标「待 ops 只读确认」；`docs/agent-questions.md` 仅列清单未改动。
- [x] 无代码/测试/schema/DDL 改动；`scope_check(M14)` PASS；证据 `docs/evidence/M14.jsonl` exit 0；不 push。

---

### M15 — docs 真源收口（docs-only）

> 2026-12-31 · 用户晚指示（item 280，data-main 派发；audit 连续 FAIL 均为文档真源类）：本仓 M14 已做 README 顶部 `last_verified` 块 +
> `docs/truth-inventory-20261231.md` 盘点；M15 补齐文档索引真源与各文档头部标注（docs-only，`tdd: false`）。
> **结论/范围**：新增 `docs/index.md`（文档索引唯一真源：主题→权威文档→`last_verified`→owner + 文档规则段）；
> 权威/现行文档头部加 `last_verified: 2026-12-31`；historical 文档头部加状态行（不改正文）；SUPERSEDED 文档（`equity-daily-env-schema.md`、
> `docs/sql/0003_*`）M13 已标；`docs/truth-inventory-20261231.md` 增补；不删不搬文件（不建 `docs/archive/`）、不改 `docs/evidence/*` 与 `docs/milestones/*`。

#### 交付物

1. `docs/index.md`：一页真源表 + 文档规则段（PLAN 里程碑状态真源 / `docs/index.md` 文档索引真源 / handoff 冻结证据 /
   `docs/evidence` 机器写入不手改 / 历史归档口径 / 新改权威文档必须带 `last_verified: YYYY-MM-DD` 实际核实日期不编造 /
   只改真源不新增平行文档 / 过时标 SUPERSEDED → 现行真源）。
2. 头部 `last_verified: 2026-12-31`：`PLAN.md`、`docs/a-online-frame-contract.md`、`docs/a-online-client.md`、`docs/a-online-track-c.md`、
   `docs/a-online-recording.md`、`docs/klines-tw-1m-index.md`（`README.md` M14 已有，核对格式）；historical 头部状态行：
   `docs/a-online-inventory.md`、`docs/a-online-switch.md`、`docs/a-online-activation.md`、`docs/a-online-s2-close-checklist.md`
   （`docs/equity-daily-env-schema.md` + `docs/sql/0003_*` M13 已标 SUPERSEDED，核对即可）。
3. `docs/truth-inventory-20261231.md` 增补（`docs/index.md`、M15、TODO-M14 historical、历史文档头部标注口径）；`PLAN.md` v0.18 / `TODO-M15.md`；
   证据 `docs/evidence/M15.jsonl`；`scope_check(M15)` PASS；本地提交经 `commit_request` 由 data-main 批准（不 push）。

#### 不做

- 不改 `src/**`、`tests/**`、`Cargo.*`、`migrations/**`、`python/**`、`config.toml.example`；不改 schema/不执行 DDL；
- 不改 `docs/evidence/*`、`docs/milestones/*`（机器写入/冻结证据）；不改 `docs/agent-questions.md`；不删历史文件、不物理搬家；不重写文档历史正文；
- 不部署/不 ssh/不 push；不碰其它仓；不主张任何生产状态（全部「待 ops 只读确认」）。

#### 验收标准

- [ ] `docs/index.md` 存在且含真源表（主题/权威文档/last_verified/owner）与文档规则段；全部链接目标存在；不含重复的平行索引。
- [ ] 指定权威/现行文档头部均含 `last_verified: 2026-12-31`；指定 historical 文档头部含 `historical` 状态行；`equity-daily-env-schema.md` + `docs/sql/0003_*` 顶部 SUPERSEDED 仍在；只有头部标注，正文语义未改（`git diff` 核对）。
- [ ] 无代码/测试/schema/DDL 改动；`docs/evidence/**`、`docs/milestones/**`、`docs/agent-questions.md` 未改；未删文件；`scope_check(M15)` PASS；`docs/evidence/M15.jsonl` 最新证据 exit 0；不 push。

---

### M16 — P0 #1 SHM writer epoch 重启/seq 复位丢新 epoch 帧（TDD）

> **状态：已验收/已提交/已合并**（lane `stock_a_spider-M16-d0eac6` commit `af81515d`；merge commit `e8a6a682`；approval `ap-mybwm7w9-558584`；lane released；post-merge E19 回归 + E20 PG 12 passed exit 0；品味评分 🟢）。
> 2027-01-01 · audit item 309（data-main 派发；用户 @everyone 代码自审）P0 #1。源码复核：`src/publisher.rs:163-168,299-304`（每 epoch `seqs` 清空、seq 从 1 起）
> + `src/shm.rs:330-353`（几何匹配复用 ring、保留 write_count/槽内容）+ `src/shm.rs:668-684`（`read_since` 混扫旧+新帧，新 epoch seq≤旧 cursor/expected 被 `continue` 丢弃）。
> **Linus 式方案（最少特例）**：epoch 变更即新 epoch 独占 ring——`ShmWriter::create` 复用分支写 `epoch+1` 且 `write_count=0/dropped=0` 并清零全部槽头（旧 epoch 帧不可见）；seq 仍每 epoch 从 1 起；
> header 64B 布局不变（不用 reserved）；`read_since` 扫描逻辑不改（epoch 隔离由写者重置保证）；旧 reader 仍 `Stale`，按既有契约 reopen + cursor 清零。

- 交付物：`src/shm.rs`（create 复用分支清环）+ `src/publisher.rs`（如注释需同步；不改 seq 逻辑）+ 测试（新 `tests/shm_epoch_restart.rs` 非 PG；更新 `tests/shm_ring.rs` 旧契约断言、`tests/shm_publish_integration.rs` 重启测试）+ 文档 `docs/a-online-client.md` §1.3/§3.4。
- 验收：重启（同 root 再 `Publisher::new`）与热切换（`set_enabled(false→true)`）后 `read_since(0, SymbolId(1))` 返回新 epoch 帧（seq=1、新值/新 ts）且仅本 epoch 帧；旧 reader 持旧 cursor 调 `read_since` 返回 `Stale{旧,新}`；reopen + cursor=0 拿全量新帧；`write_count` 新 epoch 从 0 计；`symbols_sha`/符号表 append-only 不变。
- 不做：不改帧格式/64B header 布局；不改 Python 扫描逻辑（`tests/python/test_trade_cn_shm.py` 全量回归绿）；不改符号表；不部署/不 push。

### M17 — P1 #2 `finalize_day` 误收 W1/Month1 bar（TDD）

> **状态：已验收/已提交/已合并**（lane `stock_a_spider-M17-f12a91`；lane commit `0663f6ea`（经 rebase 到 canonical `0054dc2` 去 src/frame.rs 等价 no-op；approval `ap-myby3g6o-972c20`，5 files）；merge commit `bea2351e5e7ef307356d4755c1aed6d7b83f391b`；lane released；post-merge E13 scoped 回归 exit 0 + E14 kline_finalize 5 passed exit 0；品味评分 🟢）。
> 2027-01-01 · audit item 309 P1 #2。源码复核：`src/kline.rs:202-218`（`bar.ts ∈ [day_start, day_start+DAY)` 即收），W1/Month1 的 ts=周/月起点，
> 周一/1 号落在窗口 → 被提前 finalize 移除、随后被新 bar 覆盖；`src/kline.rs:280-303`（`bar_start_for`）。
> **方案**：`finalize_day_with_symbols` 只收「归属该交易日」的 bar：period ∈ {M1,M5,M15,M30,M60,D1} 且 `bar.ts ∈ [day_start, day_start+DAY)`；
> W1/Month1 不收（走 `feed` 新周期首个样本 rollover，或 `finalize_all` 收尾）；`closed_days` 对当日在 `self.bars` 有任意 bar 的标的都插 `(symbol, day_start)`（收盘后同日样本仍被忽略，含只配 W1/Month1 的标的）。

- 交付物：`src/kline.rs` + 新测试 `tests/kline_finalize.rs`（非 PG）。
- 验收：周一 `finalize_day(周一零点)` 不含 W1 bar（只含 M1/D1 等）；W1 bar 保持 active；周一晚些样本被 closed 忽略；周二样本更新同一 W1；下周一开盘首个样本 rollover 才收上周 W1（ts=上周一）；
  Month1 同理（1 号 finalize 不含 Month1）；仅 `[W1]`/`[Month1]` 配置下 `finalize_day` 返回空但当日 closed 标记生效；D1 与 `finalize_all` 回归不变。
- 不做：不引入交易日历/不按「周五收盘」提前收 W1（保持 rollover 语义）；不改 scheduler/pipeline。

### M18 — P1 #3 price≤0 行情污染 bar/SHM（TDD）

> **状态：已验收/已提交/已合并**（lane `stock_a_spider-M18-7ad202` commit `813de0a5`；merge commit `67437b7b6c1766c491ea64a6073011c31dac607f`；approval `ap-mybzfd28-3870fc`；lane released；post-merge E10 scoped 回归 + PG pipeline_price_validation/pipeline_integration exit 0；品味评分 🟢；非阻塞观察：有效价谓词三处重复，出现第 4 处再收公共函数）。
> 2027-01-01 · audit item 309 P1 #3。源码复核：`src/source/mod.rs:125-132`（空/`-`→0.0，停牌语义保留）；`src/pipeline.rs` 只判日期 stale，未校验 price>0，
> 0 价进入 `KlineAggregator`（`src/kline.rs` `start_bar/feed` 用 `quote.price.expect`）→ 0 价 bar 与 SHM `last_e8=0`；`src/publisher.rs:406-408` `LAST_MISSING` 只判 None/非有限。
> **方案**：pipeline 是校验边界——`quote.price` 缺失/非有限/≤0 → 按 stale 跳过（`stats.stale+=1`；无 SHM quote/tick/bar 帧、不喂 aggregator、不推进 serial/volume、不写 PG）；
> aggregator `feed` 防御性忽略无效价样本（返回空、不改/不建 bar）；`build_quote` `LAST_MISSING` 口径扩为 price 缺失/非有限/≤0（直接调用 publisher 时语义一致）。源 `parse_f64` 不改（停牌 0 价解析保留）。

- 交付物：`src/pipeline.rs`（校验 + `CycleStats.stale` 注释）、`src/kline.rs`（feed 防御）、`src/publisher.rs`（LAST_MISSING 口径）、新测试 `tests/kline_price_guard.rs`（非 PG）+ `tests/pipeline_price_validation.rs`（PG `#[ignore]`：零价标的不发帧/不写 PG、`stale` 计数、有效标的照常；`... --ignored` 本地 PG 实跑）+ 必要时 `docs/a-online-frame-contract.md` flags 口径。
- 验收：price=0 / 负数 / NaN / None 样本不建 bar、不改已有 bar、不 rollover；随后有效样本正常建 bar；pipeline 中零价标的 `stale+=1` 且无帧无 PG；`LAST_MISSING` 对 price≤0 置位；停牌 `-`→0.0 解析既有测试仍绿。
- 不做：不改 `parse_f64`、不改源解析字段语义、不新增 `CycleStats` 字段（复用 `stale`）、不改帧结构。

### M19 — P1 #4 Close 分支/PgPool 无超时可永久阻塞主循环（TDD）

> **状态：已验收/已提交/已合并**（lane `stock_a_spider-M19-cef363` commits `cddd9045` + `5559b07`（TODO 冲突标记修）；merge commit `3af54d4423e886f83b7919b071c31079e7397795`；approvals `ap-mybyete7-6cd1e2` + `ap-mybykd68-b7ffb8`；lane released；post-merge E19 scoped 回归 + PG db_timeouts exit 0；品味评分 🟢；测试 re-baseline：acquire 1500ms/connect 重试 3 次/上界 6000ms、statement_timeout pg_sleep(3)+上界 2500ms）。
> 2027-01-01 · audit item 309 P1 #4。源码复核：`src/main.rs:228-264`（Close 分支 `finalize_day`/`run_retention` 无 timeout）+ `src/db.rs:67-70`（`PgPoolOptions` 无 `acquire_timeout`/`statement_timeout`）。
> **方案**：lib 新增 `pipeline::{CloseStep, run_close_step}` 包装 `tokio::time::timeout`；main Close 分支两处调用走该包装（Done→mark；TimedOut/Failed→warn 不 mark，下一轮按 `close_tasks_pending` 重试）；
> 配置新增 `close_task_timeout_ms`（默认 30000，热更新安全参数）与 `psql.acquire_timeout_ms`（默认 5000）/`psql.statement_timeout_ms`（默认 10000，结构参数）；
> `Db::connect_with_timeouts` 配 `acquire_timeout` + 连接 `SET statement_timeout`；`Db::connect` 保留默认值。

- 交付物：`src/config.rs`、`src/db.rs`、`src/pipeline.rs`、`src/main.rs`、`config.toml.example`；新测试 `tests/close_timeout.rs`（非 PG：never-returning stub 超时 + 主循环 Close 重试推进）、`tests/db_timeouts.rs`（PG `#[ignore]`：statement_timeout 生效/中断 `pg_sleep`、占满池后 acquire 超时）；`tests/config_reload.rs`（如需同步新字段热更新断言）。
- 验收：`run_close_step(50ms, pending())` <500ms 返回 `TimedOut`；脚本化 stub（前两轮 pending、第三轮 Ok）3 轮在有限时间推进并仅第三轮 mark 成功；`close_tasks_pending` 超时/失败为 true；
  `Db::connect_with_timeouts(120ms)` 下 `SELECT current_setting('statement_timeout')` 含 `120ms` 且 `pg_sleep(1)` 快速 Err、后续查询恢复；池占满后 acquire 约 acquire_timeout 超时；配置默认/非法/热更新符合契约；取消安全（超时 drop 后重试依赖现有 finalized 幂等与 PG upsert 幂等）。
- 不做：不改 `Pipeline` 的 PG 写语义/事务边界；不改 `Db` 公开方法既有签名语义；不改调度时段；不部署/不 push。

### M20 — P1 #5 东财第三源串行 N HTTP 在 800ms 预算内必超时（TDD）

> **状态：已验收/已提交/已合并**（lane `stock_a_spider-M20-c503ec`；lane commit `2a27ff90`（经 rebase 到 canonical `0054dc2` 去 src/frame.rs 等价 no-op；approval `ap-myby3id4-8f3a81`，6 files）；merge commit `92409ad739dc52444a87436bbf6355860c41b237`；lane released；post-merge E11 scoped 回归 exit 0 + E12 eastmoney_concurrency 6 passed exit 0；品味评分 🟢）。
> 2027-01-01 · audit item 309 P1 #5。源码复核：`src/source/eastmoney.rs:55-102`（`for symbol { fetch_one.await }` 串行）+ `src/source/fallback.rs:184-195`（每源共享 `source_timeout_ms=800` 预算）：≥4 只必被取消。
> **方案**：`EastmoneySource::fetch_quotes_inner` 并发发起全部单只请求（`tokio::task::JoinSet`，每标的一 task），按请求 `symbols` 顺序组装结果；
> 任一标的 `Err` 或 `Ok(None)`（缺标的 → 批量 `Unavailable`）即 `abort_all` 早退返回（不等待慢请求，fallback 立即切下一源）；空请求不发 HTTP；不引新依赖（tokio 已有 rt/time）。

- 交付物：`src/source/eastmoney.rs`、`src/source/mod.rs`（模块注释同步「单只循环」→并发）、新测试 `tests/eastmoney_concurrency.rs`（wiremock，非 PG）。
- 验收：5 标的 × 200ms 延迟在 `FallbackChain` `source_timeout_ms=800` 下 `fetch_quote_data` 返回 Ok(5) 且耗时 <800ms（red：串行 ~1000ms 超时 Err）；乱序延迟下结果顺序==请求顺序；1 个 500 + 另 1 个 3s 延迟 → <1s 返回 Err（早退）；1 个 `data:null` + 另 1 个 3s 延迟 → <1s 返回 `Unavailable`；既有 eastmoney/fallback/three_source 测试全绿。
- 不做：不换东财批量端点（`ulist.np` 解析/字段不在本 M）；不改 `source_timeout_ms` 默认值/FallbackChain 预算语义；不改东财解析字段。

---

### M21 — 文档基准 HEAD-agnostic 小修（docs-only；audit item 341 FAIL-1）

> 2027-01-01 · audit-main draw `20261231T180531Z-a85773`（reviewer=Proxy；proxy 已核对）FAIL-1：`docs/index.md:3` 写死
> canonical HEAD `79b7118`（实际 HEAD `a53733d`）；data-main 2027-01-01 派单（item 341）。
> **事实核验**：`git show --stat 79b7118` = M14 docs-only（PLAN/README/TODO-M14/truth-inventory/evidence）；main 上最后改代码的
> 提交是 `ebbd4c7`（M12 离线实现，经 08f2c46 合入）。`README.md` 顶部块仍写 PLAN v0.18/M15 口径（不含 M16–M21）。
> **方案（Linus：消除写死基准）**：`last_verified` 不写 HEAD，写「代码基线 + 其后仅 docs-only 提交 + `git log -1` 为准 +
> 校验方式（`git rev-parse HEAD` 与 `PLAN.md` 状态）」；`docs/index.md` 文档规则同步；`docs/truth-inventory-20261231.md`
> 与索引表同步到 M21；README 顶部块由 main 用 Edit 同步（plan ACL 不可写 README）。
> 口径（三处一致）：代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` 与 `PLAN.md` M1–M21 状态。

- 交付物：`docs/index.md`（line 3 + 文档规则 + 真源表/历史表 + 变更记录）、`docs/truth-inventory-20261231.md`（增补）、`PLAN.md`（v0.20 + M21 行/节 + 变更记录）、`TODO-M21.md`、`docs/evidence/M21.jsonl`（`evidence_run`）；`README.md` 顶部块（main Edit 同步，plan 只读核对；可由 main 单独提交或纳入 M21）。
- 验收：`docs/index.md:3` 与 `PLAN.md` 头部 HEAD-agnostic 口径一致（含 `git log -1`、`git rev-parse HEAD`、`PLAN.md` M1–M21 状态），无 `canonical HEAD` 硬编码；`docs/index.md` 全部链接目标存在；`scope_check(M21)` PASS 且改动仅影响文件；无 `src/**`/`tests/**`/`Cargo.*`/`config.toml.example`/`migrations/**`/`docs/milestones/**`/既有 `docs/evidence/*` 改动；只读 docs 自检与 `git diff --check` exit 0；不 ssh/不部署/不 push。
- 不做：不改代码/测试/配置/schema/DDL；不改冻结 handoff 与既有 evidence 行；不改其它权威文档的带日期核对快照；不重写历史章节；不删文件。

---

### M22 — 权益新表 schema 命名校正：`public.equity_daily_env`（database `stock_a_spider`；docs-only；item 365）

> 2027-01-01 · data-main item 365（OP-B 已成功执行后的文档命名校正；docs-only，`tdd: false`）。
> **事实（ops 回执 `op-mybx7hkf-7b8b27`，2026-12-31T18:54:48Z `exit 0`，`infra/docs/evidence/OPS.jsonl` 第 1961 条）**：新表实际为
> **`public.equity_daily_env`**（database `stock_a_spider` / schema `public`；14 列；PK `(trade_date, env_class, env_sub, market, account)`；
> 2 CHECK（`env_class` / `market_value_status`）；0 行）；旧表 `public.equity_daily` 全程未动（218 行）。权威源已由 `market_data` M306 同步为
> `public.equity_daily_env`（`market_data/docs/equity-env-schema-20261230.md` §2，2027-01-01 last_verified）。
> **问题**：本仓 docs 仍写 `stock_a_spider.equity_daily_env`，易被读成 schema 名（实际无同名 schema）。
> **方案（Linus：只校正命名，不扩范围）**：统一表述「database `stock_a_spider` / schema `public` / 表 `public.equity_daily_env`」；
> 仅改文档/注释指针，不改代码、测试、DDL、配置；不动既有 evidence/handoff 历史行。

- 交付物：`docs/truth-inventory-20261231.md`（清单行 25–27、§3、§4 变更记录、头部）、`docs/index.md`（第 3 行/真源表/历史表/待 ops/变更记录）、
  `docs/equity-daily-env-schema.md`（SUPERSEDED 头部指针）、`docs/sql/0003_equity_daily_env.sql` + `_rollback.sql`（注释/SUPERSEDED 提示文字；
  fail-closed `RAISE EXCEPTION` 门与历史 DDL 原文保留）、`PLAN.md`（v0.21 + M22 行/节 + §5/§6/§7 + M13 一行命名注）、`TODO-M22.md`、
  `docs/evidence/M22.jsonl`（`evidence_run`）；`README.md` 顶部块由 main 用 Edit 同步（plan ACL 不可写）。
- 验收：命名口径 `public.equity_daily_env`（database `stock_a_spider` / schema `public`）在 README/truth-inventory/index/equity-daily-env-schema 头部/0003 SQL 注释/PLAN 一致；
  无 `stock_a_spider.equity_daily_env` 误写残留（历史原文/历史变更记录除外）；0003 SQL fail-closed `RAISE EXCEPTION` 门仍在、DDL 未改；
  无 `src/**`/`tests/**`/`Cargo.*`/`config.toml.example`/`migrations/**`/`python/**`/`deploy/**`/`docs/milestones/**`/既有 `docs/evidence/*` 改动；
  `scope_check(M22)` PASS 且改动仅影响文件；只读 grep 自检 + `git diff --check` + 既有离线契约测试 exit 0；不 ssh/不部署/不 push。
- 不做：不改代码/测试/配置/schema/DDL；不执行任何 SQL/ops；不动冻结 handoff 与既有 evidence 行；不重写 M13/M14/M21 历史正文；不删文件；不碰其它仓。

> （2027-01-01 M23 注记：M16–M20 合并后基线更新为 `813de0a`（M18 修复；merge `67437b7`）；`ebbd4c7` 为 M21 当时事实，保留不改，见 § M23。）

---

### M23 — 代码基线校正为 `813de0a`（docs-only；audit draw `20261231T223528Z-b03717` FAIL-1）

> 2027-01-01 · console-main 抽检 draw `20261231T223528Z-b03717` FAIL-1（低影响；data-main 派单）；docs-only，`tdd: false`。
> **事实（git 只读复核）**：`git log --oneline ebbd4c7..HEAD -- src tests Cargo.toml Cargo.lock` 实有 5 个代码里程碑合并——
> M16 `915224f`/`e8a6a68`、M17 `0663f6e`/`bea2351`、M18 `813de0a`/`67437b7`、M19 `cddd904`/`3af54d4`、M20 `2a27ff9`/`92409ad`；
> 最新修改代码提交 = **`813de0a`**（M18 修复 `price≤0`，merge `67437b7`）；其后 `31adab8`/`dda4e1b`/`edfd1d1` 为 docs-only；
> `git log --oneline 813de0a..HEAD -- src tests Cargo.toml Cargo.lock` 为空。
> **问题**：`README.md:3`、`PLAN.md:3`、`docs/index.md:3` 与 `docs/index.md` §0 规则 6 仍写「代码基线 `ebbd4c7`；其后仅 docs-only 提交」，与事实不符。
> **方案（Linus：消除陈旧基准 + 给可复跑校验）**：统一口径为
> 「代码基线 `813de0a`（M18 修复；merge `67437b7`）；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；
> 校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` 状态」；
> M21 历史原文（审计记录）保留不改；按需加一句「M16–M20 合并后基线更新为 `813de0a`，见 M22/M23 注记」。

- 交付物：`docs/index.md`（第 3 行/§0 规则 6 示例/真源表/变更记录）、`docs/truth-inventory-20261231.md`（头部/清单行/TODO-M23/变更记录）、
  `PLAN.md`（v0.22 + M23 表行/节 + §5/§6/§7 + M22 一行注记 + P2 观察项注记）、`TODO-M23.md`、`docs/evidence/M23.jsonl`（`evidence_run`）；
  `README.md` 顶部块由 main 用 Edit 同步（plan ACL 不可写；TODO-M23 §6 附精确替换文本）。
- 验收：README/PLAN/docs/index 三处与 `docs/index.md` §0 规则 6 口径一致（含 `813de0a`、merge `67437b7`、
  `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）、`PLAN.md` 状态）；
  `git log --oneline 813de0a..HEAD -- src tests Cargo.toml Cargo.lock` 为空；`docs/index.md` 全部链接目标存在；
  无 `src/**`/`tests/**`/`Cargo.*`/`config.toml.example`/`migrations/**`/`python/**`/`deploy/**`/`docs/milestones/**`/既有 `docs/evidence/*` 改动；
  `scope_check(M23)` PASS 且改动仅影响文件；只读 grep 自检 + `git diff --check` exit 0（`evidence_run` 记录）；不 ssh/不部署/不 push。
- 不做：不改代码/测试/配置/schema/DDL；不动冻结 handoff 与既有 evidence 行；不重写 M21 历史原文；不实现 `valid_price` helper 重构（仅 P2 登记）；不删文件；不碰其它仓。

---

### M24 — P2 批次 1：finalized 去重裁剪 + seed 量基线同日校验 + WaitUntil 分段待机（TDD）

> 2027-01-01 · P2 backlog 批次 1（data-main 派单；用户 2027-01-01 12:35 CST 指示：主动领取并完成未领取任务，最小修复、不做大重构）；TDD lane，`phase: P2`。
> 源码复核（读码）：
> - P2 #7 `src/publisher.rs:71,254-269`：`finalized: HashSet<(String, u32, i64)>`（key `(canonical, period, bar_start_ms)`）只插入不删除 → ≈14.5k 条/天累积。
> - P2 #9 `src/pipeline.rs:286-292`：`seed_at` 对 `db.latest_quote(symbol)` 无脑 `volumes.restore(symbol, day, volume)`（day=今日 CN 零点）；最新 quote 可能来自前一交易日 → 今日首样本 `peek_delta` 误报旧日累计量（与 kline 首样本口径不一致）。
> - P2 #11 `src/main.rs:270-280`：WaitUntil 一次 `sleep(wait)` 睡到下一交易窗口（跨周末可达 3 天），期间不回 loop 顶部重查 `config_mtime` 热更新（holidays/poll_interval_secs/metrics_path 不生效直到下一交易时段）。
>
> **方案（Linus：最小改动、消除特例、零破坏）**：
> 1. `src/publisher.rs`：finalized 发布时先按 CN 自然日裁剪集合（保留 `bar_start_ms >= cn_day_start(ts_recv_ms) - DAY_MS`，即当前 + 前 1 日；窗口内去重语义不变；无新 pub API）。
> 2. `src/pipeline.rs`：仅当最新 quote 的 `ts` 与 `now` 同 CN 自然日（`quote_day_matches(now, quote_ts)`）才 `volumes.restore`；否则跳过（今日首样本 delta=0）。
> 3. `src/scheduler.rs` 新增 `pub const IDLE_WAIT_SEGMENT: std::time::Duration = 30s` + `pub fn idle_wait_duration(next: NaiveDateTime, now: NaiveDateTime) -> std::time::Duration`（min(remaining, 30s)；过期/回拨回退 30s）；`src/main.rs` WaitUntil 仅睡一段后回 loop 顶部（热更新 + `next_action` 重算自然生效），日志每个不同 `next` 只记一次（含 `segment_secs`）。
>
> - 交付物：`src/publisher.rs`、`src/pipeline.rs`、`src/scheduler.rs`、`src/main.rs`、`tests/publisher_finalized_prune.rs`、`tests/pipeline_seed_volume.rs`（PG ignored）、`tests/idle_wait_config.rs`、`TODO-M24.md`、`docs/evidence/M24.jsonl`、`docs/milestones/M24/handoff.md`。
> - 验收：3 个测试文件红→绿（red 必失败、green/verify exit 0）；scoped 回归命令（`-p stock_a_spider`；build.lock + df≥15Gi + 共享 `CARGO_TARGET_DIR` + `touch src/lib.rs` 指纹污染缓解；含 PG `pipeline_seed_volume --ignored`）exit 0；`scope_check(M24)` PASS；仅影响文件；不改帧/SHM/PG 表结构/配置结构/CLI/其它仓；不部署/不 ssh/不 push。
> - 不做：P2 #8/#10/#12/#13/#14（保持登记）；不抽 `valid_price` helper；不改 `VolumeTracker`/`SerialCounter`/`LoopAction` 结构；不引新依赖；不改 README/docs/index/truth-inventory（closeout 另行评估）。
> - **验收/合并记录（2027-01-01）**：已验收/已提交/已合并。已验收（plan，品味 🟢 好品味；致命问题 无）→ lane commit `88e10a9de367af51b8fd48477df576ed9c30df29`（approval ap-mycjl3mu-ef38d3；10 files / 711 insertions / 17 deletions）→ gate 修复 commit `6986ae348658a8cb7962d3faff9712e890ba47ec`（approval ap-mycjqgkv-a09578；仅 TODO-M24.md +7/-7：测试/回归命令改单行内联反引号 gate 格式 + 3 处收口注记）→ main `lane_merge local` merge `65f72f4327a49626db2a4ca728efa07fd77ff8f6`（lane `stock_a_spider-M24-79913a` released；回归命令 scoped `-p stock_a_spider` fmt/clippy/test + PG `pipeline_seed_volume --ignored` exit 0）→ plan docs-only closeout（本行/§/§6/§7 + `TODO-M24.md` 合并记录，E10 exit 0）。证据：`docs/evidence/M24.jsonl` E1–E3 red exit=101 → E4–E6 green exit=0 → E7/E8/E9 verify exit=0 → E10 closeout docs 自检 exit=0；冻结测试 sha 一致（idle f74df0c7 / pipeline 1a67bf8d / publisher 84e06400）。

> （2027-01-01 M25 注记：M24 合并后代码基线为 `65f72f43`（M24 merge）；`git log --oneline 65f72f43..HEAD -- src tests Cargo.toml Cargo.lock` 为空；上文为 M24 当时记录，保留不改，见 § M25。）

---

### M25 — 文档基线收口（docs-only；audit draw `20270101T074029Z-0081fb` FAIL-1）

> 2027-01-01 · data-main 派单（audit draw `20270101T074029Z-0081fb` FAIL-1，data-main 自审）；docs-only，`tdd: false`，phase P3。
> **事实（git 只读复核）**：M24 已合并（lane commit `88e10a9d` → merge `65f72f43` → 收口 `5e1bd53`）；`PLAN.md:3` 已为 v0.24 代码基线 `65f72f43`；
> `README.md:3` 已由 main 更新为 `65f72f43`/PLAN v0.24（commit `83f2d45`）；但 `docs/index.md:3` 仍写「代码基线 `813de0a`（M18 修复；merge `67437b7`）」与「`PLAN.md` M1–M23 状态」，
> 且三处（README:3 / docs/index:3 / PLAN:3）缺收口只读 grep 断言。
> `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock` = `65f72f4`（M24 merge）；plain `git log -1 --format=%h -- src tests Cargo.toml Cargo.lock` = `88e10a9`（lane 内非合并提交）；
> `git log --oneline 65f72f43..HEAD -- src tests Cargo.toml Cargo.lock` 为空。
> **方案（Linus：单一基线真源 + 可复跑断言，消除三处手写漂移）**：
> 1. `docs/index.md:3` 同步为「代码基线 `65f72f43`（M24 merge；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` M1–M25 状态）」。
> 2. `docs/index.md` §0 规则 6 加 M24 注记；新增规则 10「收口自检只读 grep 断言」：三处（README:3/docs/index:3/PLAN:3）代码基线一致且等于 main 第一父链最近非 docs-only 提交 sha
>    （`git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`；经 lane merge 合入时 plain 命令会取到 lane 内提交 `88e10a9`，main 代码基线是 merge `65f72f43`，故必须带 `--first-parent`）；收口时 grep 核验，不一致阻断/回填。
> 3. `docs/truth-inventory-20261231.md` 头部/清单行（README/PLAN/docs/index/TODO-M24/TODO-M25）同步 + §4 变更记录。
> 4. `PLAN.md` v0.25 头/版本块 + M25 表行/节 + §5/§6/§7 + M24 一行 M25 注记；`TODO-M25.md`；`docs/evidence/M25.jsonl`（真实 grep 断言 exit 0）。

- 交付物：`docs/index.md`、`docs/truth-inventory-20261231.md`、`PLAN.md`、`TODO-M25.md`、`docs/evidence/M25.jsonl`（`evidence_run`）。`README.md` 不在 plan ACL（main 已改好 `83f2d45`，勿动）。
- 验收：三处（`README.md:3`/`docs/index.md:3`/`PLAN.md:3`）基线一致且等值于 `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`（`65f72f4` 前缀 = `65f72f43`）；`git log --oneline 65f72f43..HEAD -- src tests Cargo.toml Cargo.lock` 为空；
  `docs/index.md` §0 规则 10 存在且含断言命令；索引表含 `TODO-M25.md`/`TODO-M24.md`，全部链接目标存在；`PLAN.md` 含 v0.25/M25 行/§/§5/§6/§7；M21/M23/M24 历史原文未改（仅加 M25 注记）；
  无 `src/**`/`tests/**`/`Cargo.*`/`config.toml.example`/`migrations/**`/`python/**`/`deploy/**`/`docs/milestones/**`/既有 `docs/evidence/*` 改动；
  `scope_check(M25)` PASS 且改动仅影响文件；只读 grep 断言 + `git diff --check` exit 0（`evidence_run` 记录）；不 ssh/不部署/不 push。
- 不做：不改代码/测试/配置/schema/DDL；不动冻结 handoff 与既有 evidence 行；不重写 M21/M23/M24 历史原文；不改 `README.md`；不删文件；不碰其它仓。

---

### M26 — 重启跨分钟/跨日边界后旧 bar 补发 `finalized=true` + `valid_price`/`cn_day_start` helper 抽取（TDD；P2）

> 2027-01-01 · broker-main 定时审核 draw `20270101T125525Z-8ca548` **FAIL-2**（Proxy 21:0x CST handoff `msg_7d04adb4f5d2`；item 543 FAIL-2）；docs-only 立项，`tdd: true`，`phase: P2`；不影响已发结论、不阻 01-04 GO。
> **事实（读码，canonical HEAD `887d8b7`；代码基线 `65f72f43`）**：
> - `src/db.rs:290-312` `load_current_klines`：启动 seed 只取各 (symbol, period) 最新一行（`db.rs:252-287`），`db.rs:302` `expected = bar_start_for(period, now)`，`db.rs:303-305` `record.ts != expected` 直接跳过 → 只 seed「当前窗口」bar。
> - `src/pipeline.rs:282-310` `seed_at`：`load_current_klines` 结果只 `aggregator.seed`（303-308），对上一归期未收口 bar 无处理。
> - `src/kline.rs:162-198` `feed`：rollover finalize 只作用于内存聚合器（183-190）；重启后旧 bar 不在内存 → 永不被 feed 收口。
> - `src/pipeline.rs:314-326` `finalize_day`：只收内存聚合器 `finalize_day_with_symbols`（`src/kline.rs:213-245`；due 判据 273-281）→ 发 `finalized=true` 帧并 upsert PG；重启后旧归期 bar 不在内存 → 永不封口。
> - `src/scheduler.rs:29,49,67-69` `last_finalize_day` 仅内存；重启后只对当前交易日 ≥ 收盘边界触发 `finalize_day(当前 day)`。
> - `src/main.rs:111` 启动只 `pipeline.seed()` 一次；`main.rs:236-255` Close 分支只收当前内存 bar。
> - `src/pipeline.rs:431-473` 每轮 cycle 把 active bar 以 `finalized=false` 发帧（445-450）并 `persist_cycle` upsert PG（`src/db.rs:188-206`）→ PG 行不丢但无 finalized 标记列（不改 DDL）。
> - **违约条款** `docs/a-online-frame-contract.md:130-133`：「边界/finalize 后发 `finalized=true` 的最终帧…producer 不得再发同 bar 帧；producer 需记录已 finalized 的 `(symbol, period, bar_start_ms)` 集合（内存/seed）以避免 close/restart 后重发」。
> **缺口**：停机跨分钟/跨日（跨周/跨月同）边界重启后，最后归期 bar 只留 `finalized=false`，永不发 `finalized=true` 帧；PG 行在但 SHM kind=8 下游（quant-core 等）收不到封口帧；多日缺失每 (symbol, period) 缺最新一行封口。
> **方案 A（推荐，本 M 实现；不改 DDL/schema）**：`seed_at(now)` 同时识别 PG 最新 stale 行（`record.ts < bar_start_for(period, now)`；含 M1–D1/W1/Month1）；
> 对每个 stale 行在 seed 当前 bar 之后发一次 `finalized=true` 帧（值取 PG 现有行，`ts_recv_ms = now`；不写 PG、不 seed 聚合器）。
> 边界：① **当前行 rollover guard**——同 (symbol, period) 已有 current bar 被 seed 时跳过 stale（当前行存在 ⇒ 上一归期 bar 已在同 cycle/同事务 rollover finalize 或已被上次启动恢复封口），避免同分钟/跨分钟正常重启重复帧；
> ② **同进程/同 epoch 去重**——复用 `publisher.publish_bar` 的 `active.finalized` 集合（`src/publisher.rs:234-274`），每 (symbol, period) 每启动至多 1 帧，不重放更深历史；
> ③ **跨 epoch 重述边界**——PG 无 finalized 标记列，无法区分「干净收盘已 finalize 后重启」与「崩溃未 finalize」；无当前行 guard 时（典型：次日开盘前重启）启动补发在新 epoch 重述 1 次 `finalized=true`（同 `bar_start_ms`/同值；旧 epoch 已随 M16 epoch 递增清环），每启动每 (symbol, period) ≤1 帧、不放大；消费者按 `bar_start_ms` 覆盖语义得一致终值。该边界写入 `docs/a-online-frame-contract.md` §3.2 注记（plan 收口时）；
> ④ **多日缺失**——只补最新一行（最后 active 日 D），不为缺失日造行/造帧，帧数上界 symbols × periods；
> ⑤ **PG 行不丢/不重复**——恢复只读 PG → 发 SHM，0 INSERT/UPDATE/DELETE。
> **顺带 helper（行为零变化）**：`valid_price(Option<f64>) -> bool` 替换三处重复谓词（`src/kline.rs:166-167`、`src/pipeline.rs:406-409`、`src/publisher.rs:416`）；`cn_day_start` 提升 `pub` + 新增 `cn_day_start_for_date(NaiveDate)` 供 `src/main.rs:17-24 day_start_epoch_ms` 复用（scheduler/source CN offset 重复仅登记观察，不扩大重构）。
> **备选 B（不推荐，仅对照）**：只在契约文档化「重启窗口缺 finalize 帧」不改代码——不修复 SHM 封口帧；如 quant-core 明确接受读 PG 兜底可由 main 决策另议。
> - 交付物：`src/db.rs`、`src/pipeline.rs`、`src/kline.rs`、`src/publisher.rs`、`src/main.rs`、`tests/startup_finalize_recovery.rs`（PG ignored）、`tests/valid_price_helper.rs`（非 PG）、`docs/a-online-frame-contract.md`（收口注记）、`TODO-M26.md`、`docs/evidence/M26.jsonl`、`docs/milestones/M26/handoff.md`。
> - 验收：两测试文件红→绿（red 必失败、green/verify exit 0）；scoped 回归命令（§4；`-p stock_a_spider`；build.lock **目录票队列** + df≥15Gi + 共享 `CARGO_TARGET_DIR` + `touch src/lib.rs` + 断言 `Compiling stock_a_spider` + 产物 mtime + 无 `cargo clean`；含 PG `startup_finalize_recovery --ignored`）exit 0；`scope_check(M26)` PASS；仅影响文件；不改 DDL/schema/帧 schema=1/SHM 布局/config 结构/CLI/equity/其它仓；不部署/不 ssh/不 push。
> - 不做：不改 DDL/加 finalized 列/持久化 finalized 水位（另立 M）；不重放多日历史 bar；不改 `finalize_day` W1/Month1 排除（M17）/price 校验（M18）/超时（M19）/东财并发（M20）/finalized 裁剪+seed 量基线+WaitUntil 分段（M24）；不扩大重构 scheduler/source CN offset；不动 `README.md`/`docs/index.md`/truth-inventory（计划 closeout 另提；README 由 main 同步）。
> - **验收/合并记录（2027-01-02）**：已验收/已提交/已合并。plan `milestone_accept`（非 force；品味 🟢 8.5/10；致命问题 0）→ canonical TODO docs commit `970dd28d67b225e3e366aba0c665831ddda4c450`（approval `ap-myef4z1k-66da30`）→ lane commit `9b41da61324b34aedb5208375f95848a3bba42ce`（approval `ap-myefgph9-08f050`；10 files / 1219 insertions / 41 deletions）→ main P12 `lane_merge local` merge `f3df3024`（lane `stock_a_spider-M26-6bf8a6` released；回归命令 exit 0）→ plan docs-only closeout（本行/§/§6/§7 + `TODO-M26.md` 合并记录 + `docs/a-online-frame-contract.md` §3.2 注记 + `docs/index.md`/`docs/truth-inventory-20261231.md` 同步）。证据：E7 非 PG red exit101（E0432）、E8 PG red exit101（5 failed / 2 passed）→ E10 PG green 7 passed / E11 all-targets green → E12 §4 回归 exit 0（REGRESSION_OK）/E13 4 passed / E14 PG 7 passed；Q-stock_a_spider-M26-001 答 A：test 仅给 `tests/startup_finalize_recovery.rs:19` 加文件级 `allow(clippy::too_many_arguments)`（sha aa5df866→830741aa；唯一合法 drift，`handoff_note` 重冻结；`valid_price_helper.rs` sha cc9c784c 不变）；`scope_check(M26)` PASS（7 文件全在影响清单）。
> - 状态：**committed/merged（2027-01-02 收口；`f3df3024`；`TODO-M26.md`）**——不 push（由 main 按 push 规则决定）；不部署/不 ssh。

---

### M27 — 紧急·CI 红修复：`pipeline_integration` stale_quote 测试对齐 M26 §3.2 契约（最小测试适配；Q-stock_a_spider-001=A；测试-only；`tdd: false`）

> 2027-01-02 · Proxy item 591 / 用户报告；CI runs 53302633153 @20a32d6、53302707047 @8ce6aaf（仅 PostgreSQL job `Pipeline integration test` 失败）；`tdd: false`；docs-only 立项。
> **事实（本地复现 + 读码 + git）**：
> - 失败命令：`cargo test --locked --test pipeline_integration -- --ignored --test-threads=1`；失败用例 `stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames`，panic at `tests/pipeline_integration.rs:293`：`assert_eq!(write_count(&root, Kind::Bar), 0)` left:1 right:0（调用链 :341→:237→:293；同文件 `pipeline_publishes_frames_to_shm_and_persists_with_failover` passed）；本地 PG 测试库复现 rc=101 同行同值。
> - 根因：M26（lane commit `9b41da6` / merge `f3df3024`）`src/db.rs load_seed_klines` 将 PG 最新 `ts < bar_start_for(period, now)` 行归为 stale；`src/pipeline.rs seed_at` 在无 current 行时补发 1 帧 `finalized=true`。stale_quote fixture（periods=`["1d"]`，预置 2026-08-27 D1 volume=999，`now=2026-08-28 09:30`）在 `seed_at(now)` 即产生 1 帧 Bar 重述，而该测试旧断言按「seed+stale 周期合计 Bar=0、fresh 后 Bar=1」写死（M26 前 seed 不发帧）。
> - 冲突：`docs/a-online-frame-contract.md` §3.2（M26 已验收契约）明确「跨日重启无 current 行时前一日最新 D1 与最后 M1 各补发 1 帧 finalized=true」「跨 epoch 每启动每 (symbol, period) ≤1 帧重述」；M26 冻结测试 `b_cross_day_restart_finalizes_previous_day_d1_and_last_m1`（PG 7/7）显式断言同场景 2 帧。同 DB 状态下两测试期望互斥；PG `klines` 无 finalized 列，无干净代码判据可区分已收/未收昨日 D1；M26 验收只跑 `--all-targets`（`#[ignore]` 用例未跑）故遗漏。
> - 测试自身语义仍成立：`stale.stale==1`、`quotes==0`、`frames_quote/tick/bar==0`、PG ticks/quotes=0、已收盘日线 volume 仍 999。
> **裁定（Q-stock_a_spider-001=A，plan → main@data，blocking=yes，2027-01-02）**：最小测试适配，不改 `src/**`、不改 M26 契约、不加 allow、不放松断言；不取 B（排除昨日 D1 会撤回 M26 对 audit FAIL-2 跨日 D1 恢复的修复目标、须改契约与 M26 test B）。
> **适配（加强断言）**：
> ① `seed_at(now)` 后断言恰 1 帧 finalized D1 Bar 重述：`bar_start_ms=prev_day_start`（2026-08-27）、`finalized=true`、`period=D1`、`close_e8=320_000_000`、`volume=999`、`total_amount_e8=99_900_000_000`、`symbol="SSE:560010"`、`header.seq=1`/`epoch=1`（来源=seed 恢复，不来自 stale quote）；Quote/Tick `write_count=0`；
> ② stale cycle 前后增量断言：`write_count`/Bar seq 增量 0（Quote/Tick/Bar 均 0 新帧）、`stale.frames_bar==0`、PG `ticks=0`/`quotes=0`、已收盘 `klines` 行 volume 仍 999；
> ③ fresh cycle 后：新增 Quote/Tick/Bar 各 1、`fresh.frames_bar==1`、今日 `klines` 行=1；Bar 累计=2（seed 重述 1 + fresh active 1）；
> ④ 修改既有 `tests/pipeline_integration.rs` 记录旧/新 sha256 + diff（旧 `edde203f7ec75d531629675d1c8569e7467840a34721d15b0db80b32f907e01d`；Q 授权与理由入 TODO-M27/evidence）；同文件其余用例不改。
> **回归**：build.lock 目录票队列；单测 `--exact` 先验；完整 PG integration（`db_integration` + `pipeline_integration` 全量 `--ignored --test-threads=1`）；`cargo test -p stock_a_spider --locked --all-targets`；`cargo fmt --all -- --check`；`cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings`；`git diff --check` —— 全 rc0；evidence M27 真实 rc。
> - 交付物：`tests/pipeline_integration.rs`、`docs/a-online-frame-contract.md`（收口注记）、`TODO-M27.md`、`PLAN.md`、`docs/index.md`、`docs/truth-inventory-20261231.md`、`docs/evidence/M27.jsonl`。
> - 不做：不改 `src/**`/DDL/schema/帧 schema=1/SHM 布局/config/CLI/equity/其它测试/Cargo；不加 allow；不 ssh/不部署/不 push（push 由 main 走 data-main 批准流程）；不阻 01-04 GO。
> - 状态：**committed/merged（2027-01-02 收口；merge `1554e91e`；lane commit `b9e1d026`（approval `ap-myehfx1z-75ee3d`）；受验 `79ea310a`；E1 red rc=101 → E6 lane verify exit=0 → E7 canonical 复跑 exit=0；Q-stock_a_spider-001=A；`TODO-M27.md`）**——push 由 main 按 data-main 批准流程执行；不部署/不 ssh。
> - **验收/合并记录（2027-01-02）**：plan `milestone_accept(M27)`（受验 SHA `79ea310a`；E6 lane 单票单次持锁 verify exit=0：EXACT/DB_INTEGRATION 2/PIPELINE_FULL 2/ALL_TARGETS/FMT/CLIPPY -D warnings/DIFF_CHECK 全 rc0）→ lane commit `b9e1d02693b2026a86e112b7d2fd4238ff653071`（3 files：`tests/pipeline_integration.rs` +52/-3、`TODO-M27.md`、`docs/evidence/M27.jsonl`；approval `ap-myehfx1z-75ee3d`）→ main `lane_merge local`（首试因 TODO 缺字面 `- **回归命令**:` 被拒，main 按 M46 先例 --force 放行；收口已在 TODO §4 补字面回归命令）merge `1554e91eea35b018cf30da35d18358c56af7b38d`（parents `b2ad2e2` docs(Q) + `b9e1d02` fix(M27)；lane `stock_a_spider-M27-80389f` released）→ canonical 复跑 E7（head `1554e91e`，clean，单票单次持锁）exit=0（DB_INTEGRATION 2/PIPELINE_FULL 2/ALL_TARGETS/FMT/CLIPPY/DIFF_CHECK 全 rc0）；`tests/pipeline_integration.rs` sha256 `edde203f…` → `e7aadf59f10d50ad70182de337654c82bce4c71765565f16a91a566529863f17`；`docs/a-online-frame-contract.md` §3.2 增 M27 注记；`docs/index.md`/`docs/truth-inventory-20261231.md` 同步；`TODO-M27.md` 合并记录 + 字面回归命令 + force 说明；`README.md` 顶部块由 main 同步（plan ACL 不可写）；不改 `src/**`/DDL/schema/配置；不部署/不 ssh；push 后 CI run id 由收口回报 data-main。

---

## 5. 顺序与依赖

1. **M1** 必须先行：它决定 main 上是否有正确部署资产；M2 的改动也需要一条可信的
   部署/回滚路径。
2. M1 的代码/文档合并在 `main` 上完成后，由用户 push；CI 变绿后再做 ops 部署。
3. ops 部署与停容器演练在**非交易时段**（A 股盘中 01:30–07:00 UTC 之外）。
4. ticks 恢复核验在**下一个交易时段**（2026-12-07 01:30 UTC 开盘后）。
5. M2 之后接 M3（2026-12-04 决定）；每个里程碑开始前由 main 切 `active_repo` 并释放串行锁。
6. **Track C（M4–M7）**：M4 盘点/设计/契约 docs 先交 main 与 quant-core 签核（帧 kind=8/扩展字段、SHM 归属、
   `market_data` 每日导出与 7d guard、`ex_monitor` 例外、5 档录制）；签核后 M5（帧+SHM 库）→ M6（fetcher+PG 单写+停旧路径）
   → M7（热库/日导出收口 + 可选录制 + ops runbook）。M5–M7 每次 `scope_check` → todo lane（red→green→verify）→ plan 验收；
   部署/切换/回滚由 ops 按 runbook 执行，保留旧二进制约 1 周回滚（D103）。
7. **M10（2026-12-24 v4，D173 / Q-root-129 选项 B + P1 `babc59555`）**：P2 重开——高 IO（PSI full avg10=41.28 / load 6.13）
   下真实 console SQL 25.2 s；最小部分覆盖索引 DDL（`idx_klines_tw_1m_ts_code`，CIC 事务外、不进 migrations、回滚 DROP CIC）
   等 ops@infra 低峰条件窗口执行（首选 2026-12-24 11:00–12:30Z）；TW 1m `pg_retention` 链路待 ops 只读日志/verify-only +
   条件 scoped apply；与 plan@market_data 对齐点经 main 转达。
8. **M11（2026-12-23）**：CI harness 修复（`__pycache__` 忽略 + Python 不写字节码 + macOS duckdb venv/setup-python）；
   todo lane 实现 → plan 验收 → commit_request；push 后由新 CI run 验证。
9. **M12（2026-12-30，R-CON-01）**：权益读模型/环境维度契约（`equity_daily` additive `env_class/env_sub` + 新 PK；旧行空串=legacy_unknown；
   EnvRegistry equity seed + effective 范围；EquityBatch/quarantine；切换连续性/回滚）；docs-only + SQL 草案 + 离线契约测试；
   与 market_data **M283/M284**、infra **M95** 对齐；DDL/部署/切换由 ops 另走审批，OP-CLEAN-1 hold。
10. **M13（2026-12-31，G18）**：M12 的 S1/0003 ALTER 草案已 SUPERSEDED（方案 A 新表 `equity_daily_env` 为准，market_data M283/M284 accepted 已实现读写新表）；
   只做文档标 SUPERSEDED + SQL 防误执行安全门；旧表 `equity_daily` 保持冻结只读、不 ALTER；不执行 DDL/不改 schema。
11. **M14（2026-12-31，item 242）**：README/归档文档真源盘点第一轮（docs-only）——README 顶部 `last_verified` 块 + `docs/truth-inventory-20261231.md`
   清单 + PLAN v0.17；production 状态一律「待 ops 只读确认」；无代码/测试/schema/DDL 改动，不 ssh/不部署/不 push。
12. **M15（2026-12-31，item 280）**：docs 真源收口（docs-only）——新增 `docs/index.md`（文档索引唯一真源：真源表 + 文档规则）；
   权威/现行文档头部 `last_verified: 2026-12-31`；historical 文档头部状态行（原位，不搬家）；`docs/truth-inventory-20261231.md` 增补；
   PLAN v0.18；不改代码/测试/schema/DDL，不动 evidence/milestones，不 ssh/不部署/不 push。
13. **M16–M20（2027-01-01，audit item 309 P0/P1）**：按序各自独立 TDD lane（red→green→verify→accept→commit_request→data-main 批准→本地 commit，不 push）：
    M16 P0 #1 SHM epoch 清环；M17 P1 #2 finalize_day 排除 W1/Month1；M18 P1 #3 price≤0 校验；M19 P1 #4 close/pool 超时；M20 P1 #5 东财并发。
    **P2 项本轮不做**（audit P2 清单未随派单附原文，待 data-main 提供另立 M）。
14. **M21（2027-01-01，audit item 341 FAIL-1）**：docs-only 文档基准 HEAD-agnostic 小修——`docs/index.md`/`PLAN.md` 的 `last_verified`
    去 canonical HEAD 写死，统一「代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` 与
    `PLAN.md` M1–M21 状态」；`docs/index.md` 文档规则/索引、`docs/truth-inventory-20261231.md`、`PLAN.md` v0.20、`TODO-M21.md`；
    `README.md` 顶部块由 main 用 Edit 同步；不改代码/测试/schema/DDL、不 ssh/不部署/不 push。
15. **M22（2027-01-01，item 365）**：docs-only 权益新表 schema 命名校正——OP-B `op-mybx7hkf-7b8b27`（2026-12-31T18:54:48Z exit 0）已建表
    `public.equity_daily_env`（database `stock_a_spider` / schema `public`；14 列 / PK / 2 CHECK / 0 行；旧表 `public.equity_daily` 未动 218 行）；
    文档统一「database `stock_a_spider` / schema `public` / 表 `public.equity_daily_env`」；`README.md` 顶部块由 main 用 Edit 同步；
    不改代码/测试/DDL/配置、不 ssh/不部署/不 push。
16. **M23（2027-01-01，audit draw `20261231T223528Z-b03717` FAIL-1）**：docs-only 代码基线校正——M16–M20 合并后基线更新为 `813de0a`
    （M18 修复；merge `67437b7`），统一 README/`PLAN.md`/`docs/index.md` 口径 + §0 规则 6 示例 + 校验命令
    （`git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock` 应为空）；M21 历史原文保留不改；`README.md` 顶部块由 main 用 Edit 同步；
    不改代码/测试/DDL、不 ssh/不部署/不 push。
17. **M25（2027-01-01，audit draw `20270101T074029Z-0081fb` FAIL-1）**：docs-only 文档基线收口——M24 合并后代码基线 `65f72f43`（M24 merge），
    同步 `docs/index.md:3` + §0 规则 6 M24 注记 + 新增 §0 规则 10 收口只读 grep 断言（三处基线一致且等于 `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`）；
    truth-inventory 同步（含 TODO-M24/TODO-M25 行）；`README.md` 已由 main 于 83f2d45 同步（plan 只读核对、不改）；不改代码/测试/DDL、不 ssh/不部署/不 push。
18. **M26（2027-01-01，audit draw `20270101T125525Z-8ca548` FAIL-2；item 543；docs-only 立项）**：重启跨分钟/跨日边界后旧 bar 补发 `finalized=true`
    （启动 `seed_at` 对 PG 最新 stale 行补 finalize：只读 PG、当前行 guard、同进程/同 epoch 去重、跨 epoch 每启动 ≤1 帧重述、多日缺失只补最新一行）；
    顺带抽 `valid_price` + `cn_day_start_for_date` helper（行为零变化）；TDD lane（`tests/startup_finalize_recovery.rs` PG ignored、`tests/valid_price_helper.rs` 非 PG）；
    不改 DDL/schema/帧 schema=1/config/CLI/equity；不部署/不 ssh/不 push；不影响已发结论、不阻 01-04 GO。
19. **M27（2027-01-02，Proxy item 591 / 用户报告；紧急·CI 红修复）**：`pipeline_integration` stale_quote 测试对齐 M26 §3.2 契约（最小测试适配；Q-stock_a_spider-001=A；测试-only；`tdd: false`；docs-only 立项）。
    CI runs 53302633153 @20a32d6、53302707047 @8ce6aaf 仅 PostgreSQL job `Pipeline integration test` 失败（`tests/pipeline_integration.rs:293` `write_count(Bar)` left:1 right:0；本地 PG 复现 rc=101）；根因 M26 `seed_at` 对昨日 D1 补发 finalized=true 重述帧（已验收契约 §3.2 与 M26 test B 一致）；stale_quote 旧累计断言未计 seed 重述帧 → 最小测试适配并加强断言（seed 重述帧内容/seq/来源 + stale 周期增量 0 帧 + PG 不变 + fresh 增量各 1、Bar 累计 2）；
    记录旧/新 sha256+diff；完整 PG integration（`db_integration`+`pipeline_integration` 全量 `--ignored --test-threads=1`）+ `--all-targets` + fmt + clippy + `git diff --check` 全 rc0；影响仅 `tests/pipeline_integration.rs` + 文档；不改 `src/**`/DDL/schema/帧 schema=1/config/CLI/equity；不部署/不 ssh/不 push；不阻 01-04 GO。
20. **M27 收口（2027-01-02）**：M27 已验收/已提交/已合并 canonical `1554e91e`（lane commit `b9e1d026` + approval `ap-myehfx1z-75ee3d` + Q docs `b2ad2e2`；lane `stock_a_spider-M27-80389f` released；lane_merge local 首试因 TODO 缺字面回归命令被拒→main 按 M46 先例 --force 放行，收口已在 TODO §4 补字面 `- **回归命令**:`）；
    受验 SHA `79ea310a`；E1 red rc=101（本地 PG 复现 :293 left:1 right:0）→ E2 lock 超时 rc=97 → E3/E6 lane verify（E6 exit=0：EXACT/DB_INTEGRATION 2/PIPELINE_FULL 2/ALL_TARGETS/FMT/CLIPPY/DIFF_CHECK 全 rc0）→ E7 canonical 复跑（head `1554e91e`，clean）exit=0；
    `tests/pipeline_integration.rs` sha256 `edde203f…`→`e7aadf59…`；`docs/a-online-frame-contract.md` §3.2 增 M27 注记；`docs/index.md`/`docs/truth-inventory-20261231.md` 同步；代码基线 `1554e91`（M27 merge）；`README.md` 顶部块由 main 同步；push 由 main 按 data-main 批准流程执行（secret 扫描 0 命中）；不部署/不 ssh。

---

## 6. 需要 main 或用户处理的事项

1. **`active_repo`**：已切到 `stock_a_spider`（2026-12-04），todo 可 claim M1。
2. **push 与 tag**（2026-12-04 已定）：本地创建 annotated tag `v0.4.1`，**不 push**；
   合并提交与 tag 都由用户手动推。release workflow 依赖 tag，本地部署不依赖。
3. **F4**（2026-12-04 已定）：立项为 **M3**，排在 M2 之后，范围见上。
4. **B2 新鲜度覆盖**（2026-12-04 已定）：由 main 转 `market_data`/`infra`，不放进本仓 M1/M2。
5. **线上 webserver 未运行**（`ws://127.0.0.1:8080` 一直 Connection refused）：不影响落库，
   但推送链路处于空转。是否要恢复/下线推送配置，请 main 确认范围。
6. **`spider.log` 无轮转（124 MB）**：由 ops 加 logrotate 或改用 journald，不在 M1。
7. **Track C 签核与实现状态（2026-12-15）**：M4 已批准/提交；main 签核 + quant-core 确认已落 `docs/a-online-track-c.md` §9 /
   `docs/a-online-frame-contract.md` §6（kind=8 bar、quote/tick 兼容追加、symbol_id interned+fallback=0、自持
   `/dev/shm/trade-cn`、market_data 恢复导出/口径、ex_monitor v1 例外、批准 M7 5 档录制、下游读 PG 不变、ops 只读复核）。
   **M5/M6/M7 已实现、验收、提交并合并 canonical**（M5 `4e928c7`/合并 `7000996`；M7 `912692c`/合并 `2420a411`；
   M6 `870a902`/合并 `0df2cd9`），版本 v0.7.0；证据见 `docs/evidence/M5.jsonl`、`M6.jsonl`、`M7.jsonl`。
   用户澄清仅 crypto_lob 双跑，Track C 开发完即切、旧线保留约 1 周回滚；切换/回滚可执行清单与具体 leaf 路径见
   `docs/a-online-switch.md`（ops 执行，本仓不部署/不 ssh）。
8. **Track C 切换完成（2026-12-16）**：W1/W1b/W2 全通过（ops `op-mxpt0che-7bcb92` / `op-mxpt9g31-c20057` / `op-mxq65prk`）：
   收盘 finalize=600、0 error；SHM selftest ok/epoch=1/dropped=0；当日 PG `ticks=765,034`、`quotes=200`、
   `klines` 1d=200/1m=48,042/5m=9,867、OHLC bad=0；M7 recorder `_SUCCESS` 一致且 finalize 幂等（765,065 行/2,621 parts/98.4MB）；
   archive_daily 09:50 UTC 自动 `--export-only` 产出 200 分区 canonical（pg=parquet=manifest），`pg_retention verify-only` 0 异常；
   消费者盘点收口（`docs/a-online-activation.md` §7；console/factor_maker/factor-research 读 PG 不改；ex_monitor v1 例外）。
   已知缺陷：`cycle_timeout` 278 次/31 个单 code serial gap（非源差异/非 PG 写失败/无值损坏）→ main 批准立 **M8**（今天不改）；
   旧 binary/config 回滚窗口约 1 周，窗口后清理按 OP-S3 + main 批准。已知源差异腾讯 `f6≠f7+f8` 口径见 frame-contract §8。
9. **M10 定论 v4（2026-12-24，P2 重开；取代 v3 撤回）**：12-24 06:2xZ P1 `babc59555`——console 真实 SQL 在高 IO
   （PSI full avg10=41.28 / load 6.13；数据正常 200 codes）下 **25.2 s**；低 IO 52.010 ms / Heap Fetches 0 / shared hit=1401
   （`klines_pkey` 158 MB `(market, code, period, ts)`）仅低 IO 基线；`max(ts)` 单查 759.767 ms 更慢，不建议改写。
   **P2 重开**：最小 DDL `CREATE INDEX CONCURRENTLY idx_klines_tw_1m_ts_code ON public.klines (market, period, ts) INCLUDE (code)
   WHERE market='tw' AND period='1m'`（回滚 `DROP INDEX CONCURRENTLY IF EXISTS`；不删行/不 VACUUM/不改表结构），
   由 ops@infra 低峰条件窗口走 ops_request→批准→ops_apply；TW 1m `pg_retention` 链路：timer 10:20Z 已是 `--apply --status-file`，
   最近 12-23 10:44Z state exit 3（3 项 verify_failed 属其它表；`klines:1m:tw` 明细未证），按 fail-closed 待 ops 只读解析 +
   verify-only 全 verified 才同窗口 scoped apply；与 plan@market_data 对齐点见 `docs/klines-tw-1m-index.md` §8.5（经 main 转达）。
10. **M21 文档基准（2027-01-01，audit item 341 FAIL-1）**：`docs/index.md:3` 去写死 canonical HEAD `79b7118`，统一 HEAD-agnostic
    （代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` 与 `PLAN.md` M1–M21 状态）；
    `README.md` 顶部块 plan ACL 不可写 → 由 main 用 Edit 同步（PLAN v0.20/M21、M16–M20 立项状态）；不涉及代码/部署。
11. **M22 权益命名（2027-01-01，item 365）**：OP-B `op-mybx7hkf-7b8b27` 已建表 `public.equity_daily_env`（database `stock_a_spider` / schema `public`）；
    本仓文档统一命名口径；`README.md` 顶部块 plan ACL 不可写 → 由 main 用 Edit 同步（PLAN v0.21/M22、权益新表 `public.equity_daily_env`＋OP-B 已建表）；
    不涉及代码/DDL/部署。
12. **M23 代码基线（2027-01-01，audit draw `20261231T223528Z-b03717` FAIL-1）**：M16–M20 合并后代码基线更新为 `813de0a`（M18 修复；merge `67437b7`）；
    统一 README/`PLAN.md`/`docs/index.md` 口径 + `docs/index.md` §0 规则 6 示例 + 校验命令（`git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock` 应为空）；
    M21 历史原文保留不改；`README.md` 顶部块 plan ACL 不可写 → 由 main 用 Edit 同步（精确替换文本见 `TODO-M23.md` §6）；不涉及代码/DDL/部署。
13. **P2 观察项（2027-01-01，console-main 抽检 M18 观察；本轮不实现）**：M18 有效价谓词（price 缺失/非有限/≤0）在 `src/kline.rs` / `src/pipeline.rs` /
    `src/publisher.rs` 三处各写一次（与 `TODO-M18.md` 验收记录的可选改进一致）；后续若出现第 4 处调用再抽公共 `valid_price` helper（避免为 3 处引入新抽象；
    需另立 M 走 TDD，本轮不改代码）。另 audit P2 清单仍未随派单附原文，audit P2 项另批。
14. **M24 P2 批次 1（2027-01-01）**：P2 #7/#9/#11 三项已完成并合并 canonical `65f72f43`（lane `stock_a_spider-M24-79913a` released；详见 § M24 与 `TODO-M24.md`）；其余 P2 #8/#10/#12/#13/#14 保持登记不动；
    代码基线随 merge 更新为 `65f72f43`（其后仅 docs-only 提交，HEAD 以 `git log -1` 为准）；不部署/不 ssh/不 push。
15. **M25 文档基线收口（2027-01-01，audit draw `20270101T074029Z-0081fb` FAIL-1）**：`docs/index.md:3` 仍写 `813de0a`/M1–M23 状态，与 README:3/PLAN:3 的 `65f72f43` 不一致；
    本 M 同步三处基线 + 新增 `docs/index.md` §0 规则 10 收口只读 grep 断言（`git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`；plain 命令会取到 lane 提交 `88e10a9`，main merge 为 `65f72f43`）；
    `README.md` 不在 plan ACL，main 已改好 83f2d45（plan 只读核对）；`TODO-M25.md`；不涉及代码/DDL/部署。
16. **M26 重启旧 bar 补 finalize 立项（2027-01-01，audit draw `20270101T125525Z-8ca548` FAIL-2；item 543）**：docs-only 立项（`TODO-M26.md`，`tdd: true`，P2；不影响已发结论、不阻 01-04 GO）；
    方案 A 推荐：`seed_at` 对 PG 最新 stale 行补发 `finalized=true`（只读 PG、当前行 guard、同进程/epoch 去重、跨 epoch ≤1 帧重述、多日缺失只补最新一行），备选 B 仅文档化；
    顺带 `valid_price`/`cn_day_start_for_date` helper 抽取；实现 lane 后续由 test/todo 推进；不改 DDL/schema/帧 schema=1/config/CLI/equity；不部署/不 ssh/不 push；
    `README.md` 顶部块（PLAN v0.25→v0.26、M26）由 main 用 Edit 同步（`TODO-M26.md` §7 给精确口径）。2027-01-02 完成：red E7/E8 → green E10/E11 → verify E12–E14 → plan accept → lane commit `9b41da61` + merge `f3df3024`（详见 § M26 与 `TODO-M26.md` 合并记录）。
17. **cargo lane build.lock 目录票规则（2027-01-01 17:05 CST 广播 + 21:05 CST 判死票口径；M26 `TODO-M26.md` §4 落文）**：队列票一律 `mkdir` 目录票（20 位零填充 epoch 时间戳-pid；禁 0 字节文件票；同一票重试；仅队首取锁；`trap` 释放；不删他人票/锁）；
    判活 waiter 必须 `pgrep -fl "<票全名>"` 或查进程 command 含票名（不能只看票后缀 pid）；清死票仅 proxy/main 确认无进程引用后精确 `rmdir`；
    新进程用新票（微秒时间戳-pid，不跨进程复用旧 pid 票名）；shared-build：共享 `CARGO_TARGET_DIR` + `touch` 源 + 断言 `Compiling <pkg>` + 产物 mtime 更新 + 无 `cargo clean` + 单命令超时（fmt 120s / clippy all-targets 1800s / test 2400s / PG 1200s）+ df≥15Gi。
18. **M26 收口（2027-01-02）**：M26 已验收/已提交/已合并 canonical `f3df3024`（lane commit `9b41da61` + canonical TODO docs `970dd28d`；approvals `ap-myefgph9-08f050` / `ap-myef4z1k-66da30`；lane `stock_a_spider-M26-6bf8a6` released；lane_merge local 回归 exit 0）；
    代码基线更新为 `f3df3024`（M26 merge；`git log --oneline f3df3024..HEAD -- src tests Cargo.toml Cargo.lock` 应为空）；`docs/a-online-frame-contract.md` §3.2 增启动补 finalize 边界注记（跨 epoch 重述 ≤1 帧/启动、current 行 guard、同 epoch 去重、不改 DDL）；
    `docs/index.md`/`docs/truth-inventory-20261231.md` 同步；`TODO-M26.md` 合并记录 + Q-M26-001 决定；`README.md` 顶部块（PLAN v0.26→v0.27、代码基线 `f3df3024`/M26 已合并）已由 main 用 Edit 同步并提交 20a32d6（2027-01-02；plan ACL 不可写）；本收口不跑 cargo、不 push/不部署/不 ssh；不改代码/测试/DDL/schema/配置。
19. **M27 CI 红修复立项（2027-01-02，Proxy item 591 / 用户报告）**：Q-stock_a_spider-001=A（main@data 裁定）：最小测试适配 `tests/pipeline_integration.rs` stale_quote 用例对齐 M26 已验收契约 §3.2（不改 `src/**`/不改 M26 契约/不加 allow/不放松断言）；`TODO-M27.md`（`tdd: false`；测试-only；docs-only 立项；不阻 01-04 GO）；后续 lane commit → main `lane_merge` → 收口 docs → data-main 批准 push → GitHub CI run success；`README.md` 顶部块（PLAN v0.27→v0.28、M27 立项）plan ACL 不可写 → 由 main 按需用 Edit 同步。
20. **M27 收口（2027-01-02）**：merge `1554e91e`（lane commit `b9e1d026`；approval `ap-myehfx1z-75ee3d`；受验 `79ea310a`；E1 red rc=101 → E6 lane verify exit=0 → E7 canonical 复跑 exit=0；Q-stock_a_spider-001=A closed）；
    lane_merge 首试缺字面 `- **回归命令**:` 被拒 → main `--force` 放行（原因记入 `TODO-M27.md` §6），TODO §4 已补字面回归命令（含 build.lock 票 FIFO + PG db/pipeline 全量 + all-targets + fmt + clippy + diff-check）；代码基线 `1554e91`；
    `README.md` 顶部块（PLAN v0.28→v0.29、代码基线 `1554e91`/M27 已合并）plan ACL 不可写 → 由 main 用 Edit 同步；push 由 main 按 data-main 批准流程执行（secret 扫描 0 命中）；不部署/不 ssh。
---

## 7. 变更记录

| 版本 | 日期 | 变更 |
|---|---|---|
| v0.1 | 2026-12-04 | 首版：M1（v0.4.1 合 main + 部署资产收口）、M2（B14）；补齐只读核实与 F1–F7 |
| v0.2 | 2026-12-04 | 按 main 决定更新：M1 加本地 annotated tag 与 README "无 --version" 注记；F4 立项 M3；B2 转出；演练只 `docker stop` |
| v0.3 | 2026-12-05 | M2 定案：源级 800ms 预算 + cycle 4000ms + 陈旧行情防护；补 R1–R6、F8；东财并发化转出 |
| v0.4 | 2026-12-05 | M3 定案：shell `spider_watch.sh`（不改 src）、start.sh 加锁/pid 守卫、飞书限频告警；F8 评估结论维持快速失败 |
| v0.5 | 2026-12-15 | Track C（D101–D103）：M4–M7 立项；只读盘点 + 单源/SHM/统一帧契约提案（`docs/a-online-*.md`）；待签核 |
| v0.6 | 2026-12-15 | Track C M4 签核 + M5/M6/M7 实现验收合并（v0.7.0：统一帧/SHM、单 fetcher 单写 PG、5 档录制 + runbook）；收尾 ops 切换/回滚清单 |
| v0.7 | 2026-12-16 | Track C 切换完成验收（W1/W1b/W2 通过、已知源差异 f6≠f7+f8 口径）；M8 立项（cycle_timeout 指标化/调优、SHM-serial/PG 语义、serial gap 验收口径；今天不改） |
| v0.8 | 2026-12-22 | M8 展开（Part A：T1 结构化日志+`cycle_metrics.json`、T3 协作停止+保留 gap 语义、T4 验收口径；Part B：T2 调优实测/T5 可选第二批）；不改默认运行参数 |
| v0.9 | 2026-12-22 | M8 Part A 验收通过（T1/T3/T4 + 测试/文档，证据 `docs/evidence/M8.jsonl`）；Part B（T2 调优实测/T5 可选）转后续 M9 第二批；Cargo 版本保持 0.7.0 未 bump |
| v0.10 | 2026-12-23 | D173 / Q-root-129 选项 B：新增 M10 草案（`klines` TW 1m 部分覆盖索引 DDL/EXPLAIN/锁 IO 评估 + TW 1m `pg_retention` 清理链路核实；只读/方案，未改 schema；`TODO-M10.md` 草案） |
| v0.11 | 2026-12-23 | 按 plan@infra 复核修订 M10 v2：撤回无索引 Seq Scan 旧结论（op-mxzm0mip 实测 klines_pkey Index Only Scan）；PK 列序疑点/真实 SQL 未实测/heap fetch+VM+统计过期；**P2 CREATE INDEX 暂缓**，先只读实测元数据+真实 EXPLAIN，再评估 VACUUM (ANALYZE)/索引重评/查询改写；docs/sql 标暂缓 |
| v0.12 | 2026-12-23 | D173 P2 实测收口：真实 console SQL 52.010 ms / Heap Fetches 0 / Index Only Scan klines_pkey（VM allvis 0.9741）；PK 确认 (market,code,period,ts)；**P2 CREATE INDEX 撤回/取消，不 CIC 不 VACUUM**；docs/sql 0002 标历史未执行；M10 v3 |
| v0.13 | 2026-12-23 | main 授权新增 M11 CI harness 修复（run 50806495597 triage：ubuntu __pycache__ 脏树 / macos PEP 668）：.gitignore + ci.yml；TODO-M11.md |
| v0.14 | 2026-12-24 | P1 `babc59555`（高 IO 25.2 s）重开 P2：`docs/klines-tw-1m-index.md` v4、`docs/sql/0002_*` active 草案（最小部分覆盖索引 `idx_klines_tw_1m_ts_code` + DROP CIC 回滚）、M10 v4（ops 低峰条件窗口执行单/ops_request 建议/ETA、TW 1m retention 核实结论与条件 scoped apply、plan@market_data 对齐点）；只读/规划，不改 schema/不执行 DDL |
| v0.15 | 2026-12-30 | 新增 M12（R-CON-01 权益读模型/环境维度契约）：`docs/equity-daily-env-schema.md`、`docs/sql/0003_equity_daily_env.sql` + `_rollback.sql` active 草案（additive `env_class/env_sub` + 新 PK）、`TODO-M12.md`；旧行空串=legacy_unknown 不推断；切换连续性/回滚；离线契约测试；docs-only/SQL 草案/不改 schema/不执行 DDL |
| v0.16 | 2026-12-31 | 新增 M13（G18）：M12 的 S1/0003 ALTER 草案整体 SUPERSEDED（方案 A 新表 `equity_daily_env` 为准，权威 DDL 见 `market_data/docs/equity-env-schema-20261230.md` §2）；`docs/equity-daily-env-schema.md` + `docs/sql/0003_*` 标 SUPERSEDED 并加 SQL fail-closed 安全门；`TODO-M13.md`；docs-only/不改 schema/不执行 DDL/不删历史文件/不 push |
| v0.17 | 2026-12-31 | 新增 M14（item 242）：README 顶部 `last_verified: 2026-12-31` 块与真源指针 + 结构树最小修正；新增 `docs/truth-inventory-20261231.md` 第一轮真源清单（状态/权威指针；生产状态「待 ops 只读确认」）；`TODO-M14.md`；docs-only/不改代码/测试/schema/DDL/不执行 DDL/不删历史文件/不 push |
| v0.18 | 2026-12-31 | 新增 M15（item 280）：新增 `docs/index.md` 文档索引唯一真源（主题→权威文档→`last_verified`→owner + 文档规则）；权威/现行文档头部加 `last_verified: 2026-12-31`（PLAN、Track C `a-online-*`、`klines-tw-1m-index.md`）；historical 文档头部加状态行（`a-online-inventory/switch/activation/s2-close-checklist`）；`docs/truth-inventory-20261231.md` 增补；`TODO-M15.md`；docs-only/不改代码/测试/schema/DDL/不删不搬文件/不动 evidence 与 milestones/不 push |
| v0.19 | 2027-01-01 | 新增 M16–M20（audit item 309 P0/P1，TDD lane）：M16 P0 #1 SHM epoch 清环/seq 复位（`src/shm.rs`）；M17 P1 #2 `finalize_day` 排除 W1/Month1（`src/kline.rs`）；M18 P1 #3 price≤0 校验（`src/pipeline.rs`/`kline.rs`/`publisher.rs`）；M19 P1 #4 close/pool 超时（`src/main.rs`/`db.rs`/`config.rs`/`pipeline.rs`）；M20 P1 #5 东财并发早退（`src/source/eastmoney.rs`）；`TODO-M16..M20.md`；P2 不做仅登记 |
| v0.20 | 2027-01-01 | 新增 M21（docs-only；audit item 341 FAIL-1）：文档基准 HEAD-agnostic 小修——`docs/index.md`/`PLAN.md` 的 `last_verified` 去 canonical HEAD `79b7118` 写死，统一「代码基线 `ebbd4c7`；其后仅 docs-only 提交，HEAD 以 `git log -1` 为准；校验：`git rev-parse HEAD` 与 `PLAN.md` M1–M21 状态」；文档规则/索引/truth-inventory 同步；`README.md` 顶部块由 main 同步；`TODO-M21.md`；不改代码/测试/schema/DDL/不 push |
| v0.21 | 2027-01-01 | 新增 M22（docs-only；item 365）：OP-B `op-mybx7hkf-7b8b27`（2026-12-31T18:54:48Z exit 0）已建表 `public.equity_daily_env`（database `stock_a_spider` / schema `public`；14 列 / PK / 2 CHECK / 0 行；旧表 218 行未动）；校正 `stock_a_spider.equity_daily_env` 误读，统一「database `stock_a_spider` / schema `public` / 表 `public.equity_daily_env`」；truth-inventory/index/equity-daily-env-schema 头部/0003 SQL 注释/PLAN 同步；`README.md` 由 main 同步；`TODO-M22.md`；不改代码/测试/DDL/不 push |
| v0.22 | 2027-01-01 | 新增 M23（docs-only；audit draw `20261231T223528Z-b03717` FAIL-1）：代码基线校正为 `813de0a`（M18 修复；merge `67437b7`）——`git log ebbd4c7..HEAD -- src tests Cargo.toml Cargo.lock` 实有 M16–M20 五个代码里程碑合并，最新改码 `813de0a`，其后 `31adab8`/`dda4e1b`/`edfd1d1` docs-only；统一 README/PLAN/`docs/index.md` 口径 + §0 规则 6 示例 + 校验（`git rev-parse HEAD` + `git log --oneline <base>..HEAD -- src tests Cargo.toml Cargo.lock`（应为空）+ `PLAN.md` 状态）；M21 历史原文保留；登记 P2 观察项（有效价谓词三处重复 → 抽 `valid_price` helper，不实现）；`README.md` 由 main 同步；`TODO-M23.md`；不改代码/测试/DDL/不 push |
| v0.23 | 2027-01-01 | 新增 M24（P2 批次 1，TDD lane；data-main 2027-01-01 派单）：P2 #7 `src/publisher.rs` finalized 去重按 CN 日裁剪（保留当前 + 前 1 日；窗口内去重不变）；P2 #9 `src/pipeline.rs` seed 仅同 CN 自然日才恢复量基线（跨日首样本 delta=0）；P2 #11 `src/scheduler.rs` + `src/main.rs` WaitUntil 分段休眠（`IDLE_WAIT_SEGMENT=30s`/`idle_wait_duration`）+ 每段回 loop 顶部热更新 + 日志降噪；测试 `tests/publisher_finalized_prune.rs`、`tests/pipeline_seed_volume.rs`（PG ignored）、`tests/idle_wait_config.rs`；`TODO-M24.md`；P2 #8/#10/#12/#13/#14 不动；不改帧/SHM/表结构/配置结构/其它仓；不部署/不 ssh/不 push |
| v0.24 | 2027-01-01 | M24 收口（docs-only closeout）：M24 已验收/已提交/已合并 `65f72f43`（lane commits `88e10a9d` + gate 修复 `6986ae34`；approvals ap-mycjl3mu-ef38d3 + ap-mycjqgkv-a09578；lane released；lane_merge local 回归 exit 0）；PLAN M24 行/§/§6 标合并 + 代码基线更新为 `65f72f43`；`TODO-M24.md` 增合并记录（含 3 处收口注记：D-3 及更早 finalized 重放去重不支持、契约 3 `next<=now→IDLE_WAIT_SEGMENT`、phase P2）；E10 docs 自检 exit 0；不改代码/测试/配置/DDL；不 push/不部署/不 ssh |
| v0.25 | 2027-01-01 | 新增 M25（docs-only 文档基线收口；data-main 派单；audit draw `20270101T074029Z-0081fb` FAIL-1）：`docs/index.md:3` 代码基线由 `813de0a` 同步为 `65f72f43`（M24 merge；`git log --oneline 65f72f43..HEAD -- src tests Cargo.toml Cargo.lock` 为空）+ `PLAN.md` M1–M25 状态；`docs/index.md` §0 规则 6 加 M24 注记 + 新增规则 10「收口自检只读 grep 断言」（三处 README:3/docs/index:3/PLAN:3 基线一致且等于 `git log -1 --first-parent --format=%h -- src tests Cargo.toml Cargo.lock`，不一致阻断/回填）；`docs/truth-inventory-20261231.md` 同步（含 TODO-M24/TODO-M25 行）；`TODO-M25.md`；`docs/evidence/M25.jsonl` 真实 grep 断言 exit 0；`README.md` 不在 plan ACL（main 已于 83f2d45 同步）；M21/M23/M24 历史原文保留（加 M25 注记：M24 合并后基线 `65f72f43`）；不改代码/测试/配置/DDL；不 push/不部署/不 ssh |
| v0.26 | 2027-01-01 | 新增 M26（docs-only 立项；TDD；P2；broker-main 定时审核 draw `20270101T125525Z-8ca548` FAIL-2；Proxy 21:0x CST handoff `msg_7d04adb4f5d2`；item 543 FAIL-2）：重启跨分钟/跨日边界后旧 bar 只留 `finalized=false`、永不发 `finalized=true` 帧（`src/db.rs:302-305` 只 seed 当前 bar；feed/finalize_day 只作用内存聚合器；`scheduler.last_finalize_day` 仅内存；PG 不丢行；违 `docs/a-online-frame-contract.md:130-133`）；方案 A 推荐：启动 `seed_at` 对 PG 最新 stale 行（`ts < bar_start_for(period, now)`）补发一次 `finalized=true`（只读 PG 不写 PG；当前行 guard 跳过已 rollover；同进程/同 epoch 去重；跨 epoch 每启动每 `(symbol, period)` ≤1 帧重述；多日缺失只补最新一行不造行）；备选 B 仅文档化（不推荐）；顺带 `valid_price` 三处重复谓词抽取 + `cn_day_start_for_date`（main `day_start_epoch_ms` 复用，行为零变化）；测试 `tests/startup_finalize_recovery.rs`（PG ignored）+ `tests/valid_price_helper.rs`（非 PG）；`TODO-M26.md`；`docs/index.md`/`docs/truth-inventory-20261231.md` 同步（`PLAN.md` M1–M26 状态）；cargo lane 记入 build.lock 目录票队列规则 + 21:05 判死票口径；不改代码/测试/DDL/schema/帧格式/config/CLI/equity；不 push/不部署/不 ssh；不影响已发结论、不阻 01-04 GO |
| v0.27 | 2027-01-02 | M26 收口（TDD lane 实现已验收/已提交/已合并 `f3df3024`；lane commit `9b41da61` + canonical TODO docs `970dd28d`；approvals `ap-myefgph9-08f050` / `ap-myef4z1k-66da30`；lane `stock_a_spider-M26-6bf8a6` released；lane_merge local 回归 exit 0）：启动 seed 恢复 stale bar 补发 `finalized=true`（`load_seed_klines` current/stale + `seed_at` guard）+ `valid_price`/`cn_day_start(_for_date)` helper 抽取（行为零变化）；测试 `tests/startup_finalize_recovery.rs`（PG 7 passed）+ `tests/valid_price_helper.rs`（4 passed）；E7/E8 red exit101 → E10/E11 green → E12 §4 回归 exit 0 REGRESSION_OK / E13 / E14 verify；Q-stock_a_spider-M26-001 答 A（test 文件级 allow(clippy::too_many_arguments) + handoff_note 重冻结，sha aa5df866→830741aa）；§4 产物 mtime gate 修正双路径（`debug/build/stock_a_spider/*/out` + `debug/deps`）；`docs/a-online-frame-contract.md` §3.2 增启动补 finalize 边界注记；PLAN 基线 `f3df3024` + M26 行/节/§5/§6/§7；`TODO-M26.md` 合并记录；`docs/index.md`/`docs/truth-inventory-20261231.md` 同步；`docs/agent-questions.md` 纳入 Q-M26-001 关闭记录；`README.md` 顶部块由 main 于 20a32d6 同步（1 file +2/-2）；不改代码/测试/DDL/schema/配置；不 push/不部署/不 ssh |
| v0.28 | 2027-01-02 | 新增 M27（docs-only 立项；测试-only；`tdd: false`；Q-stock_a_spider-001=A；Proxy item 591 / 用户报告；紧急·CI 红修复）：GitHub CI runs 53302633153 @20a32d6 / 53302707047 @8ce6aaf 仅 PostgreSQL job `Pipeline integration test` 失败 `stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames`（`tests/pipeline_integration.rs:293` `write_count(Bar)` left:1 right:0；本地 PG 复现 rc=101）；根因 M26 `seed_at` 对昨日 D1 按已验收契约 §3.2 补发 finalized=true 重述帧（M26 test B 同场景断言 2 帧），stale_quote 旧累计断言未计入 seed 帧；PG 无 finalized 列无干净代码判据；方案 A 最小测试适配（不改 `src/**`/不改 M26 契约/不加 allow/不放松断言）：新增强断言（seed 重述 1 帧内容/seq/来源；stale cycle 增量 0 帧+PG 不变；fresh 增量各 1、Bar 累计 2）；记录旧/新 sha256+diff；完整 PG integration（`db_integration`+`pipeline_integration` 全量 `--ignored --test-threads=1`）+ `--all-targets` + fmt + clippy + `git diff --check` 全 rc0；影响仅 `tests/pipeline_integration.rs` + 文档；`TODO-M27.md`；`PLAN.md` M27 行/节/§5/§6/§7；`docs/index.md`/`docs/truth-inventory-20261231.md` 同步；不改代码/DDL/schema/配置；不 push/不部署/不 ssh；不阻 01-04 GO |
| v0.29 | 2027-01-02 | M27 收口（测试-only 修复已验收/已提交/已合并 `1554e91e`；lane commit `b9e1d026` + approval `ap-myehfx1z-75ee3d` + Q docs `b2ad2e2`；lane `stock_a_spider-M27-80389f` released）：`tests/pipeline_integration.rs` stale_quote 用例最小适配对齐 M26 §3.2（+52/-3；sha256 `edde203f…`→`e7aadf59…`；新增强断言：seed 重述恰 1 帧 finalized D1 + seq/epoch/来源；stale cycle 增量 0 帧+PG 不变+已收盘 volume 999；fresh 增量各 1、Bar 累计 2、今日行=1）；受验 `79ea310a`；E1 red rc=101 → E2 lock-timeout rc=97 → E3 exact rc=0 → E4/E5 定位 fmt/clippy gate → E6 lane merged verify exit=0 → E7 canonical 复跑（head `1554e91e`，clean；单票单次持锁）exit=0（DB_INTEGRATION 2/PIPELINE_FULL 2/ALL_TARGETS/FMT/CLIPPY -D warnings/DIFF_CHECK 全 rc0）；lane_merge local 首试缺字面回归命令被拒→main --force；TODO-M27 §4 补字面 `- **回归命令**:` + §6 收口记录（force 原因/回归/sha/evidence）；`docs/a-online-frame-contract.md` §3.2 增 M27 注记；`docs/index.md`/`docs/truth-inventory-20261231.md` 同步；代码基线 `1554e91`（M27 merge）；`README.md` 顶部块由 main 同步；push 由 main 按 data-main 批准流程执行；不改 `src/**`/DDL/schema/配置；不部署/不 ssh |
