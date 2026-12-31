# equity_daily 环境维度、账户口径与切换方案（R-CON-01 / stock_a_spider M12）

> **SUPERSEDED（2026-12-31，G18）**：本文的 S1（ALTER 旧 `equity_daily` 加 env 列 + 换 PK）与 `docs/sql/0003_equity_daily_env.sql` 已作废、禁止执行；用户已定方案 A——新建独立表 `public.equity_daily_env`（database `stock_a_spider` / schema `public`；OP-B `op-mybx7hkf-7b8b27` 2026-12-31 已建表，0 行），旧表 `public.equity_daily` 冻结只读、不 ALTER。权威 DDL/契约见 `market_data/docs/equity-env-schema-20261230.md` §2 与 `market_data/docs/equity-read-interface-20261230.md`；本文件仅留作历史/口径参考。（M22，2027-01-01：仅本头部指针命名校正，历史正文未改。）

> 状态：**SUPERSEDED 历史草案（G18，2026-12-31 见文首注）**；原文 2026-12-30，plan@stock_a_spider，只读/方案；**不改 schema、不执行 DDL、不写代码、不部署**。
> 关联：market_data **M283**（export 锁/重试可靠性与可见告警、最小 writer 规格）、**M284**（EquityBatch/snapshot exporter + equity EnvRegistry seed）；infra **M95**（中央 EnvRegistry 格式 + 快照交付）；新 Console 只读消费。
> 事实基准：ops 2026-12-30 10:58Z 只读实测（PG `equity_daily`）+ 本机仓内文档/源码；标 **U** = 待 ops/用户确认。

## 0. 结论（先看）

1. 权威 = leaf PG `stock_a_spider.equity_daily`（10 列；count=215，min 2026-10-22，max trade_date **2026-12-30**，max written_at 2026-12-30 09:39:00Z；source=console:sampler 87 行 / import:equity.duckdb 128 行）。
2. 现唯一写者 = leaf `console.service`（uvicorn `console_api` 127.0.0.1:8501；`CONSOLE_EQUITY_WRITE=pg`）。D276 只删本地，leaf 未删；**OP-CLEAN-1 执行前必须已明确替代/停写方案**（main 10:34Z：OP-CLEAN-1 维持 hold；不恢复旧 console 作为产品依赖）。
3. 方案 A（proxy 10:32Z 认可）：由 **market_data 新增最小独立 writer**（`sample_equity_daily.py`，M283）——不恢复旧 console、Console 不写；stock_a_spider 提供**表结构/键/环境口径/契约**（本 M12）。
4. **旧 PK `(trade_date,market,account)` 无法区分同名账户跨环境（`crypto/perp_combo` = paper journal + 150U 实盘子账户）**：表加 `env_class/env_sub` 两列 + 新 PK `(trade_date,market,account,env_class,env_sub)`；旧行空串=历史未归类（legacy_unknown，不推断）；新 writer 按 env 键 UPSERT，**证明不跨环境覆盖**（负例测试见 §5）。
5. 若用户不批新 writer / 先执行 OP-CLEAN-1：走**冻结口径 B**——不删历史行（`allow_migrating=false`），UI/汇总仅按实际 `trade_date` 展示（≤2026-12-30），标「权益数据截至 2026-12-30」，不做插值/推算；成本 0。

## 1. 现状（ops 只读实测，2026-12-30）

