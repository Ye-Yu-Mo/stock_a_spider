---
sha: 7d4f8c7ad606e0666cbf2c2cdb5d815a70af4ffe
status: accepted
tdd: false
phase: P3
---

# TODO-M4: Track C 在线 A 股——只读盘点 + 内网单源设计 / 统一帧扩展契约（签核）

> 对应 PLAN：`PLAN.md` § M4（v0.5，2026-12-15）　状态：待实现　事实基准：2026-12-15
> 依据：`trade_system/docs/13-online-data-plan.md`（D101–D103）、`docs/decisions.md` D101–D103、
> `docs/10-modules.md` M2、`quant-core/docs/{qc-dist,market-shm,single-market-fetcher}.md`、
> `market_data/docs/{tw-online-track-b,tw-online-frame-contract}.md`；`infra/inventory/*`（2026-12-10 快照）。
> 执行者：todo（docs 核对/补全）；验收：plan + main（跨仓契约与范围确认）；**不写代码、不部署、不 ssh/不动线上。**

## 0. 边界

- **做什么**：
  - 核对并补全只读盘点 `docs/a-online-inventory.md`（按仓内代码/文档/快照交叉核对，不凭印象）：
    - 拉取/写入链路：`src/main.rs`、`src/pipeline.rs`、`src/db.rs`、`src/kline.rs`、`src/scheduler.rs`、
      `src/source/*`、`migrations/0001_init.sql`；三源 failover/超时、单位换算（腾讯字段 57/37、量×100）、
      `ticks`/`quotes`/`klines` 主键与写语义、五档 `QuoteSnapshot` 仅推送不落库、WS best-effort 无 ACK；
    - 消费者矩阵：`factor_maker/src/factor_maker/feed.py`（psql `klines A 1d`）、
      `console/backend/src/console_api/data/marketdb.py`（`_psql_klines cn 1m` / `latest_psql_prices`）、
      `market_data/scripts/archive_daily.py`、`src/market_data/retention/pg.py` + `retention-policy.yaml` +
      `docs/pg-retention.md`、`infra/scripts/reporting/backup_pg_market.py`、`check_freshness.py`、
      `factor-research/scripts/{t_screen,t_sim}.py`、`ex_monitor/src/{quote,run}.rs`；
    - 进程/定时：`infra/inventory/cron/leaf.crontab`（12-10 快照）与 `infra/docs/evidence/OPS.jsonl` 中
      12-12 M47 apply 的 crontab 改动（`archive_daily --clean` 整行被注释 → 每日导出是否停摆标「待 ops 复核」）；
    - 不可再生/可回补清单与 5 档盘口未录制事实；重复拉取点（`ex_monitor` Air 直连腾讯等）；`quotes` 无 canonical、
      PG `klines(1d)` 不在 `archive_daily`、`backup_pg_market` 全表 dump 等缺口；
    - 待 ops 只读复核清单（线上 `config.toml`、12-10 后 crontab 变化、PG 行数/窗口、`/dev/shm`/磁盘、ex_monitor 配置）。
  - 核对并补全设计 `docs/a-online-track-c.md`：单 fetcher → 统一帧 → SHM → 同进程单写 PG 7 天热库 + 每日 Parquet；
    `/dev/shm/trade-cn/` 独立命名空间（布局逐字节对齐 `quant-core/docs/market-shm.md`）；D103 验证即切/旧线回滚；
    M5–M7 拆分；跨仓 handoff（quant-core/market_data/infra-ops/factor_maker/console/factor-research/ex_monitor）。
  - 核对并补全契约提案 `docs/a-online-frame-contract.md`：43B 信封与 Track B kind=6/7 字段 1–14/1–5 不变，
    追加 15–18（`in_vol`/`out_vol`/`bids`/`asks`）与 6 `serial`，申请 kind=8 `bar`；`market` 3=SSE/4=SZSE；
    canonical `SSE:`/`SZSE:`；`symbol_id` interned u16 + `trade-cn-symbols.json`；定点/单位/seq/坏帧/测试锁字节。
  - 输出待签核清单（`docs/a-online-track-c.md` §9）：① kind=8/扩展字段与 quant-core 确认；② SHM 归属/reader；
    ③ 每日导出/7d guard 收口（market_data）；④ `ex_monitor` 重复拉取点；⑤ 不可再生 5 档录制；⑥ 下游是否切 SHM；
    ⑦ ops 只读复核。
- **不做什么**：不改 `src/**`/`tests/**`/`Cargo.toml`/`deploy/**`/scripts；不部署、不改 cron、不 ssh/不动线上；
  不实现 M5–M7（签核后再立 TODO）；不改 `market_protocol`/quant-core/market_data 代码；不碰 broker/THS/真钱/EC。
- **禁止改动**：实现源码/测试/依赖、其它仓、既有 evidence 文件、`docs/agent-questions.md`。

### 0.1 影响文件

- **影响文件**：
  - `docs/a-online-inventory.md`
  - `docs/a-online-track-c.md`
  - `docs/a-online-frame-contract.md`

## 1. 任务

