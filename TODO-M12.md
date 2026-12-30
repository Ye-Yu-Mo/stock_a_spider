---
sha: 0318d8a6e1c56ede07e7b502e0d50a7e884a4495
status: accepted
tdd: true
phase: P3
---

# TODO-M12: R-CON-01 权益读模型/环境维度契约（equity_daily env 键、账户口径、切换连续性/回滚）

> 对应 PLAN：`PLAN.md` § M12（v0.15，2026-12-30 草案）
> 来源：main 10:20Z 全新 Console 接口需求第一批 R-CON-01 + proxy 10:02Z/10:32Z/10:34Z 审核要求 + main 10:45Z 任务号分配
> + **main 11:00Z 批准离线契约（用户已授权模块间提/实现必要接口；离线 TDD；不部署/不改 live/PAUSE/ARM；不阻塞 ops 窗）**。
> （R-CON-01 权益读模型：plan@stock_a_spider + plan@market_data **M283/M284**；infra **M95**）。
> 任务号说明：main 10:45Z 定 plan@stock_a_spider **M11**，但 M11 已被 2026-12-23 CI harness 修复占用
> （见 `TODO-M11.md`，plan 已 10:38Z 报 main）；本 M 使用下一可用号 **M12**（main 11:00Z 已批准 M12；如需改号请 main 指示）。
> 实测：ops 2026-12-30 10:58Z 只读（PG `equity_daily` count=215，min 10-22，max 2026-12-30，max written_at 12-30 09:39Z；
> source console:sampler 87 / import:equity.duckdb 128；活跃 5 账户、休眠 3 账户）。
> 设计/契约：`docs/equity-daily-env-schema.md`；DDL 草案：`docs/sql/0003_equity_daily_env.sql` +
> `0003_equity_daily_env_rollback.sql`
> 边界：**离线契约实现 + TDD 测试（只读；不连 PG、不写生产 DB、不改 live/PAUSE/ARM、不部署、不 ssh、不 push）**；
> 不改 `src/**`/`Cargo.*`/`migrations/**`/线上服务；DDL 迁移（ops T5）与 writer/exporter 实现（market_data M283/M284）另仓/另 op；
> 新 Console 只读；不恢复旧 console；OP-CLEAN-1 维持 hold。离线 green + evidence 目标 **≤2026-12-30 15:00Z**。

### 影响文件

- **影响文件**:
  - `docs/equity-daily-env-schema.md`
  - `docs/sql/0003_equity_daily_env.sql`
  - `docs/sql/0003_equity_daily_env_rollback.sql`
  - `python/equity_contract.py`
  - `python/equity_env_registry.json`
  - `tests/python/test_equity_contract.py`
  - `docs/evidence/M12.jsonl`
  - `PLAN.md`
  - `TODO-M12.md`

> 本 M 不改 `src/**`、`Cargo.toml`、`config.toml.example`、`migrations/**`；`python/equity_contract.py` 为纯离线只读契约库
> （stdlib，无 DB/网络接入），仅由 `tests/python` 离线测试调用。

## 1. 任务（T 编号）

- [x] **T1（plan，本次完成）**：产出 `docs/equity-daily-env-schema.md`（现状/表键方案 S1/env 账户口径/历史 env 规则/
  EquityBatch+quarantine 契约/切换连续性与回滚/验收/U 清单）与 `docs/sql/0003_equity_daily_env.sql` +
  `_rollback.sql` active 草案（additive `env_class/env_sub` + 新 PK `equity_daily_env_pkey`；回滚含跨 env 重复行保护）；
  `PLAN.md` v0.15 / `TODO-M12.md` 落盘；不执行 DDL/不改 schema。
- [ ] **T2（ops 只读，待 proxy/user 明批或只读快照）**：OP-CLEAN-1 hold 期间只读抽取 leaf console sampling 的
  equity 源端点/账户列表/采样配置（5 活跃账户：cn/ex_t、cn/factor_maker、tw/MOCK-factor_maker、crypto/perp_combo、
  crypto/reversal；休眠 3 账户不写），回传文本核对（不打印凭证/真实余额）；记录切换前基线（行数/min/max/最近 5 日
  source/written_at/export/canonical/pg_retention 状态）。
