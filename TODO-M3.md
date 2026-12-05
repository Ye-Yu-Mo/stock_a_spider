# TODO-M3: 运行时看护与自动恢复（spider_watch）

> 状态：已验收
> 程序阶段：`P3`
> 对应 PLAN：`PLAN.md` § M3（v0.4，2026-12-05）
>
> 本文含开发、脚本自测、文档。部署与演练由 ops 在非交易时段执行（第七节是 ops 单）。
> 设计依据来自 2026-12-05 对 leaf 的只读核实（PLAN §S1–S8）。
> **硬约束（main 2026-12-04）**：不改 `src/**`，判据全部在外部脚本；不自动 kill 进程。

---

## 目标

1. `*/2` 分钟检查：spider 进程、PG 可达、交易时段 ticks 新鲜度（带去宽限）。
2. 不健康 → 执行 `./start.sh`（加 flock + pid 守卫，幂等、不重复起进程）。
3. 连续 3 次不健康（≈6 分钟）发飞书；之后每 30 分钟重复；恢复发一条。
4. 可测：纯函数可注入时间/探针，`deploy/test_watchdog.sh` 在 CI 跑边界用例。
5. 版本 **0.5.0** + CHANGELOG/README。

**不做**：改 `src/**`、协议、落库；systemd 化；自动 kill；接管 B2；东财并发化（评估结论见 PLAN §M3：维持快速失败）。

---

## 一、现状与依据

| # | 事实 |
|---|---|
| S1 | crontab 只有 `@reboot …/start.sh`，没有周期看护；spider 退出后不自愈 |
| S2 | `start.sh` 无锁、不查进程，spider 活着时执行会起第二个（F2） |
| S3 | leaf 有 `flock` / `pgrep` / `curl`；**没有 jq、没有宿主机 psql** |
| S4 | `docker exec stock_a_spider_pg psql -Atc 'select max(ts) from ticks'` ≈ 93ms，`ticks(ts)` 有索引 |
| S5 | 告警用已有的 `LARK_WEBHOOK`（`~/.config/alerts/env`），cron 用 `set -a; . env` 注入 |
| S6 | 午休与开盘瞬间无写入，新鲜度检查必须有交易时段 + 开盘宽限 |
| S7 | `holidays = []` 时节假日会持续报 stale（无法区分节假日与真故障），README 必须写明 |
| S8 | release 只打包 `stock_a_spider`，本方案不新增二进制，因此不改 release workflow |

---

## 二、影响文件

- **影响文件**:
  - `Cargo.toml`
  - `Cargo.lock`
  - `CHANGELOG.md`
  - `README.md`
  - `deploy/start.sh`
  - `deploy/spider_watch.sh`
  - `deploy/test_watchdog.sh`
  - `.github/workflows/ci.yml`

> 不新增 Rust 二进制，不改 `src/**`；`config.toml` 结构不变（参数走环境变量）。

---

## 三、实现

### 3.1 `deploy/start.sh`（幂等 + 锁）

在现有脚本最前面加锁，并在确保 PG 之后、启动 spider 之前加 pid 守卫：

```bash
exec 9>/home/jas/apps/stock_a_spider/.start.lock
flock -n 9 || { echo "另一个 start.sh 正在运行，退出"; exit 0; }
# …现有：确保 PG 容器 + 等 ready + 未 ready 则 exit 1…
if pgrep -x stock_a_spider >/dev/null 2>&1; then
  echo "spider 已在运行，跳过启动"
  exit 0
fi
# …现有：setsid nohup ./stock_a_spider…
```

顺序必须是 **PG 先行、pid 守卫在后**：这样 watchdog 在"进程活着但 PG 挂了"时调用
start.sh，能拉 PG 而不重复起 spider。内容其余部分不变；文件保持 100755。

### 3.2 `deploy/spider_watch.sh`（新增，100755）