| 项 | 事实 | 证据 |
|---|---|---|
| 表 | PG `stock_a_spider.equity_daily` 10 列：`trade_date date PK, market text, account text, cash numeric(18,2), market_value numeric(18,2), equity numeric(18,2), currency text NOT NULL DEFAULT 'CNY', source text, written_at timestamptz NOT NULL DEFAULT now(), market_value_status text` | `infra/docs/selfcheck-coverage.md:235`；ops 10:58Z 实测 |
| 行数/范围 | count=215；min 2026-10-22；max `trade_date` **2026-12-30**；max `written_at` 2026-12-30 09:39:00Z | ops 10:58Z |
| source | `console:sampler` 87 行（每日 09:38–09:39Z 写当日 5 行）；`import:equity.duckdb` 128 行（12-06→12-11） | ops 10:58Z |
| 账户活跃度 | 活跃 5：`cn/ex_t` 26→12-30、`cn/factor_maker` 45→12-30、`crypto/perp_combo` 26→12-30、`crypto/reversal` 26→12-30、`tw/MOCK-factor_maker` 44→12-30；休眠 3：`cn/default` 19→11-17、`crypto/main` 10→11-17、`tw/MOCK-tw-nh-rev` 19→12-16 | ops 10:58Z |
| 缺口 | 缺日 11-25、12-01、12-03；12-08 仅 4 账户（partial）；12-04 仅 5 账户；crypto 行 `market_value=NULL` + `market_value_status=unavailable`（D55） | `docs/data/offline-data.md:81`；`docs/decisions/decisions.md:845-855` |
| 旧导出 | legacy `archive/equity` Parquet（9 列，mtime 12-15 11:49Z；export_equity 12-29 10:10Z 日志「跳过（有写者在跑）」2 行）；canonical `equity/daily`（9 列，无 env/market_value_status；12-21/22/23 verify fail no common columns） | ops 10:58Z；`market_data/docs/equity-archive-canonical.md`；`docs/data/online-data.md:100` |

## 2. 表结构 / 键方案（历史草案；S1 已作废，G18 最终采用方案 A = 新建 `equity_daily_env` 表，权威 DDL 见 `market_data/docs/equity-env-schema-20261230.md` §2）

- **S1（原推荐；SUPERSEDED 已作废，禁止执行）**：`equity_daily` additive 两列 + 新 PK。
  - `env_class TEXT NOT NULL DEFAULT ''`、`env_sub TEXT NOT NULL DEFAULT ''`；
  - 旧 PK `equity_daily_pkey (trade_date,market,account)` → `equity_daily_env_pkey (trade_date,market,account,env_class,env_sub)`；
  - 旧 215 行迁移后 `env_class=''`/`env_sub=''` = **legacy_unknown**，不推断、不进 sim/live 环境视图；
  - DDL 草案：`docs/sql/0003_equity_daily_env.sql`（**SUPERSEDED 历史草案，禁止执行**，不进 `migrations/`）；回滚：`docs/sql/0003_equity_daily_env_rollback.sql`（**SUPERSEDED，禁止执行**；含跨 env 重复行保护：有重复即 RAISE，不删行）；
  - 锁/窗口：表仅 215 行，ALTER/换 PK 毫秒-秒级，需 ACCESS EXCLUSIVE；ops 只读预检无长事务 + PSI 低 + 避开 09:35–09:40Z 写入、10:10Z export、10:20Z retention；`lock_timeout=5s` 失败即回滚。
- **S2（原备选；G18 已按此方向定为方案 A：新建 `equity_daily_env` 表 + 旧表冻结只读，权威 DDL/契约见 `market_data/docs/equity-env-schema-20261230.md` §2，本行原「不推荐」判断作废）**：新建 `equity_daily_env` 表（PK 含 env）+ 旧表冻结只读；缺点：export/读模型双表，改动面更大，不推荐。
- **S3**：单列 `env_key`（如 `sim:paper`）做 PK 尾列；与 Envelope 两列不对齐、校验弱，不推荐。