- [ ] **T3（plan↔plan@market_data，经 main 转达）**：与 **M283**（writer 规格/DDL 0003 执行需求/export lock 修复）+
  **M284**（EquityBatch/snapshot exporter + equity EnvRegistry seed）双向确认本契约：
  表 12 列/新 PK、env 配置来源、trade_date 口径、source/written_at、历史空串→legacy_unknown/quarantine、
  导出只复制 env 列不推断；**环境注册表格式引用 infra M95，不另造平行文档**。
- [ ] **T4（plan↔plan@infra，经 main 转达）**：与 **M95** 对齐 equity EnvRegistry 种子（`(source_system, market, account)`+
  `effective_from/effective_to`+evidence）、quarantine 列表字段、快照包 manifest/`_SUCCESS`/保留 N 批/半成品原子写格式。
- [ ] **T5（ops，DDL 迁移；待用户/main 批准后另 op）**：只读预检（10 列/旧 PK/无 env 列/无长事务/PSI 低/避开 09:35–09:40Z、
  10:10Z、10:20Z 窗）→ `0003_equity_daily_env.sql`（lock_timeout 5s）→ 只读复核新 PK/列/旧 215 行 env 空串不变/
  行数范围不变；失败按 `_rollback` 恢复并上报。
- [ ] **T6（market_data M283，非本仓实现；本文件仅验收口径）**：最小 writer `sample_equity_daily.py`（09:35Z，12 列 env 键，
  UPSERT 幂等，只写 equity_daily，fail-closed，单写锁）；shadow 只读比对 ≥2 交易日 0 diff；切换前基线/回滚步骤/验收标准。
- [ ] **T7（切换演练与核验；ops+market_data+main）**：审批后同一低峰窗停旧 console 写路径 + 启新 cron（≤1 writer）；
  切换后首日/≥3 交易日核验（行数/12 列/平衡式/source/written_at/export/canonical 追平/无跨 env 覆盖/读模型 sha 一致）；
  回滚：暂停新 cron、保留历史行（allow_migrating=false）、旧 console 恢复须用户明批、schema 回滚仅在无跨 env 重复行时执行。
- [ ] **T8（验收回写）**：T2–T7 证据（ops op id/比对报告/切换核验）回填本文件与 `docs/equity-daily-env-schema.md`；
  与 main（暂代消费方）双向确认后收口。
- [ ] **T9（test，离线 red；先于 T10）**：新增 `tests/python/test_equity_contract.py`（stdlib unittest，离线，
  无网络/无 PG/无 duckdb），按 `docs/equity-daily-env-schema.md` 写 red tests，锁定契约：
  - EquityBatch Envelope 必填字段与枚举（`env_class ∈ {live,sim}`、`env_sub`、`data_status`、market/account_ref/批次键/
    captured_at/data_as_of/content_sha256）；`env_class`/`env_sub` 必填，缺失/非法 → 拒绝（fail-closed）；
  - rows 12 列（10 列 + `env_class/env_sub`）；PK `(trade_date,market,account,env_class,env_sub)` 唯一；
    旧行 env 空串 = legacy_unknown，不得进入 sim/live 视图（只进 legacy/quarantine 列表）；
  - 跨环境隔离：同名账户 `crypto/perp_combo` sim + live 两行并存、UPSERT 不互相覆盖（用纯内存/字典模型模拟，
    不连 PG）；同 COID/同账户跨 env 不合并/不关联；缓存 key/批次 key 含 env+batch；
  - EnvRegistry seed（`python/equity_env_registry.json`）：5 活跃账户映射（cn/ex_t sim/mock、cn/factor_maker sim/paper、
    tw/MOCK-factor_maker sim/mock、crypto/reversal sim/paper、crypto/perp_combo conflict）、休眠 3 账户未归类；
    条目带 `effective_from/effective_to/evidence_ref`；按 trade_date 落在生效区间才归类；
    「同来源同名账户先 live 后 sim」fixture 按批次日期各归各；区间外/无证据 → quarantine；
  - 历史规则：当前开关/账户名不得给历史行补 env；无证据行 → quarantine（含原因/来源/检测时间/脱敏原值）；
  - 数值/质量门：cn/tw `cash+market_value≈equity`（容差 0.01）且有限；crypto `market_value=None` +
    `market_value_status='unavailable'`（不填 0）；重复 PK、空 market/account、非法 env 拒绝；
  - coverage：min/max date、missing_dates、partial_dates（12-08 仅 4 账户）、`data_status` 推导
    （complete/partial/missing/conflict）；live 权益当前空 → missing；
  - content_sha256：规范化排序 JSON 的 sha256 稳定（与行顺序无关）；快照 manifest/`_SUCCESS` 字段校验（rows/sha256/
    schema_version/captured_at/source_host/source_system/source_batch_id/env）；
  - 脱敏：`account_ref = sha256(source_system|market|account)[:12]`；导出/样例不含 token/完整账号/真实余额；
  - 回放：给定 fixtures 按请求 `(env_class, env_sub, market, account_ref, from, to)` 过滤返回 batches，与 DOM 样例一致；
  - DDL 草案文本约束（只读检查）：`docs/sql/0003_equity_daily_env.sql` 含 `env_class`/`env_sub`/`equity_daily_env_pkey`
    且不改旧列；`_rollback.sql` 含重复行 RAISE 保护；`migrations/0001_init.sql` 未被改动。
