# Track C · M6 v3 激活失败复盘与 S1–S3 验收/切流清单

> 状态：**historical**（M6 v3 失败复盘 + S1–S3 验收记录，含 12-22 M8 进展注记）；last_verified: 2026-12-31（M15 仅头部状态标注，正文未改）。后续 M8/M10 见 `PLAN.md` 对应章节。
>
> 2026-12-15 · plan@stock_a_spider。范围：M6 v0.7.0（`0df2cd9e`）激活、SHM/PG 单写、M7 五档 recorder、看门狗/锁继承、
> v3 回滚库、切流收尾与 1 周回滚窗口。依据：`docs/a-online-switch.md`、`docs/a-online-track-c.md` §11、
> `infra/docs/evidence/OPS.jsonl`（`op-mxz...`）、`infra/scripts/apply_online_track_c_m6_activate.sh`（v3）、
> `infra/scripts/lib_online_track_c_m6_rollback.sh`。**plan 不 ssh/不部署；ops 项由 main 转 ops@infra/M6。**

## 0. 当前状态（2026-12-15 13:52 UTC / 北京 21:52，非交易时段）

| 项 | 事实（OPS 证据） |
|---|---|
| M6 激活 v3（`op-mxor6i94-c55704`） | **exit=1**，已自动回滚 |
| 失败点 | `MISSING_PIPELINE_LOG`：preflight 已通过（stage sha、cron gate、旧 pid 1874317/旧 sha `131eed5b`/cfg `5c50b2f1`、8080 无监听）；swap 后新 pid 2248296 启动、新 sha `93f9e221`、日志已有 加载配置/shm_root//dev/shm/trade-cn/SHM 发布器初始化完成；但在 grep `spider 管道启动完成` 时缺失 |
| 根因（plan 判断，读脚本+日志） | **activation 脚本 readiness 竞态**：`new_start_ok` 只等 `SHM 发布器初始化完成`（publisher 构造完立即打印）就退出等待，紧接着立即 grep `spider 管道启动完成`；而该日志在 `pipeline.seed().await?` 之后，seed 对 200 标的逐条查 PG（max_serial/latest_quote/load_current_klines）可能超过数秒 → 立即 grep 必然可能落空。**非二进制/seed 失败证据**：日志已到 SHM 初始化、进程 2248296 存活到 rollback 停止；rollback 正常停新启旧 |
| 回滚结果（v3 统一回滚库 known 模式） | **成功**：停新 pid 2248296；恢复旧 binary sha `131eed5b` / 旧 cfg `5c50b2f1`；起旧 pid 2248655；`watchdog_healthy state=failures=0`；`ROLLBACK_COMPLETED` |
| 现场残留（**v4 前置必须处理**） | ① `/dev/shm/trade-cn` 被保留（`SHM_PRESERVED`，含 3 个 `.shm` + `trade-cn-symbols.json`，权限 0700/0600；旧 binary 不用该目录）；v3 脚本 preflight 有 `if [ -e "$M6_SHM" ]; then ABORT_SHM_TRADE_CN_EXISTS` → **不清理/归档会被 v4 直接拒**。② 备份文件 `stock_a_spider.backup-20261215T135241Z`、`config.toml.backup-20261215T135241Z`、`.sha256` 留在 `/home/jas/apps/stock_a_spider`（回滚物料，保留）。③ recorder unit 尚未创建（失败点在 recorder 之前）；④ `spider.log` 是旧线回滚后日志 |
| 时间窗 | 当前 UTC 13:52 = 北京 21:52，A 股已收盘；**启动后到下一交易时段 2026-12-16 01:30–07:00 UTC（北京 09:30–15:00）前不会产帧/写 ticks**。非交易时段只能做启动/SHM 文件/recorder active/锁/watchdog 静态验收；动态验收必须等下一交易时段 |

## 1. S1 — v4 激活与非交易冒烟（ops 执行，plan 验收）

### 1.1 ops 需修改/确认（交 main 转 ops@infra/M6，plan 不直接发 ops_request）

1. **修 readiness 竞态**：v4 脚本 `new_start_ok` 循环等待日志同时包含 `SHM 发布器初始化完成` **与**
   `spider 管道启动完成`（上限 30–60s；超时输出 `tail -50 spider.log` 后失败触发回滚）。不建议通过增加 sleep 蒙混。
2. **处理保留的 `/dev/shm/trade-cn`**：v4 preflight 前确认旧线未使用该目录（旧 v0.5.0 无 SHM），由 ops 归档到
   备份目录（如 `/home/jas/data/backups/m6-shm-trade-cn-<TS>/`，保留 header/symbols 供复盘）后移除
   `/dev/shm/trade-cn`，再允许新启动创建；或在脚本内显式做同样的归档+重建并打印。禁止与 `/dev/shm/qc-market-*` 混用。
3. **保留旧备份**：`stock_a_spider.backup-20261215T135241Z` 等保留约 1 周；v4 会再生成新的 `-<新TS>` 备份，按需保留两份。
4. 其余 v3 收紧保持不变：`8>&-` 锁继承、flock 唯一、身份/哈希/锁内复查、cron gate、无数据/M82 任务、
   临时 SHA→原子 mv→盘上 SHA、陷阱统一走 `m6_rollback_core`、recorder journal 无 error、SHM 文件未被 recorder 改写。

