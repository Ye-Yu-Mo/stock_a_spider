---
status: 待实现
tdd: true
phase: P3
---

# TODO-M8: cycle_timeout 指标化/调优 + SHM-serial/PG 顺序语义 + serial gap 验收口径

> 对应 PLAN：`PLAN.md` § M8（v0.7，2026-12-16 立项）　状态：待排期展开（**今天不改代码/配置**）
> 依据：2026-12-16 Track C 首日验收（`docs/a-online-activation.md` §S2；ops `op-mxpt0che-7bcb92`/`op-mxpt9g31-c20057`/`op-mxq65prk`）；
> 事实：`cycle 超时` 278 次（01:33:05–06:53:06 UTC）；`PG 写入失败`=0 / `db_failed`=0；SHM quote/tick write_count 765,065
> vs PG ticks 765,034（差 31 = serial_gaps 31，单 code 缺 1 serial，分散全天）；klines 覆盖 200 codes，OHLC bad=0。
> 执行者：test（red）→ todo（green）→ test（verify）　验收：plan；开工前由 plan 展开任务细节与签核。

## 0. 边界

- **做什么**：按 PLAN § M8 五项目标（超时可观测、预算/事务耗时调优、超时取消时 serial/SHM/PG 语义、验收口径固化、可选 recorder 分片评估）。
- **不做什么**：不改 broker/THS/EC/真钱；不改 PG schema；不扩 watchlist；不引入新外部拉取点/新入站端口；不直接部署（ops 流程）。
- **禁止改动**：其它仓（`infra/market_data` 等另行协调）、`migrations/**` 已有表结构、已签核帧字段号/语义（除取消语义澄清）。
- **注意**：D25 运行参数配置化+热更新；改 cycle/source 预算等资金/运行参数按用户批准与审计执行；不得硬编码阈值。

### 影响文件

- **影响文件**:
  - `src/main.rs`
  - `src/pipeline.rs`
  - `src/config.rs`
  - `src/db.rs`
  - `src/publisher.rs`
  - `tests/pipeline_integration.rs`
  - `tests/shm_publish_integration.rs`
  - `tests/config_reload.rs`
  - `config.toml.example`
  - `docs/a-online-activation.md`
  - `docs/a-online-track-c.md`
  - `docs/a-online-frame-contract.md`
  - `docs/a-online-s2-close-checklist.md`
  - `README.md`
  - `CHANGELOG.md`

## 1. 任务要点（待展开）

- **T1 可观测**：`cycle 超时` 计数/取消阶段（fetch / persist）/丢弃标的与行数/持续时间进入结构化日志与统计；
  巡检/验收脚本可读取；单测覆盖周期超时取消场景（fetch 阶段无帧无 PG；persist 阶段在途标的 SHM/serial/PG 一致性）。
- **T2 预算与耗时优化**：分析 278 次日分布（源响应/PG 事务耗时/池等待）；给出并实现可配置调优（D25 热更新，非法保留旧值+告警），
  或 per-symbol 事务耗时优化；保持源级预算与 `cycle >= 3×source` 校验；实测一个交易时段验证超时率与数据完整性。
- **T3 取消语义**：明确选择「保留 gap + 计数告警 + 不补造」或「调整 serial/SHM/PG 提交顺序」；更新契约/记录/测试；不破坏 seq/serial。
- **T4 验收口径**：更新 `docs/a-online-s2-close-checklist.md`（serial gap 必须可解释为单 code 单 serial + `cycle 超时` 证据，
  或 PG 写失败 fail-open；未解释 gap / 值损坏 / OHLC 异常仍硬门失败）。
- **T5（可选）**：M7 recorder 首日 2,621 parts / 98.4 MB 的小文件与 flush/分片参数评估（与 T1–T4 独立）。

## 2. 测试计划（开工前补命令）

- **测试命令**：`cargo test --locked --all-targets`（开工前确认）
- **回归命令**：`cargo test --locked --all-targets` + `python3 -m unittest discover -s tests/python -p 'test_*.py' -v`
- 兼容：`cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、standalone `cargo package --locked`。

## 3. 验收标准

- [ ] 超时取消可观测（阶段/丢弃量/计数）且有校验与测试；
- [ ] 调优方案落实并经一个交易时段实测（超时率下降或口径明确），配置热更新/非法值测试通过；
- [ ] SHM/serial/PG 取消语义明确、测试锁定、文档同步；
- [ ] `docs/a-online-s2-close-checklist.md` 验收口径更新；证据入 `docs/evidence/M8.jsonl`；`scope_check(M8)` PASS。