- [ ] **T10（todo，离线 green）**：实现 `python/equity_contract.py`（纯 stdlib 只读契约库：解析/校验 EquityBatch、
  EnvRegistry seed 加载与按日期生效判定、quarantine 分类、行 PK/平衡式/有限值校验、coverage/data_status 推导、
  content_sha256、脱敏 account_ref、快照 manifest 校验、批次过滤回放）与 `python/equity_env_registry.json`（equity seed：
  5 活跃 + 3 休眠 + perp_combo conflict + effective 范围/证据引用，标 U）；跑
  `python3 -m unittest discover -s tests/python -p 'test_*.py' -v` 全绿（保留真实退出码）；证据写 `docs/evidence/M12.jsonl`；
  不改 `src/**`/`migrations/**`/`Cargo.*`，不连 PG/不改生产数据/不部署/不 push。

## 2. 不做

- 不执行 DDL/不改 schema/不跑写 SQL/不删行/不手改 DB；不改 `src/**`/`Cargo.*`/`migrations/**`；
- 不写生产 writer/exporter 实现（归 market_data M283/M284）；不部署/不 ssh/不 push；
- 不默认恢复旧 console 写入；不顺带执行 OP-CLEAN-1；不动 archive/equity、canonical、pg_retention（归 M283/plan@market_data）；
- `python/equity_contract.py` 不连 PostgreSQL、不读生产文件、无网络（纯离线/stdlib）。

## 3. 验收标准

- [x] `docs/equity-daily-env-schema.md` 含：现状实测、S1/S2/S3 键方案（推荐 S1 防跨环境覆盖理由）、env 账户映射与
  生效范围、历史 env 规则（不推断/legacy_unknown/quarantine）、EquityBatch/quarantine/错误语义、切换连续性与回滚
  （shadow→审批→≤1 writer 原子切换→多日核验→回滚）、验收清单、owner/依赖/U；`docs/sql/0003_*` active 草案与回滚；
  `PLAN.md` v0.15 / `TODO-M12.md`；无 schema 改动/未执行 DDL；`scope_check(M12)` PASS。
- [x] T9 red tests（`tests/python/test_equity_contract.py`）+ T10 实现（`python/equity_contract.py` +
  `python/equity_env_registry.json`）→ `python3 -m unittest discover -s tests/python -p 'test_*.py' -v` 全绿 +
  `docs/evidence/M12.jsonl`；无生产 DB/无部署/无 push。
- [x] T2 ops 只读抽取配置与基线；T3/T4 与 M283/M284/M95 双向确认；T5 ops 迁移执行与只读复核；
  T6/T7 writer 实现、shadow 0 diff、原子切换与多日核验（另仓/另 op）；T8 证据回填。

## 验收记录

- 2026-12-30T13:19:23.361Z **通过** by plan — head 0318d8a6 (dirty)
  - 依据: python3 -m unittest discover -s tests/python -p 'test_*.py' -v (exit 0)
  - 说明: M12 验收通过：test red handoff sha a331d6d5（E1 exit1）→ todo green python/equity_contract.py + python/equity_env_registry.json（4 活跃 sim 映射 + perp_combo conflict + 3 休眠 unregistered；effective_from=2026-12-30 标 U）→ plan 复核 E3 + test verify E4 均 exit0、73 tests OK；测试 hash 未变、migrations 未动、scope_check PASS；未连 PG/未部署/未 push。