### 1.2 非交易时段验收证据（ops 回传 OPS.jsonl + plan 记，不得 `|| true` 吞错）

- [ ] **身份/版本**：`pgrep -af stock_a_spider` 恰 1 个；`stock_a_spider` 盘上/`/proc/pid/exe` sha =
      `93f9e2218469eaf879638f227f2e581e0d3cbc2773484b1da5d56f24d1d1eb6c`；`config.toml` sha = `5c50b2f1…`
      （或 ops 明确记录新的合法 cfg sha）；日志含 加载配置 / shm_root / `/dev/shm/trade-cn` / SHM 发布器初始化完成 /
      `spider 管道启动完成`；无 `WS 连接失败|ERROR|panic|PoolTimedOut`。
- [ ] **SHM 文件**：`/dev/shm/trade-cn` 0700；`trade-cn-{quote,tick,bar}.shm` + `trade-cn-symbols.json` 0600；
      selftest `{"ok":true,...}`；`kinds == {quote,tick,bar}`；symbols 数量 = 200（与当前 watchlist 一致）；
      `header.epoch` 正常（首次=1）；非交易时段 `write_count` 可为 0（正常；记录即可，不要求递增）。
- [ ] **M7 recorder**：用户 unit `trade-cn-book-recorder.service` active/running（或 ops 等价启动），
      `--status` 输出合法 JSON；`/home/jas/data/online/trade_cn/book/` 当日目录可暂为空（非交易无帧），无 error/traceback；
      SHM 文件 `stat -c '%n %s %Y'` sha 在 recorder 启动前后一致（只读证明）。
- [ ] **看门狗/锁继承**：`spider_watch.sh` 实际运行且健康（`failures=0`）；确认 `start.sh` 调用使用 `8>&-`，
      flock 可被 watchdog 再次获取（无继承锁挂死）。
- [ ] **单写/PG 基线**：`ticks`/`quotes`/`klines` 行数与最新 ts 记录为基线；旧 binary 未运行；无其它 A 股拉取进程；
      `ss -ltnp` 无 8080、无新增 A 股监听；PG 5432 仅既有监听。
- [ ] **旧路径已停**：日志无 WS 推送；`legacy_retention_enabled=false` 的弃用 warning 出现；无 `DELETE FROM ticks/klines`。
- [ ] **回滚物料**：新备份文件存在且 sha256 校验；旧 binary/config 可随时 `m6_rollback_core new` 回滚（脚本/dry 说明）。
- [ ] 记录：`OPS.jsonl` 完整输出 + plan 写本文件 §5「S1 验收记录」。

## 2. S2 — 次一交易时段 live 验收（2026-12-16 01:30–07:00 UTC，ops 只读观察）

> **触发**：S1 全绿后等待首个交易时段；期间不重启/不改配置。任一硬门失败 → 立即按 rollback（`new` 模式）回旧线并保留现场。
>
> **建议阈值（会话内 01:45 UTC 起两次采样，间隔 ≥60s；均为只读）**：
>
> **2026-12-16 S2 v2 说明**：quote 等式审计 ALERT（`pg_gap_nonzero` / `shm_gap_nonzero`）已核实为上游腾讯源
> 原始字段 `f6(total) ≠ f7(out)+f8(in)` 已知源差异（见 frame-contract §8），**不是回滚门**；
> `same_frame` 9/336 为同秒相邻 cycle 竞态（SHM 先发/PG 后提交），审计应按 `(ts, seq)` 同 cycle 对齐或容忍
> ≤1 cycle，不判写者 bug。其余硬门见下表。
> - SHM：`quote`/`tick` 的 `write_count` 每次 60s 增量 >0 且无 >10s 停滞（预期 ~200 标的×~1 轮/s ≈ 10k+/60s）；
>   `bar` 增量 >0（active 更新；`finalized` 只在边界/收盘增加）；`dropped=0`；`epoch` 稳定；
>   `latest` 的 `ts_recv_ms` 落后当前 ≤10s（交易时段内）；`selftest ok`。
> - seq/gap：每 `(kind, StreamKey)` 的 `seq` 连续 `next == last+1`；无意外 gap（允许仅由 ring 覆盖产生的
>   `Overwritten` 记录，不算写者错误）；`fallback_symbols` 日志计数应为 0（>0 记录并查符号表，不静默）。
> - PG：`ticks`/`klines`/`quotes` 的 `max(ts)` 进入当日且落后当前 ≤10s；60s 行数增量 >0（最低每标的 1 行；
>   参考 ~10k+/60s）；抽样标的 `price/volume/amount/OHLC` 与旧线同源语义一致；`ticks.serial` 连续；`db_failed=0`。
> - 下游：console `/api/v1/meta` = 200 且盘中价接口正常；factor_maker 盘中/日志无 psql/klines 报错；factor-research 只读 1m 正常。
> - recorder：交易开始后当日目录出现 part+manifest+cursor；manifest `total_rows`/rows/sha 与文件一致；
>   60s 内 `total_rows` 增长 >0；journal 无 error/traceback；SHM stat sha 不变；收盘后 `--finalize-date` 写
>   `_SUCCESS`（manifest sha/rows 一致）且重复 finalize 幂等。
> - 看门狗：`spider_watch.sh` 状态 `failures=0`、无告警；`watchdog.log` 正常。
> - **立即回滚触发门**：交易时段内 SHM `quote`/`tick` `write_count` 60s 不增或 `latest` age >30s；
>   PG 行数/max(ts) 停滞而 SHM 前进；日志出现 `ERROR/panic/PoolTimedOut`；recorder 持续 error；
>   console/factor_maker 读 PG 报错；任何数据口径/单位异常。