**Writer 写入契约（market_data M283）**：
- 每账户 adapter 配置固定 `(env_class, env_sub, source_system, market, account)`，**env 值来自配置 + EnvRegistry 校验，不从账户名推断**；
- `INSERT ... ON CONFLICT (trade_date, market, account, env_class, env_sub) DO UPDATE`；同名账户在两环境为两行，互不覆盖；旧行空 env 永不被新写覆盖；
- 原 10 列语义不变 + 2 列 env = 12 列；`trade_date` = 服务日历日（同旧 console 09:38Z 写当日口径，UTC 日期）；`source='sampler:market_data:<git_sha>'`（新值，保留历史 `console:sampler` 不改）；`written_at=now()` UTC；crypto `market_value=NULL` + `market_value_status='unavailable'`（D55）；cn/tw 要求 `cash+market_value≈equity`（容差 0.01）且数值有限；
- 只写 `equity_daily`，DB 角色仅 INSERT/UPDATE 该表；不 DDL、不删旧行、不写其它表；单账户源失败/超时/数值异常/registry 冲突 → 该账户当日不写 + 告警（fail-closed，不写 0/假值）；同键重跑幂等。

## 3. Env / 账户 / 生效范围（equity 域；注册表格式由 infra M95 统一，本节只给 equity 种子）

| 账户 (market/account) | env_class | env_sub | env_source / 证据 | 生效范围 | 状态 |
|---|---|---|---|---|---|
| cn/ex_t | sim | mock | Air `ex_monitor` config `mock=true`；a_server mock 账户（`live_enabled=false`） | effective_from 待证（U） | 可写（writer 配置+registry 校验） |
| cn/factor_maker | sim | paper | `journal.runs.is_mock=1`；factor_maker account 配置 | 待证（U） | 可写 |
| tw/MOCK-factor_maker | sim | mock | TW broker 强制 `MOCK-*` 命名（`_MOCK_ACCOUNT_RE`）+ `mock_accounts` 表 | 待证（U） | 可写 |
| crypto/reversal | sim | paper | paper 来源（U 证据） | 待证（U） | 可写（待证据确认） |
| crypto/perp_combo | — | — | 同名 paper journal + 150U 实盘子账户（D249/D280） | — | **conflict → quarantine；writer 不写**，待用户/main 定 live/sim 口径后落 env 列 |
| cn/default、crypto/main | — | — | 休眠（止 11-17） | — | legacy_unknown/quarantine（U） |
| tw/MOCK-tw-nh-rev | — | — | 休眠（止 12-16） | — | legacy_unknown/quarantine（U） |

**历史 env 规则（proxy 10:34Z）**：
- 当前开关/账户名不能给历史记录补标；历史行一律保持空串（legacy_unknown），读模型只进「历史未归类」视图，不进 sim/live；
- 若需回填，须另立批次：EnvRegistry 条目带 `effective_from/effective_to` + 批次证据（如 TW `mock_accounts` 创建时间、`journal.runs.is_mock=1` 对应日期行、执行回执），用户/main 批准后独立 ops UPDATE；
- 同来源同名账户曾 live→sim 的，按每条记录当时的批次证据归属；无法证明 → quarantine。
- **导出不得靠同名推断**：export/canonical 只复制 PG 的 `env_class/env_sub` 列；空串只进历史/未归类导出；旧 `equity/daily`（9 列）标 legacy_historical，不混入环境视图；新 env 布局（如 `equity/daily_v2` 或 env 分区）由 market_data M284 定。

## 4. 读模型（EquityBatch；消费方=新 Console，main 暂代评审；格式与 M284/M95 对齐，不另造平行注册表）

Envelope：`schema_version, env_class, env_sub, env_source, market, account_ref, strategy_id?, source_system, source_host, source_batch_id, trade_date, captured_at_utc, data_as_of, content_sha256, data_status(complete|partial|missing|conflict)`。