### T1 — 盘点核对补全
按 §0 清单逐项核对，把「读码事实 / 文档记录 / 12-10 快照 / ops 证据 / 待 ops 复核」分开标注；
补齐 `ticks`/`quotes`/`klines` 列/主键/单位/写语义、五档未落盘、消费者读取的表/节拍、保留与导出三处重叠、
12-12 `archive_daily` cron 风险、重复拉取点、不可再生清单。

### T2 — 设计与契约核对
确认 `a-online-track-c.md` / `a-online-frame-contract.md` 的帧字段表（与 Track B 字段号不冲突、仅追加）、
单位换算（价×1e8、量股、额元×1e8）、SHM 布局/命名空间/symbol registry/epoch-seq-gap、PG 单写/schema 不变、
7d 热库与每日导出 owner、D103 切换/回滚、M5–M7 拆分。与 `quant-core/docs/{market-shm,qc-dist}.md` 逐条对照。

### T3 — 签核清单
把跨仓/用户决策项列成给 main/quant-core/ops/user 的明确问题（见 §9），**不自行拍板跨仓项**。

## 2. 验证

- `scope_check(M4)` PASS（仅 3 个 docs 文件 + PLAN/TODO）。
- 文档内部事实与仓内代码/文档一致：todo 报告里列对照表（引用文件/函数/字段）。
- **不跑网络/不 ssh**；live 核对交 ops 回填。

## 3. 验收标准

- [x] `a-online-inventory.md` 覆盖：拉取源与三源/超时/单位、三张 PG 表 schema/写语义/频率/体量、五档未落盘、
      消费者矩阵（factor_maker/console/market_data archive+retention+backup+freshness/factor-research/ex_monitor）、
      进程与定时（标快照/证据/待复核）、重复拉取点、保留/导出三处重叠与 12-12 导出 cron 风险、不可再生清单、ops 复核清单。
- [x] `a-online-track-c.md` 含：目标架构（单 fetcher→帧→SHM→PG 7d/日导出）、PG writer 同进程与 schema 不变理由、
      SHM 命名空间与符号表、D103 切换/回滚、M5–M7 拆分、跨仓 handoff、§9 签核清单。
- [x] `a-online-frame-contract.md` 含：43B 信封、kind=6/7 兼容追加字段、kind=8 bar 定义、canonical symbol/market/
      symbol_id 约定、定点/单位/flags/坏帧/seq/兼容与待 quant-core 确认清单。
- [x] 未改代码/未部署/未 ssh；`scope_check(M4)` PASS。

## 4. 证据要求

```text
evidence_run(command="git diff --stat && git status --short")
```

（docs 阶段无代码测试；只记录文件清单/只读核对命令，如需要可用 `git diff` 与 `scope_check(M4)`。）

## 5. 交付与下一步

- 签核后：plan 写 TODO-M5（帧+SHM 库，TDD）→ TODO-M6（单 fetcher/SHM 发布/PG 单写/停旧路径，TDD）→
  TODO-M7（7d/日导出收口/可选 5 档录制/ops runbook，TDD），再 spawn todo lane（red→green→verify）。
- 跨仓 handoff：quant-core（kind=8/扩展字段/SHM reader）、market_data（archive_daily 恢复/`quotes`/`1d` 口径）、
  infra/ops（只读复核/切换/回滚）、factor_maker/console/factor-research（PG 不变，可选 SHM client）、
  ex_monitor（重复拉取点例外/后续接入）。

## 验收记录

- 2026-12-15T13:56:19.592Z **通过** by plan — head 7d4f8c7a (dirty)
  - 依据: git log --oneline -6 && ls -l docs/a-online-inventory.md docs/a-online-track-c.md docs/a-online-frame-contract.md && grep -n "M4" PLAN.md | head (exit 0)
  - 说明: plan 验收 M4 docs-only closure：三份盘点/设计/契约文档已提交并签核（01e22f0/9b806ac/7d4f8c7/e1e9e25），main+quant-core 确认，证据 E1 scope_check PASS；已补 TODO-M4 §6 closure 记录。M5–M7 已实现合并。 注意：最新证据之后工作区又发生了变化，建议重新跑 evidence_run。

## 6. docs-only closure 记录（plan 补写，2026-12-15）

- M4 为 docs/签核里程碑（`tdd: false`）：交付 `docs/a-online-inventory.md`、`docs/a-online-track-c.md`、
  `docs/a-online-frame-contract.md`（提交 01e22f0 / 9b806ac / 7d4f8c7 / e1e9e25）；main 签核 + quant-core 确认
  已回写 `a-online-track-c.md` §9/§11、`a-online-frame-contract.md` §6。
- 验收：plan accepted（受验 SHA 7d4f8c7a；证据 `docs/evidence/M4.jsonl` E1/E2）；提交 1b065a6c / 合并 04e14a0b；
  M4 lane 已释放；0 个源码改动、未部署/未 ssh。
- 后续运行态验收与切流清单不在 M4：见 `docs/a-online-activation.md`（S1–S3、OP-V4/S1/S2/S3）。