- [ ] **SHM 帧（交易时段内两次采样 ≥60s）**：
      `trade-cn-quote.shm`/`tick.shm`/`bar.shm` `write_count` 递增；`epoch` 不变（除非重启）；`dropped=0`；
      `--selftest` 仍 ok；Python client `--dump quote` / 自定义只读抽样：symbol / market(3/4) / `total_vol` 与
      `in_vol`/`out_vol` 各自原样核对（腾讯源 `f6≠f7+f8` 已知源差异见 frame-contract §8，sum_gap 非零不算失败）/
      五档 bids/asks / flags 合理；`seq` 每 `(kind, StreamKey)` 连续无意外 gap（next seq = last+1，fallback id=0 按 symbol 分桶）；
      最老槽未被覆盖（write_count - last_seen ≤ slot_count）或记录 Overwritten（仅当读者慢；非写者问题）。
- [ ] **PG 单写**：`pgrep -x stock_a_spider` 始终 1 个；`ticks`/`quotes`/`klines` 行数持续增长、`max(ts)` 进入当前交易日；
      抽样标的 `price/open/high/low/close/volume/amount` 与旧语义一致（同一源、单位）；`quotes` upsert 正常；
      `klines` 1m/5m/1d active + 收盘 finalize 正常；`ticks.serial` 每标的每日单调连续；`db_failed/shm_errors/fallback_symbols`
      日志观察（`fallback` 应 0；如 >0 说明符号表有缺，记录不阻断）；日志无 ERROR/panic/PoolTimedOut。
- [ ] **下游读 PG（代码不改）**：`factor_maker`（盘中轮/预检读 `klines A 1d`）、`console`（1m/实时价接口 200）、
      `factor-research` 手工 1m 查询正常；无连接错误。
- [ ] **M7 recorder 可回放**：当日目录出现 `part-*.parquet` + `manifest.json` + `_cursor.json`（收盘前无 `_SUCCESS`）；
      manifest rows/sha256 与文件 bytes 一致、symbols 非空、范围 ts 合理；duckdb 读回列顺序/定点/五档缺失 NULL 规则正确；
      收盘后 `--finalize-date <当日>` 写 `_SUCCESS`（manifest_sha256 与 manifest bytes sha 一致、total_rows 一致），重复 finalize 幂等；
      `--status` rows/bytes 记录用于校准 retention（默认 30 天）。
- [ ] **日导出/保留闭环**：收盘后 `market_data archive_daily`（`--export-only`，不带 `--clean`）产出当日
      `cn/ticks`/`cn/bars_1m`/`cn/bars_5m` canonical（按 market_data 确认的 quotes/1d 口径）；次日 `pg_retention`
      日志无 `verify_failed`（fail-closed 保行）；确认 7 天清理仍由 `pg_retention` 唯一执行（spider 不删）。
- [ ] **看门狗/健康**：交易时段 `spider_watch.sh` 新鲜度判据绿（`now - max(ticks.ts) ≤180s`、无连续告警）；
      `watchdog.log`/状态正常；M7 recorder 无 error/traceback。
- [ ] **外部单点核对**：除 `ex_monitor` v1 例外（Air 下单取价）外无第二个 A 股连续拉取者；8080 无监听/无 WS 重连日志。
- [ ] **资源/回滚窗口**：记录当日 `manifest` rows/bytes、`/dev/shm/trade-cn` 大小、磁盘余量；旧 binary/config backup
      完整保留；回滚触发判据与操作演练（如需）确认。

## 3. S3 — 切流收尾清单（S2 全绿后）

- [ ] **旧 WS 8080 push**：v0.7.0 已移除 `push` 模块/依赖；核对 leaf 无 8080 监听、日志无 WS 连接失败；
      旧配置 `[push]` 被忽略（无行为）；1 周回滚期内旧 binary 仍保留（回滚旧线时会恢复 WS 空转日志，属已知）。
- [ ] **内部 retention 停用**：`legacy_retention_enabled=false`（默认）；确认日志打印内部 retention 默认停用；
      `pg_retention` 为唯一 7 天清理 owner；`archive_daily --clean` 不再启用（market_data 确认）。
- [ ] **旧线回滚窗口**：旧 binary/config backup 保留约 1 周（至 2026-12-23）；窗口内保留回滚命令
      `bash infra/scripts/apply_online_track_c_m6_rollback.sh <TS>`（或 lib `m6_rollback_core new`）与联系人/触发门；
      窗口结束后再清 backup/旧 `[push]` 残留（需 ops 清单与 main 确认）。
- [ ] **M4 签核收口**：M4 为 docs/签核里程碑（`tdd: false`），文档已提交（`01e22f0`/`9b806ac`/`7d4f8c7`）；
      建议在 PLAN/状态中标记 docs 签核完成；若 workflow 必须 committed，可走一个 `tdd: false` 的 docs 收口 lane
      （只提交 TODO-M4 状态/证据记录，不改源码）——请 main 定口径。
