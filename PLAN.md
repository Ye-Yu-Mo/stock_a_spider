# PLAN: stock_a_spider — A 股实时行情抓取

> 状态：**v0.2，2026-12-04**，`plan@stock_a_spider` 起草；v0.2 按 main 的四个决定更新。
> 版本：v0.2
> 程序阶段：`P3`
> 事实来源：2026-12-04 UTC 对 leaf `/home/jas/apps/stock_a_spider` 的只读核对、本地
> `git` 分支/diff 检查、`git archive` 到临时目录后的 standalone 构建检查。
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

---

## 4. 里程碑

| 里程碑 | 名称 | 解决什么 |
|---|---|---|
| M1 | v0.4.1 合入 main 与部署资产收口 | 自启修复进 main、版本/CHANGELOG/锁文件/执行位/部署文档一致 |
| M2 | B14：轮超时、三源切换与节假日覆盖（后续） | 主源挂起时轮不到备源；节假日重启覆盖日线 |
| M3 | 运行时看护与自动恢复（2026-12-04 立项，排在 M2 之后） | F4：spider 退出/PG 重启后无人拉起 |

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

### M2 — B14：轮超时、三源切换与节假日覆盖（后续，不在本轮）

#### 目标

1. **单轮 2 秒超时小于各源 5 秒 HTTP 超时**：主源挂起（不是报错）时整轮被取消，
   `FallbackChain` 拿不到 `SourceError`，轮不到备源（`src/main.rs:71-94`、
   `src/scheduler.rs:98-103`）。改为"轮超时 > 单源超时"，或让每源自己的超时代替轮超时。
2. **节假日空列表**：`holidays = []` 时节假日重启会用 0 量 bar 覆盖已收盘日线
   （`src/kline.rs:162-188`）。至少要"非交易时段不 finalize/不覆盖已有日线"。
3. **没有告警通道**：主备全挂时只有日志。是否需要外发（lark_alert）在 M2 规划时与 main 定。

详细 TODO 在 M1 完成后单独写 `TODO-M2.md`。

---

### M3 — 运行时看护与自动恢复（2026-12-04 由 main 立项，排在 M2 之后）

#### 目标

关掉 F4：spider 只靠 `@reboot` 拉起，PG 中途重启或 spider 退出后**不会自愈**。

#### 范围（main 已确认）

1. `*/2` 分钟健康检查，三个判据：
   - 进程存活（`pgrep` / pid 文件）；
   - PG 可达（`pg_isready` 或只读 `select 1`）；
   - **当日 ticks 新鲜度**（交易时段内 `max(updated_at)` 落后超过阈值即不健康）。
2. 不健康时执行 `deploy/start.sh`；`start.sh` 必须加**锁**（`flock` 或 pid 文件），防并发拉起。
3. 连续 N 次失败发飞书告警，恢复后发一条恢复通知（复用 `lark_alert` 或 webhook）。
4. **不做**"自动 kill 旧进程"：先只观测 + 拉起；是否强杀留给后续判断。

#### 不在 M3

- 不改 `src/**`（判据全部在外部脚本/编排层）；
- 不做 systemd 化（cron + 脚本足够，且与现有 `@reboot` 一致）；
- 不接管 B2（freshness 已转 `market_data`/`infra`）。

详细 TODO 在 M2 完成后写 `TODO-M3.md`。

---

## 5. 顺序与依赖

1. **M1** 必须先行：它决定 main 上是否有正确部署资产；M2 的改动也需要一条可信的
   部署/回滚路径。
2. M1 的代码/文档合并在 `main` 上完成后，由用户 push；CI 变绿后再做 ops 部署。
3. ops 部署与停容器演练在**非交易时段**（A 股盘中 01:30–07:00 UTC 之外）。
4. ticks 恢复核验在**下一个交易时段**（2026-12-07 01:30 UTC 开盘后）。
5. M2 之后接 M3（2026-12-04 决定）；每个里程碑开始前由 main 切 `active_repo` 并释放串行锁。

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

---

## 7. 变更记录

| 版本 | 日期 | 变更 |
|---|---|---|
| v0.1 | 2026-12-04 | 首版：M1（v0.4.1 合 main + 部署资产收口）、M2（B14）；补齐只读核实与 F1–F7 |
| v0.2 | 2026-12-04 | 按 main 决定更新：M1 加本地 annotated tag 与 README "无 --version" 注记；F4 立项 M3；B2 转出；演练只 `docker stop` |