- 批次键：`(env_class, env_sub, market, account_ref, trade_date, source_system, source_batch_id)`；`source_batch_id` 例 `equity_daily:20261230:console:sampler:<written_at_epoch>` 或导出 `manifest.generated_at+sha`。
- 请求：`GET /api/v1/equity/batches?env_class=sim&env_sub=paper&market=cn&account_ref=acc_fm_7f3a&trade_date_from=20261224&trade_date_to=20261230`（`env_class`+`env_sub` 必填；`account_ref`=sha256(source_system|market|account)[:12]）。
- 响应样例见 10:22Z 回复（rows：10 列 + `env_class/env_sub`；coverage：`min_date,max_date,missing_dates,partial_dates`；`data_status`：complete/partial（缺账户或缺日，如 12-08）/missing（live 权益当前为空）/conflict）。
- quarantine：`GET /api/v1/quarantine?domain=equity`（原值脱敏、冲突原因 `env_conflict|env_missing|unregistered|legacy_unknown`、来源、detected_at）；不进任何 env 表/汇总。
- 刷新/错误：快照式只读；`captured_at_utc`、`data_as_of=max(written_at)`；400 参数非法；404 无行；503 快照不可达/stale → 保留上次好快照 + stale 标记；不回退 stale archive/旧 console；缓存 key 含 env+batch+content_sha256；不跨 env 关联/汇总。

## 5. Writer 切换连续性与回滚（proxy 10:02Z 重点；与 M283/M284 联合执行）

**阶段 0 — 只读准备**：
- ops 在 OP-CLEAN-1 hold 期间只读抽取 leaf console sampling 配置/源端点/账户列表（需 proxy/user 明批或只读快照），核对 5 活跃账户权威源；
- 记录切换前基线：`equity_daily` count/min/max、每账户行数/最新日期、最近 5 日 source/written_at、export/canonical 状态、pg_retention verify 状态。

**阶段 1 — 影子只读比对（零写入）**：
- 新 writer 以 `--dry-run/--shadow` 运行（不写 PG、不启 cron）：计算 5 活跃账户（perp_combo 先 quarantine）当日行，与旧 console 写入值逐列比对（cash/market_value/equity/currency/market_value_status/source/written_at 口径），输出 diff 报告到状态目录；
- 验收：连续 ≥2 个交易日（或同一日两次采样）5 账户 0 diff（容差 0.01；crypto 仅比 equity/cash，mv 均 NULL）；任何 diff 定位后修 adapter 重跑，不放宽。

**阶段 2 — 审批 + 原子切换（任何时刻 ≤1 个 writer）**：
- 用户/main 批准后走 ops_request/ops_apply：先部署新代码/配置/DDL（0003 迁移已 SUPERSEDED 禁止执行；实际执行 market_data 新表 `equity_daily_env` DDL）+ 新 cron（09:35Z），**保持 disabled**；
- 选同一低峰窗：停旧 `console.service`（或停其 equity 写路径；OP-CLEAN-1 该步由 ops 执行）→ 立即 enable 新 cron（或单跑一次）→ 核对新行 source=`sampler:market_data:<sha>`、written_at；无论结果如何旧 console 不再被自动拉起（回滚须用户明批，不默认）；
- 单写锁：新 writer 用文件锁/flock（如 `~/data/state/equity_writer.lock`）防并发双实例；UPSERT 幂等；若侦探到旧 writer 仍在写（同 trade_date 行 source 仍出现 console:sampler 且 written_at 晚于新 writer）→ fail-closed 告警、停写、上报；
- 切换窗避开 09:35–09:40Z 写入、10:10Z export、10:20Z retention。

**阶段 3 — 切换后核验**：
- 首日：行数 5 行新增（或 4+perp_combo 仍 quarantine）、12 列值/平衡式/source/written_at 正确、export_equity 10:10Z 成功（不再被 .archive.lock 跳过）、canonical/manifest 追平、pg_retention verify 无新增失败；
- 连续多日（≥3 交易日）行数/日期连续、无缺账户、无跨 env 覆盖（PK 检查）、读模型快照 content_sha 与 PG 一致；
- 次日及后续每个交易日 09:40Z 后自动检查 + 告警（缺失/异常/冲突）。