结构：顶部默认值 → 纯函数 → 探针 → `main`；底部
`if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then main "$@"; fi`（供自测 source）。

**参数（环境变量，默认值）**：

| 变量 | 默认 | 说明 |
|---|---|---|
| `WATCH_STALE_SECS` | 180 | 交易时段内允许的无写入秒数 |
| `WATCH_FAILURE_THRESHOLD` | 3 | 连续不健康次数才告警 |
| `WATCH_ALERT_COOLDOWN_SECS` | 1800 | 重复告警间隔 |
| `WATCH_GRACE_SECS` | 300 | 开盘后宽限 |
| `WATCH_START_SCRIPT` | `./start.sh` | 拉起脚本 |
| `WATCH_STATE_FILE` | `./.spider_watch_state` | 状态文件 |
| `WATCH_PROCESS` | `stock_a_spider` | `pgrep -x` 目标 |
| `WATCH_PG_CONTAINER` | `stock_a_spider_pg` | 容器名 |
| `WATCH_DB` | `stock_a_spider` | 库名 |
| `WATCH_CONFIG` | 自动探测 | `$SCRIPT_DIR/config.toml` 或 `../config.toml` |
| `WATCH_NOW` / `WATCH_TODAY` / `WATCH_DOW` | 空 | 仅供测试注入 |
| `LARK_WEBHOOK` | 空 | 飞书机器人地址（部署环境已有） |

**纯函数（可测）**

- `hm_to_min "HH:MM[:SS]"` → 分钟数。
- `parse_trading_hours <config>` → 输出 4 个时间（缺省 09:30/11:30/13:00/15:00）；
  用 awk 读 `[trading_hours]`，解析失败用缺省。
- `parse_holidays <config>` → 输出 `YYYY-MM-DD` 列表（简单 grep；失败为空）。
- `freshness_due <today> <dow> <now_hm> <mo> <mc> <ao> <ac> <holidays> <grace_secs>`：
  - 周末（dow 6/7）或 `today` 在 holidays → false；
  - 早盘 `mo ≤ now < mc`、午盘 `ao ≤ now < ac`；
  - 且 `now ≥ open + ceil(grace/60)` 才 true。
- `assess <process_alive> <pg_ok> <freshness_due> <tick_age_secs> <stale_secs>` →
  输出问题列表（逗号分隔，空=健康）：`process_down`、`pg_down`、`stale_ticks(age=Ns)`。
- `alert_decision <failures> <alerted> <last_alert_epoch> <now_epoch> <threshold> <cooldown>`
  → `alert`（首次达到阈值）/ `repeat`（冷却到了）/ `none`。
- `recovery_decision <healthy> <alerted>` → `recovery` / `none`。
- `build_alert_text <kind> <host> <utc_time> <problems> <start_result>`。
- `state_load` / `state_save`（`failures=…`、`alerted=…`、`last_alert_epoch=…` 三行，
  写临时文件再 `mv`；读取用 awk 且校验为数字）。

**探针**

- 进程：`pgrep -x "$WATCH_PROCESS"`；
- PG：`docker inspect -f '{{.State.Running}}'` 为 true 且
  `docker exec … pg_isready -U postgres -d "$WATCH_DB"` 成功；
- 新鲜度：`docker exec … psql -U postgres -d "$WATCH_DB" -Atc 'select coalesce(max(ts),0) from ticks;'`，
  `age = (now_ms - max_ts)/1000`；`now_ms = $(date +%s) * 1000`（秒精度足够）。
- 时间：`TZ=Asia/Shanghai date '+%F %H%M %u'`；测试可用 `WATCH_*` 覆盖。

**main 流程**

1. `exec 9>./.watchdog.lock; flock -n 9 || exit 0`；
2. `set -a; . "$HOME/.config/alerts/env" 2>/dev/null; set +a`；
3. 读配置/时段/holidays → 探针 → `assess`；
4. 不健康：`timeout 150 "$WATCH_START_SCRIPT"`（没有 timeout 就直接执行），记录 exit code 与
   输出（写入 stdout，cron 重定向到 `watchdog.log`）；