- [ ] **docs/13 进度**：将 Track C 状态同步给 main 写入 `docs/13-online-data-plan.md`（见 §4 草稿）；
      `infra/inventory`（/dev/shm/trade-cn、recorder unit、stock_a_spider 版本/sha、cron/定态）由 main/ops 更新。
- [ ] **不碰**：EC/THS/broker 真钱参数、ex_monitor、台股/LOB 其它轨；不改 PG schema。

## 4. docs/13 Track C 进度更新草稿（供 main 写入伞仓）

> - **2026-12-15 Track C**：M5/M6/M7 已实现并合并 `7d4f8c7`（v0.7.0：统一帧/SHM v1、单 fetcher 单写 PG、5 档每日录制；
>   `docs/a-online-{inventory,track-c,frame-contract,client,recording,switch,activation}.md`）。S1 激活 v3 因 readiness 竞态自动回滚
>   （回滚库 known 模式验证成功）；v4 待 ops 修 readiness + 清理保留 SHM 后激活；非交易冒烟通过后，下一个 A 股交易时段
>   （12-16 01:30–07:00 UTC）做 live 验收（SHM/PG/recorder/PG 下游/看门狗），收盘后验证 archive_daily 与 pg_retention 闭环；
>   旧线约 1 周回滚。

## 5. 验收记录（plan 填写）

### S1 验收记录

**结论：通过（PASS，静态/非交易冒烟）；动态 S2 待 2026-12-16 01:30–07:00 UTC。**

- 证据：`op-mxormuq4-3a0bf1`（v4 激活）exit=0、`ACTIVATION_OK backup_ts=20261215T135953Z`；完整日志
  `.workflow/runtime/ops/op-mxormuq4-3a0bf1-1797343204234.log`；OPS 摘要见 `infra/docs/evidence/OPS.jsonl`。
- 身份/版本：旧 pid 2248655 / sha `131eed5b` → 新 pid 2265557 / `/proc/pid/exe` 与盘上 sha `93f9e221…`；
  `new_start_ok=1 waited_s=6`；`startup_markers=5/5`；`new_log_ok lines=8`；`single_spider_pid=1`；无 BAD_NEW_LOG。
- 前置处理：v3 保留 SHM 已归档 `SHM_ARCHIVED path=/home/jas/data/backups/m6-shm-trade-cn-20261215T135953Z files=5`；
  `shm_removed=yes`；v3/v4 备份 `stock_a_spider.backup-20261215T135241Z` 与 `…135953Z`、`config.toml.backup-…` 校验 OK 并保留。
- SHM：`/dev/shm/trade-cn` 0700、3 `.shm` + symbols 0600；`selftest_ok symbols=200 kinds=['bar','quote','tick']`；
  启动时 `bar` write_count=200（seed/待机 1d active 帧，seq=1/标的），`quote`/`tick` write_count=0（非交易正常），dropped=0。
- 看门狗/锁继承：`watchdog_healthy state=failures=0 alerted=0`；`start.sh 8>&-`（脚本锁定+8>&-）+ flock 验证通过；无锁遗留。
- M7 recorder：user unit `trade-cn-book-recorder.service` active（`recorder_unit=active`，pid 2265870）；
  `recorder_status_ok`：`{"dates":[],"out_root":"/home/jas/data/online/trade_cn/book","retention_days":30,...}`
  （非交易无日期，正常）；recorder journal 无 error；SHM stat sha 启动前后一致；`recorder_healthy`。
- 端口/PG：`ss -ltnp` 仅 127.0.0.1:8501 与 5432，无 8080、无新增 A 股监听；read-only 基线（main/ops 回报）
  `ticks=4,706,455`、`quotes=200`、`klines=674,470`（S2 对比基线）；PG 连接正常，无旧进程。
- 回滚：v3 known 模式已实测成功；v4 成功无需回滚；新备份 + 旧备份均在，`new` 模式回滚脚本可用（S2 前保留）。
- 备注：`finalized=200 待机` 对应启动 seed 的 200 条 bar 帧；S2 需确认交易时段 quote/tick/bar active 持续更新，
  以及收盘 `finalized=true` 仅发一次（不重发）。

### S2 验收记录

**盘中只读复核（S2 v2，ops `op-mxpnys2v-3f772a`，2026-12-16 05:14–05:16 UTC）：硬门全绿，4 条 ALERT 已定性为已知源差异（main 判定不回滚）。**

- 硬门：单 spider pid（2265557，sha `93f9e221…`）；无 8080/新增监听；SHM quote +4,849 帧/90.8s（~3,205/min）、
  tick +4,896、bar +15,112；epoch=1、dropped=0、gaps=0、200 streams；`--selftest ok`（symbols=200、kinds=bar/quote/tick）；
  PG ticks age 2.0s、quotes 200 fresh、klines 1m max_age 56s、serial missing=0、OHLC bad=0；console 200；
  recorder active、manifest 一致；watchdog failures=0；spider 日志 0 error；磁盘/资源正常。
- 4 条 ALERT（均 quote 内外盘等式审计，**非写者 bug**）：
  - 根因：直连腾讯原始字段核实 6/6 标的 `f6(total) - (f7 out + f8 in) ≠ 0`（差 0.01–0.04%，如 `SSE:560010`
    raw_gap=238,600 股）；解析器/SHM/PG 逐值一致原样透传；
  - `pg_gap_nonzero 139/200`、`shm_gap_nonzero 128/200`：同一已知源差异；
  - `same_frame` 9/336 差异：同秒相邻 cycle 竞态（SHM 先发/PG 后提交）。
  - 处理口径已写入 `docs/a-online-frame-contract.md` §8：保留 `total_vol` 与 `in_vol`/`out_vol` 各自审计，
    不静默放宽、不归一化/不伪造；合成 fixture 等式断言不变（不改代码/测试）。