**回滚**：
- 失败 → 暂停新 cron（disable）+ 告警；**保留历史行（allow_migrating=false，不删不清理）**；已写的新行带 source/env 列可识别，不手改 PG；
- 是否临时恢复旧 console 写入 = 需用户明批（不默认；D276 弃用）；不恢复时按冻结口径 B 展示到实际最后日期；
- Schema 回滚仅在无跨 env 重复行时执行 `0003_equity_daily_env_rollback.sql`（先停 writer，ops 审批）。（G18：该文件已标 SUPERSEDED、禁止执行；方案 A 新表回滚见 `market_data/docs/equity-env-schema-20261230.md` §2。）

## 6. 验收（离线 TDD 可先跑；本 M12 仅契约/DDL 草案，实现见 M283/M284）

1. 迁移：旧 215 行 env 空串不变；新 PK 生效；同名账户 sim+live 双行并存互不覆盖；回滚脚本在重复行时拒绝且不删行。
2. Writer：仅 INSERT/UPDATE `equity_daily` 12 列；同键双跑幂等；源失败/非有限/平衡式失败/registry 冲突/旧 writer 仍在写 → 不写+告警；env 来自配置非名字推断。
3. 历史 env 回归：旧行不进 sim/live 视图；effective 区间外不自动归类；同来源同名账户 live→sim 切换 fixture 按批次证据各归各；无法证明 → quarantine。
4. 跨环境：同 COID/同名账户不误关联；缓存 key 含 env+批；live/sim 汇总隔离；负例：旧 PK 下同名账号互相覆盖的复现 → 新 PK 下消除。
5. 导出/读模型：12 列 vs manifest rows/sha256/`_SUCCESS` 一致；legacy 与 env 分区不混；缺日 11-25/12-01/12-03、partial 12-08 coverage 正确；perp_combo 在 quarantine 列出。
6. 切换：shadow 0 diff 证据、切换窗 ≤1 writer 证明、切换后首日/多日核验记录、回滚步骤演练（dry-run）。
7. 脱敏：account_ref 哈希；无 token/完整账号/真实余额。

## 7. 分工 / 依赖 / 待核实（U）

- **stock_a_spider M12**（本文件 + 0003 DDL 草案 + TODO-M12）：表/schema/env 键/历史口径/账户映射/EquityBatch 契约/切换方案；docs-only，`tdd:false`。**（2026-12-31 G18：本文件的 S1/0003 ALTER 草案已 SUPERSEDED，权威 DDL/契约为 market_data `docs/equity-env-schema-20261230.md` §2 的 `equity_daily_env` 新表；标注见本仓 M13。）**
- **market_data M283**：export_equity 锁/重试/告警排查（archive mtime 12-15、`.archive.lock` skip）+ 最小 writer `sample_equity_daily.py` 规格与实现；**M284**：EquityBatch/snapshot exporter + equity EnvRegistry seed。
- **infra M95**：中央 EnvRegistry 格式 + 快照包（manifest/_SUCCESS/原子写/保留 N 批）+ 落盘通道。
- 依赖顺序：ops 只读抽取 console sampling 配置（0.5h，OP-CLEAN-1 hold 期间）→ M12 契约/DDL 草案 → M283/M284 实现+离线 TDD（shadow 模式）→ 用户/proxy 审批 → ops DDL 0003 + 部署 writer/cron/snapshot → shadow 比对 ≥2 交易日 → 审批原子切换（停旧 console + 启新 cron）→ 切换后核验 ≥3 交易日 → OP-CLEAN-1 其余部分按 ops 排期。Console 接口/回放不等清理窗。
- **U 清单**：console 源端点/账户精确配置；crypto/reversal env 证据；`perp_combo` paper vs 150U live 口径（用户/main）；休眠账户 env；各账户 effective_from；DDL 锁窗/PSI 实测；export canonical 新布局归属（M284）。