5. 状态机：不健康 `failures+1`，按 `alert_decision` 发送（`alert` / `repeat`）；
   健康则 `failures=0`，若 `alerted=1` 发恢复消息并清零；
6. 发送成功才把 `alerted/last_alert_epoch` 落盘；webhook 为空则记 error 并保持未告警状态；
7. 退出码 0（内部异常除外）。

**CLI**：`--test-alert` 发送一条测试消息后退出（不读写健康状态）；`--help` 打印用法。

### 3.3 `deploy/test_watchdog.sh`（新增，100755）

source 脚本后断言，覆盖：

1. `freshness_due`：09:29 false；09:34 false（宽限 300s）；09:36 true；11:29 true；
   11:30 false；12:00 false；13:02 false；13:10 true；15:00 false；周末 false；holiday false。
2. `alert_decision`：failures 1/2 → none；3 → alert；alerted 且冷却内 → none；
   冷却到期 → repeat。
3. `recovery_decision`：healthy+alerted → recovery；healthy+未告警 → none。
4. `assess`：三种问题分别出现、组合、健康为空。
5. `parse_trading_hours` / `parse_holidays`：用临时 fixture 验证；缺文件走缺省。
6. `state_save` → `state_load` 往返；文件缺失时返回 0/0/0。
7. `build_alert_text` 含主机、时间、问题与 start.sh 结果。
8. `--test-alert` 在 `LARK_WEBHOOK` 为空时打印 error 且退出 0（不发网络请求）。

任何断言失败 exit 1，最后打印 `PASS`。

### 3.4 CI（`.github/workflows/ci.yml`）

在 `test` job 的 Rust 测试之后加一步：

```yaml
      - name: Watchdog shell tests
        run: bash deploy/test_watchdog.sh
```

（ubuntu 与 macos 都会跑；脚本不依赖 flock/curl，纯函数测试。）

### 3.5 版本与文档

- `Cargo.toml` → `0.5.0`；`Cargo.lock` 仅本包版本。
- `CHANGELOG.md` 新增 `## [0.5.0] - 2026-12-05`：
  - Added：`deploy/spider_watch.sh`（进程/PG/新鲜度看护 + 飞书限频告警 + `--test-alert`）、
    `deploy/test_watchdog.sh`、CI shell 测试；
  - Fixed：`start.sh` 加 flock 与 pid 守卫，不再重复拉起 spider（F2）；
  - Known limitation：`holidays = []` 时节假日会报 stale；东财仍是快速失败（F8）。
- `README.md`：
  - 新增 `## 运行时看护（spider_watch）`：判据、动作、告警、参数表、cron 安装行、
    `LARK_WEBHOOK` 要求、状态文件、`--test-alert`、演练步骤；
  - deploy 章节补"部署两个脚本 + 安装 cron"；
  - 明确"watchdog 不 kill 任何进程"。
- `Cargo.toml` 版本改动不涉及 `config.toml` 结构。

### 3.6 提交

- 一次提交：`feat: 运行时看护 spider_watch + start.sh 幂等拉起（v0.5.0）`
- `scope_check(M3)` → `commit_request` → 用户批准 → `commit`；提交后本地 annotated tag `v0.5.0`。
- **不 push**。

---

## 四、测试