- 待办（今日收盘后）：`docs/a-online-s2-close-checklist.md`（W1 07:05–07:20 UTC 只读 + W1b recorder finalize 写 `_SUCCESS`；
  W2 09:55 UTC 后 archive_daily 日导/归档校验）；结果回报 main/plan 后回填本记录并给切换结论。

**收盘后 W1 / W1b 验收记录（2026-12-16 07:25–07:34 UTC；ops `op-mxpt0che-7bcb92`、`op-mxpt9g31-c20057`）：**

- **W1（收盘只读，07:25–07:27 UTC，两次采样 ≥60s）**：
  - 进程/版本/端口：单 spider pid=2265557、盘上/`/proc/pid/exe` sha `93f9e221…` 不变；`ss` 无 8080/无 A 股监听；
    `spider.log` 07:00:09.928Z `收盘 finalize 完成 finalized=600`；`log_error_count=0`；内部 retention 默认停用（跳过）；
    非交易时段待机至 2026-12-17 09:30；watchdog `failures=0`。
  - SHM：`--selftest ok`（symbols=200，kinds=bar/quote/tick，dir 0700/file 0600）；两次采样完全一致：
    quote/tick `write_count=765,065`、bar `2,353,504`、`epoch=1`、`dropped=0`、gaps=0、bar `finalized_frames=601`；
    收盘后 write_count 不再增长（正常）。
  - PG：两次采样一致、停止增长；当日 `ticks=765,034`（200 codes，max ts 14:59:58 CST 附近）、`quotes=200`（max ts 同）、
    `klines=58,109`（200 codes：`1d=200`、`1m=48,042`、`5m=9,867`）；OHLC bad=0；`serial_gaps=31`（见下）；
    `quotes inout 200|18`（18/200 内外盘不等，仍为腾讯源 f6≠f7+f8 已知差异，收盘多数收敛；非新问题）。
  - recorder（finalize 前）：unit active 17h、journal 无 error；`--status` rows=765,065 / bytes=98,427,724 / parts=2,621 /
    `success=false`（= `_SUCCESS` 尚未写，expected pre-finalize）；manifest `manifest_ok=True`、`tot_match=True`、bad=[]、
    symbols=200、min/max ts 与交易时段一致；rows 与 SHM quote/tick write_count 完全一致。
  - 下游：console meta=200、candles=200；factor_maker mock 轮 rc=0（fm_errs=3 为旧日志行）；无新错误。
- **W1b（recorder finalize，07:33–07:34 UTC，唯一写动作：仅 recorder 输出元数据）**：
  - `--finalize-date 2026-12-16` rc=0；`_SUCCESS` 写入 `{date:2026-12-16, manifest_sha256:
    afae246683ed45f9a92b4c057a0c8d405c280986d9a58776a4691f741ab62017, total_rows:765065}`，
    与 `manifest.json` bytes sha256/`total_rows`/files=2,621 一致（`SUCCESS_MATCH=True`）；
  - 再次 `--finalize-date` rc=0 幂等（manifest sha 不变）；recorder journal 无 error。**W1b PASS**。
- **`serial_gaps=31` 诊断与定性（只读诊断 + `op-mxpt9g31` 明细）**：
  - 事实：`spider.log` `cycle 超时`（WARN「cycle 超时，跳过本周期」）**278** 次（01:33:05–06:53:06 UTC）；
    `PG 写入失败`=0、`db_failed=`=0；PG ticks 中 serial 不连续 31 行，均为**单个 code 缺 1 个 serial**
    （`serial-prev=2`，时间分散 01:39:55–06:5x UTC）；当日 klines 200 codes 覆盖，`1m` 每 code 235–242、`5m` 49–50、`1d`=200。
  - 机制（读码 + 数字吻合）：正常 cycle 约 2.5s（+1s sleep），`cycle_timeout_ms=4000` 下出现 278 次超时取消；
    M6 顺序为「SHM 发布 → 提交内存 serial/volume/aggregator → await `persist_cycle`（PG 事务）」。
    超时发生在 fetch 阶段（约 247 次）→ 整轮无帧无 PG（无 serial gap）；超时发生在循环内 `persist_cycle` await
    （约 31 次）→ 该在途标的前一刻已发帧并推进 serial，但 PG 事务被取消 → 产生 1 条 tick 缺失 = 1 个 serial gap；
    其余后续标的未处理。SHM write_count 765,065 − PG ticks 765,034 = 31 与此吻合。
  - **定性：非已知源差异、非 PG 写入失败、非数据损坏；是 `cycle_timeout` 取消与 M6 fail-open 顺序共同暴露的已知缺陷**
    （WARN 级，无分项指标；旧代码先 PG 后 commit serial 故不显示 gap，但 4s 超时本身为既有配置）。
    影响：31 条单 code 单 tick 缺失（0.004%）+ 超时轮覆盖缺口；当日吞吐 765k 仍略高于 12-15 旧线 739k，
    klines 覆盖 200 codes、OHLC bad=0。**不触发回滚**（main 判定一致）。
  - **处理：C 轨可按「带已知问题」验收；需开后续修复里程碑**（不在今日切换窗口改配置/代码）：
    ① 超时/部分 cycle 指标化（`cycle_timeout` 计数/取消位置/丢弃行数）与调优（提高 cycle 预算需 D25 热更新+批准，
    或缩短 per-symbol PG 事务耗时）；② 决策超时取消时 serial/SHM 语义（保留 gap 记录 vs 调整顺序）。
    在修复前，验收口径为：serial gap 必须可解释为「单 code 单 serial + cycle 超时日志/无 PG 写入失败」，且不得有值损坏/OHLC 异常。
  - **M8 进展（2026-12-22，PLAN v0.8）**：M8 分两批——Part A（本轮）实现超时可观测（结构化 `cycle 超时` 字段 +
    原子写 `cycle_metrics.json`）、取消语义（新增协作停止 `run_cycle_until(deadline)` 在标的边界停 → 常规 0 gap；
    硬取消兜底语义固化：fetch 0 gap、persist 在途 1 gap 记录 `inflight_symbol` 不补造）与 `s2-close-checklist` 验收口径；
    Part B（第二批）：T2 预算/事务耗时调优（需 ops 诊断 + user 批准，默认 4000/800ms 不变）、T5 recorder 分片评估（可选）。
- **W2（archive_daily 日导/归档，09:50 UTC 自动运行，13:35 UTC 只读重跑 `op-mxq65prk` exit=0）：PASS**
  - `archive.log`：`dump ticks 2026-12-10: 807828 行` 等历史后，出现当日
    `dump ticks 2026-12-16: 765034 行 (parquet 765034)`、`klines:1m 48042 (48042)`、`klines:5m 9867 (9867)`；
    无 archive_daily 残留进程；cron 第 87 行仍为唯一 `50 9 * * 1-5 … archive_daily.py --export-only`，**无 active --clean**。
  - canonical 校验：`INDEX 2026-12-16 ticks/klines:1m/klines:5m entries=200`；
    `LOG 2026-12-16 ticks pg=765034 parquet=765034 manifest_sum=765034`、`klines:1m 48042/48042/48042`、
    `klines:5m 9867/9867/9867`；`VERIFY_DAY_OK 2026-12-16 datasets=3 partitions_ok`（verify_day_rc=0）。
  - `pg_retention --verify-only`：ticks/klines:1m:cn/klines:5m:cn 三日均 `verified`（pg=parquet），
    `summary={verified:3, failed:0, missing_unit:0, other:0, verify_failed:0, empty:0}`，`deleted=0`；
    `pg-retention.timer` active（下次 2026-12-17 10:20 UTC）。
  - 与 PG 当日行数完全一致（ticks 765,034 / 1m 48,042 / 5m 9,867；当日 `ticks` 与 SHM write_count 的 31 差即上述 serial_gaps 已知缺陷）。

### C 轨最终验收结论（2026-12-16）

**通过（带已知缺陷）：Track C（A 股在线内网单源）切换完成。**

- 单 fetcher（stock_a_spider v0.7.0，pid 2265557 / sha `93f9e221…`）唯一外部拉取点；统一帧 → `/dev/shm/trade-cn` SHM
  （quote/tick/bar，epoch=1、dropped=0、selftest ok）→ 同进程单写 PG（200 标的 `ticks`/`quotes`/`klines` 1m/5m/1d 覆盖齐全）
  → M7 五档录制（`cn/book_quote_5l`，当日 765,065 行 / 2,621 parts / 98.4 MB，`_SUCCESS` 校验一致且 finalize 幂等）
  → market_data 每日 canonical 导出 `cn/ticks`/`cn/bars_1m`/`cn/bars_5m`（200 分区校验通过，`pg_retention` verified 0 失败）。
- 收盘 finalize：`finalized=600`（200 标的 × 1m/5m/1d）；日志 0 ERROR/panic/PoolTimedOut；无 8080/新增监听；
  旧 WS push 与内部 retention 已停（`pg_retention` 唯一 7d owner）；下游 console/factor_maker/factor-research 读 PG 正常
  （消费者盘点见 §7，无代码改动）。
- 已知缺陷（不阻断验收、main 判定不回滚）：`cycle_timeout_ms=4000` 当日触发 278 次超时取消 → 约 247 次 fetch 阶段整轮丢失、
  31 次循环内 `persist_cycle` 取消造成 31 个单 code 单 serial gap（PG ticks 765,034 vs SHM 765,065）；无值损坏/OHLC 异常。
  已立后续修复 **M8**（PLAN §M8）；今天不改配置/代码。
- 遗留/收尾：旧 binary/config 备份与回滚窗口保留约 1 周（至 ~2026-12-30 前后按 ops 记录，清理走 OP-S3 + main 批准）；
  次日 `pg_retention` 自动运行复核；M7 recorder `retention_days` 按首日实测保持 30 天（2,621 parts 小文件偏多，可在 M8/后续评估
  flush/分片参数，不在今日改）；`serial_gaps` 验收口径（单 code 单 serial + `cycle 超时` 证据，或 PG 写失败 fail-open）已写入清单。

### 回滚确认