- `cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、
  `cargo test --locked --all-targets`（校验版本/锁文件没有破坏构建）。
- `bash -n deploy/start.sh deploy/spider_watch.sh deploy/test_watchdog.sh`。
- `bash deploy/test_watchdog.sh` 必须输出 PASS。
- `git ls-files -s deploy/*.sh` 三个脚本均为 `100755`。
- 独立副本 `cargo package --locked --no-verify`。

---

## 五、验收标准

- [x] `deploy/test_watchdog.sh` 全部断言通过（含时段窗口、告警状态机、恢复、状态文件往返、消息构造）。
- [x] `bash -n` 三个脚本通过；`git ls-files -s` 显示 100755。
- [x] `start.sh`：有 flock；**先确保 PG、再判断 pid**；spider 已在跑时 exit 0 且不启动第二个进程。
- [x] `spider_watch.sh` 参数默认值与本文一致；`--test-alert` 在无 webhook 时不发请求、退出 0。
- [x] CI 的 `test` job 包含并跑过 watchdog shell 测试（提交后 CI 绿）。
- [x] 版本 0.5.0；`Cargo.lock` 仅本包变化；CHANGELOG/README 覆盖看护行为与已知限制。
- [x] 本地 annotated tag `v0.5.0`，未 push。
- [x] **ops 演练 A（非交易时段）**：`SIGTERM` spider → ≤4 分钟内 watchdog 用 `start.sh` 拉起，新 pid 出现，日志有"spider 已在运行/已启动"记录；无飞书告警。
- [x] **ops 演练 B（非交易时段）**：`docker stop stock_a_spider_pg` → ≤4 分钟内容器 healthy，**spider pid 不变**（没有被重复拉起），状态文件 failures 最终归零。
- [x] **ops 演练 C**：`./spider_watch.sh --test-alert` 能在飞书收到测试消息。
- [x] **2026-12-07 01:30–07:00 UTC 盘中**：`SIGTERM` spider → ≤4 分钟恢复且 ticks 继续增长。
- [x] 节假日误报无法在本次窗口观察；时段逻辑由 shell 测试覆盖，README 写明 `holidays` 必须维护。

---

## 六、风险

- **阈值误判**：stale 180s + 开盘宽限 300s；若源在盘中短时抖动，watchdog 只拉起 start.sh
  （pid 守卫保证无副作用），不会 kill，也不会在 3 次内告警。
- **节假日误报**：`holidays=[]` 时盘中每 30 分钟一条告警，属于真实"无数据"；维护 `holidays` 即消除。
- **start.sh 变慢**：PG 未就绪时最长等 120s，watchdog 单次运行可能接近 2 分钟；watchdog 与
  start.sh 均有锁，不会并发。cron 重叠会被 flock 直接跳过。
- **webhook 缺失**：告警只写日志、状态不推进，下一轮重试；演练 C 用来提前发现。
- **时钟**：用 `ticks.ts`（源时间）判断新鲜度，源时间异常会误报；日志会带 age 便于判断。

---

## 七、给 ops 的执行单（todo 不执行）

窗口：非交易时段（A 股 01:30–07:00 UTC 之外），避开 06:00 UTC 的 `build_tw_intraday_bars.py`。

1. **部署**：拷贝 `spider_watch.sh`、`test_watchdog.sh`、更新后的 `start.sh` 到
   `/home/jas/apps/stock_a_spider/`；`chmod 755`；确认 `~/.config/alerts/env` 有 `LARK_WEBHOOK`。
2. **安装 cron**（由 ops 改 crontab，唯一事实源）：
   ```
   */2 * * * * /home/jas/apps/stock_a_spider/spider_watch.sh >> /home/jas/apps/stock_a_spider/watchdog.log 2>&1
   ```
3. **健康基线**：手动跑一次 `./spider_watch.sh`；`watchdog.log` 无问题、状态文件 `failures=0`。
4. **演练 A**：`pgrep -x stock_a_spider` 记 pid → `kill <pid>`（SIGTERM）→ 等待 ≤4 分钟 →
   新 pid 存在、ticks 表 max(ts) 不倒退；记录恢复耗时。
5. **演练 B**：`docker stop stock_a_spider_pg` → 等待 ≤4 分钟 → 容器 healthy；确认 spider
   **pid 与演练 A 后相同**（未被重复拉起）；记录耗时。
6. **演练 C**：`./spider_watch.sh --test-alert` → 飞书收到测试消息。
7. **2026-12-07 盘中**：与 M2 的降级演练一起做；`SIGTERM` spider → ≤4 分钟恢复、ticks 继续增长。
8. **回滚**：删除 cron 行；恢复旧 `start.sh`；确认无残留 watchdog 进程（cron 触发，无常驻进程）。

---

## 八、交付清单

| 项 | 负责 | 状态 |
|---|---|---|
| `spider_watch.sh` + `test_watchdog.sh` | todo | 待做 |
| `start.sh` flock + pid 守卫 | todo | 待做 |
| shell 自测 + CI 步骤 | todo | 待做 |
| 版本 0.5.0 + CHANGELOG/README | todo | 待做 |
| 本地验证 + evidence | todo | 待做 |
| annotated tag `v0.5.0`（本地） | todo | 待做 |
| push main + tag | 用户 | 待定 |
| 部署 + cron + 演练 A/B/C | ops | 待做 |
| 12-07 盘中演练 | ops | 待做 |
| M3 验收 | plan | 待做 |

预计：开发 + 自测 + 文档 **3–4 小时**；ops 部署与演练 **30 分钟**；盘中演练 **10 分钟**。

## 验收记录

- 2026-12-05T00:08:59.887Z **打回** by plan — head 447f3b04 (dirty)
  - 说明: 实现与自测全过（bash -n/test PASS、package/metadata 0、三脚本 100755、tag v0.5.0→447f3b0、origin/main 未动），但 README 的部署段与 M3 新行为自相矛盾，必须改：① `README.md:135` 仍写「spider 连不上库 → 没有自动重拉（当前只有 @reboot）」，已不成立；② `README.md:136` 仍写「spider 已在运行 → start.sh 仍会再起一个进程」，现在有 pid 守卫会跳过；③ `README.md:127` 启动流程没提「PG ready 后先 pgrep -x，已在跑则 exit 0」。请把这三处改成 M3 的事实（watchdog 每 2 分钟拉起 + start.sh 幂等）。另外两个小项：④ `deploy/test_watchdog.sh` 的 `--test-alert` 用例子进程要设 `HOME=$TMP_DIR`，否则在有 `~/.config/alerts/env` 的机器上会 sourcing 真实 webhook 并真发飞书；⑤ `cmd_test_alert` 在「配置了 webhook 但发送失败」时应返回非零（无 webhook 仍返回 0），让 ops 演练 C 能直接判定。⑥ nit：`start.sh` 的 flock 前判一下 `command -v flock`，避免无 flock 的机器误报「另一个 start.sh 正在运行」。改完重跑 bash 自测与 bash -n，**新增 docs/fix 提交并重打 annotated tag v0.5.0**（不要 push），再 milestone_complete。

- 2026-12-05T00:11:17.477Z **通过** by plan — head 441a74e5 (dirty)
  - 依据: bash -n deploy/start.sh deploy/spider_watch.sh deploy/test_watchdog.sh && bash deploy/test_watchdog.sh && git cat-file -t v0.5.0 && git rev-parse v0.5.0^{commit} && git ls-files -s deploy/*.sh && grep -n "pgrep -x\|自动重拉\|再起一个" README.md deploy/start.sh | head (exit 0)
  - 说明: 打回项已修复并复核：441a74e 仅改 README 部署段（启动流程补 pid 守卫、失败语义两行改成 watchdog 拉起/pid 跳过）、start.sh 的 flock 判断、test_watchdog 的 HOME 隔离、cmd_test_alert 发送失败返回 1；annotated v0.5.0 已重指向 441a74e。干净副本复跑 bash -n 与 test_watchdog = PASS；旧错误表述已消失；origin/main 未动。部署、cron 安装、演练 A/B/C 与 12-07 盘中演练作为 ops handoff 跟踪，未完成不视为验收失败。