- v3 已知模式回滚（`op-mxor6i94-c55704`）：**通过**（旧 binary `131eed5b` + 旧 cfg `5c50b2f1` 恢复、旧 pid 2248655 起、
  watchdog healthy、SHM 保留；未改动 PG schema/数据；失败发生在非交易时段，无 tick 丢失）。
- v4 前置：清理/归档保留的 `/dev/shm/trade-cn`；旧备份保留；rollback 脚本 `new` 模式待 S1 确认可在需要时使用。

## 6. 交给 ops@infra/M6 的 observe/verify 需求清单（由 main 转达；plan 不代发 ops_request）

> 所有 op 仍走 `ops_request` 本仓 `infra` → main 批准 → `ops_apply`；只读观察不得 `|| true` 吞错；输出落
> `infra/docs/evidence/OPS.jsonl`。任何一步失败不得改 broker/THS/真钱/EC。

### OP-V4（变更，必须；修 v3 readiness + 清理失败现场）

- [ ] `apply_online_track_c_m6_activate.sh`：
  1. `new_start_ok` 等待日志同时出现 `SHM 发布器初始化完成` **与** `spider 管道启动完成`（30–60s 超时；
     超时 `tail -50 spider.log` 再失败触发统一回滚）；后续 grep 保持不变。
  2. 启动前处理保留的 `/dev/shm/trade-cn`：确认旧线（v0.5.0）不引用该目录；归档到
     `/home/jas/data/backups/m6-shm-trade-cn-<TS>/`（保留新目录清单/header/symbols 供复盘）并移除
     `/dev/shm/trade-cn`；若脚本采用显式归档+重建，同样打印归档路径。禁止直接静默删除或与 `/dev/shm/qc-market-*` 混用。
  3. 保留 v3 一切收紧：`8>&-` 锁继承、flock 唯一、锁内身份/哈希/严格 cron gate/无数据与 M82 任务、临时 SHA→原子 mv→盘上 SHA、
     陷阱统一走 `m6_rollback_core`、recorder/SHM 只读检查；旧备份保留（含 v3 的 `20261215T135241Z`）。
  4. 本地全量模拟 `test_m6_safety_sim.sh` 绿（含 Scenario 8）；重新计算并登记脚本 sha。
- [ ] 执行结果（OPS 输出需含，供 S1 验收）：
  - 最终 `ACTIVATION_OK backup_ts=…`；`new_pid`、`new_proc_sha=93f9e221…`、`log` 含全部 5 个启动标记、无 BAD_NEW_LOG；
  - SHM selftest `{"ok":true}` + kinds `{quote,tick,bar}` + symbols=200 + 0700/0600 清单；
  - watchdog 实际健康 `failures=0`；recorder `active/running`、`--status` 合法 JSON、journal 无 error、SHM stat sha 前后一致；
  - `ss -ltnp` 无 8080、无新增 A 股监听；`pgrep -x stock_a_spider` 恰 1；
  - 备份文件 sha256 校验；旧 binary/config 保留路径与 sha。

### OP-S1（只读补充观察；可与 OP-V4 同输出，不够则单独只读 op）

- [ ] `/home/jas/apps/stock_a_spider`：`sha256sum stock_a_spider config.toml python/trade_cn_shm.py scripts/trade_cn_book_recorder.py`；
      `pgrep -af stock_a_spider`；`tail -40 spider.log`（启动标记 + 无 WS/ERROR）+ 确认 `legacy_retention_enabled=false` 警告；
      `/dev/shm/trade-cn` 目录/文件权限、header `epoch/write_count`（非交易 0 可接受，记录）；
      `/home/jas/data/backups/m6-shm-trade-cn-<TS>/` 归档路径。
- [ ] `systemctl --user is-active trade-cn-book-recorder.service` + `journalctl --user -u ... -n 20` +
      `--status` JSON；`/home/jas/data/online/trade_cn/book/` 目录状态（非交易可为空，记录）。
- [ ] 基线（只读，供 S2 对比）：`docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -Atc` 查询
      `ticks`/`quotes`/`klines` 的 `count(*)`/`max(ts)`/`min(ts)`；`ss -ltnp`；`df -h /` 与 `/dev/shm` 大小。

### OP-S2（只读 live 观察，下一 A 股交易时段 2026-12-16 01:30–07:00 UTC）

- [ ] 交易时段开始后（如 01:45 UTC 起）两次采样（间隔 ≥60s）：
  `trade_cn_shm.py --selftest /dev/shm/trade-cn`、`--dump` quote/tick/bar 头部、header `write_count/epoch/dropped`；
  SHM 六/三个文件大小与 mtime；`pgrep -x stock_a_spider` 始终 1；`ss -ltnp` 无 8080/新增监听；
  `spider.log` 近 30 行（cycle 完成 stats: frames_*/shm_errors/db_failed/fallback_symbols；无 ERROR/panic/PoolTimedOut）。
- [ ] PG：`ticks`/`quotes`/`klines` 行数与 `max(ts)` 进入当日、较基线增长；抽样 2–3 个标的**与旧线等价字段**（同一源）及
  `serial` 连续、`klines` 1m active/收盘 finalize；`db_failed`/`shm_errors` 计数。
- [ ] 下游只读：`curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8501/api/v1/meta`；
      factor_maker 盘中轮/日志无 psql/Kline 报错；console 盘中价接口/页面正常（下游代码未改，仅读 PG）。
- [ ] M7 recorder：`systemctl --user active`/journal 无 error；当日 `part-*.parquet` + `manifest.json` + `_cursor.json` 更新；
      `--status` JSON rows/bytes；duckdb `SELECT count(*), min(ts_exchange_ms), max(ts_exchange_ms) FROM read_parquet(...)`
      与 manifest 对照；收盘后 `--finalize-date <当日>` → `_SUCCESS`（manifest sha/rows 一致）、重复 finalize 幂等；
      `stat` SHM 未被 recorder 改写。
- [ ] 收盘后：`archive_daily --export-only` 产出当日 `cn/ticks`/`cn/bars_1m`/`cn/bars_5m` canonical（与 main/market_data 确认口径）；
      次日 `pg_retention` 日志无 verify_failed；`check_freshness` 观察（若覆盖）。
- [ ] 资源/IP：`/dev/shm/trade-cn` 占用、磁盘余量、首日录制 rows/bytes（供 retention 校准）；外部无第二个 A 股连续拉取者
      （ex_monitor v1 例外除外）。

### OP-S3（收尾/清理，S2 通过且 1 周回滚窗口结束后；另批）

- [ ] 清理超过回滚窗口的旧备份（`stock_a_spider.backup-20261215T135241Z` 与 v4 新 backup、`config.toml.backup-*`），
      先确认无回滚需要、main 批准；保留 `/home/jas/data/backups/m6-shm-trade-cn-<TS>/` 复盘目录按 main 指示。
- [ ] 复核 recorder 保留/清理（`--prune` 仅删过期且带 `_SUCCESS` 的日期；默认 30 天，按首日实测调整）；
      确认 8080 无监听、`pg_retention` 唯一清理、无新增端口。
- [ ] 如 S1/S2 任一硬门失败触发回滚：走 lib `m6_rollback_core new`（先批准回滚 op），恢复旧 binary/config、
      停 recorder、保留现场；回滚后向 main/plan 报告并复盘（不改 PG schema）。

## 7. 消费者切换盘点（2026-12-16，plan）

> 依据 `docs/a-online-inventory.md` §4 消费者矩阵 + S2 v2 复核 + 各仓现状（只读文档/线上证据核对）。
> 结论：**下游均读 PG，表结构/字段语义未变 → 无需改代码或切换 SHM**；仅剩每日导出/归档的收盘验收与 1 周回滚窗口。

| 消费者 | 读路径 | 是否需要切换/收口 | 剩余项 | ETA |
|---|---|---|---|---|
| `stock_a_spider` 自身（单写者） | SHM `/dev/shm/trade-cn` + PG `ticks/quotes/klines` | 已切（M6 v4 active，单 pid；旧 WS push/内部 retention 已停） | 收盘 finalize + recorder `_SUCCESS` + archive_daily 验收；旧 binary/config 备份保留至 ~2026-12-23 | 今日 W1/W2（见 `a-online-s2-close-checklist.md`） |
| `console` | PG `klines` A 1m / 最新价（`marketdb.py`，缓存 15–20s） | 否（读 PG 不变） | S2 v2 已确认 `/api/v1/meta` 200；收盘后再核一次读取正常即可 | 今日 W1/W2 |
| `factor_maker` | PG `klines` A 1d 当日/尾差、`check_psql` | 否（读 PG 不变） | S2 v2 无 psql/klines 报错；下一交易日盘中轮确认（代码未改） | 今日 W1 观测；持续 |
| `factor-research` | 手工只读 PG `klines` 1m（`t_screen`/`t_sim`） | 否（读 PG 不变） | 抽一次 1m 查询只读确认 | 今日 W1 |
| `market_data`（`archive_daily` / `pg_retention` / `backup_pg_market`） | PG → canonical Parquet（`cn/ticks`、`cn/bars_1m`、`cn/bars_5m`） | 已恢复（M80，12-15 12:32Z `op-mxoo6vjy`：1 条 active `--export-only` 行、无 `--clean`；12-12..12-15 回填/校验通过；`verify-only` 0 failed） | 今日 09:50 UTC（17:50 CST）首次交易日自动导出（12-16 当日）→ W2 校验行数/分区/sidecar；次日 `pg_retention` 无 `verify_failed`；`quotes` 不建 canonical、`klines(1d)` 不入导（M80 口径）；spider 内部 retention 已停（唯一 7d owner=`pg_retention`） | W2 今日 09:55–10:10 UTC；次日保留验证 |
| `ex_monitor`（MacBook Air） | 直连腾讯 ETF 报价（提交母单时） | **不切换**（v1 例外，执行路径；不改） | 无；如需接入 SHM 另立项 | 不本轨 |
| 未来 SHM 消费者（quant-core / 策略） | Rust `stock_a_spider::shm` / Python `python/trade_cn_shm.py` | 可选，不强切；客户端/契约已交付（M5） | 无阻塞；新消费者按 `docs/a-online-client.md` 接入 | 按需 |
| `market_board` / WS webserver(8080) | 已退役/无进程 | 无（8080 不再监听） | 无 | — |

- 未决/依赖项：无跨仓代码改动；W2 的 `archive_daily` 首次自动导出是今日 C 轨闭环的最后一环；若 W2 失败，按
  `market_data/docs/online-export-retention.md` 处理（fail-closed 保行，不影响在线写入），不改 spider。
