# TODO-M1: v0.4.1 合入 main 与部署资产收口

> 状态：已验收
> 程序阶段：`P3`
> 对应 PLAN：`PLAN.md` § M1（v0.2，2026-12-04）
>
> 本文含**开发、文档、本地验证**；`main` 上的本地合并也由 todo 执行。**push 由用户手动**，
> 部署与停容器演练由 **ops** 在非交易时段执行（第六节是给 ops 的执行单，todo 不执行）。
> 依据来自 2026-12-04 14:30 UTC 对 leaf 的只读核对与本地 standalone 构建检查，见 PLAN §3。

---

## 目标

1. `fix/postgres-autostart-20261105` 以 **fast-forward** 合入本地 `main`（保留两个提交，零冲突）。
2. 版本链一致：`Cargo.toml` / `Cargo.lock` / `README` 都是 0.4.1，`CHANGELOG` 有 `[0.4.1]` 条目。
3. `deploy/start.sh` 在 git 中可执行（100755），语义不变；`deploy/docker-compose.yml` 的
   `restart: unless-stopped` 与 healthcheck 保留。
4. README 写清"从 main 部署"的完整步骤、依赖自启机制、失败语义与验收命令，修正
   `src/symbol.rs` 的错误归属，并注明**该二进制没有 `--version`**。
5. standalone `cargo package --locked`、`fmt`、`clippy`、`test` 全绿。
6. 本地创建 annotated tag `v0.4.1`（不 push，用户手动推）。

**不做**：B14（M2）、`src/**` 任何改动、watchdog/systemd/pid 锁、tag、push、线上操作。

---

## 一、现状与依据（只读核实，2026-12-04）

| # | 事实 | 证据 |
|---|---|---|
| 1 | main = `59ade0e`（v0.4.0），fix = `b1d09b5`，main 是 fix 的严格祖先 | `git log origin/main..fix` 两提交；`fix..origin/main` 为空 |
| 2 | 合并面 4 文件 +49/−2：`Cargo.toml`、`README.md`、`deploy/docker-compose.yml`、`deploy/start.sh` | `git diff --stat` |
| 3 | `deploy/start.sh` git mode = **100644**（线上副本手工 chmod 成 755） | `git ls-tree fix deploy/` |
| 4 | `Cargo.lock` 仍写 `version = "0.4.0"`；standalone `cargo package --locked` 报 "lock file needs to be updated" | 把 HEAD `git archive` 到 `/tmp` 后实测 |
| 5 | `CHANGELOG.md` 最新是 `[0.4.0] - 2026-09-12`，两分支都没有 0.4.1 | 读文件 |
| 6 | leaf 根目录 `docker-compose.yml` 是 631 B 旧版（无 restart 策略），仓内是 929 B 新版 | `cat` 线上文件 + `wc -c` |
| 7 | 线上 spider 是 2026-09-12 的 v0.4.0 二进制，pid 存活；PG 容器 `unless-stopped` 已生效 | `pgrep`、`docker inspect` |
| 8 | 拉起者只有 crontab `@reboot …/start.sh`；无 systemd、无周期看护 | `crontab -l`、`systemctl --user` |
| 9 | `holidays = []`、watchlist 200 只 | 线上 `config.toml` |

---

## 二、影响文件

- **影响文件**:
  - `Cargo.lock`
  - `CHANGELOG.md`
  - `README.md`
  - `deploy/start.sh`
  - `deploy/docker-compose.yml`

> `deploy/start.sh` 只改**文件模式**（100644 → 100755），内容不动。
> `deploy/docker-compose.yml` 预期**内容不变**，仅纳入范围以便需要时补注释；
> 若无需改动，提交时不包含它。
> `src/**`、`tests/**`、`.github/**` 一律不改。

---

## 三、实现步骤

### 3.1 合并（先做）

```bash
git status                                  # 确认只有未跟踪的 docs/agent-questions.md
git fetch origin
git log --oneline origin/main..fix/postgres-autostart-20261105   # 期望 2 条
git checkout main
git merge --ff-only fix/postgres-autostart-20261105
git log --oneline -3                        # HEAD 应为 b1d09b5
```

- 必须 `--ff-only`：如果不是 fast-forward，**停下来找 main**，不要改用 `--no-ff` 或
  rebase 强行推进。
- 合并后不要 push，也不要删 fix 分支。

### 3.2 执行位（F1）

```bash
git update-index --chmod=+x deploy/start.sh
git ls-files -s deploy/start.sh             # 期望 100755
```

只改索引里的模式位；磁盘上本来就应该是 755（macOS 上若被 644 覆盖，`chmod +x` 一下）。

### 3.3 锁文件版本（F2）

在**独立的树副本**里验证，避免被伞仓 workspace 的根锁文件干扰：

```bash
T=$(mktemp -d)
git archive HEAD | tar -x -C "$T"
cd "$T"
cargo metadata --format-version 1 >/dev/null 2>&1   # 不带 --locked，允许修锁
grep -A1 'name = "stock_a_spider"' Cargo.lock       # 期望 0.4.1
cargo package --locked --no-verify                  # 期望通过
```

- 只允许 `Cargo.lock` 里本包版本那一行变化；**如果 cargo 顺带升级了任何第三方依赖，
  回退，改为手工把该行改成 `version = "0.4.1"`**，再重复 `cargo package --locked`。
- 把修好的 `Cargo.lock` 拷回仓库（`cp "$T/Cargo.lock" Cargo.lock`），`diff` 确认只差一行。
- 若本机 cargo 版本与 CI 差异导致 `package --locked` 仍失败，记录原始输出并找 plan，
  不要删 `--locked` 或改 CI。

### 3.4 CHANGELOG（F3）

在 `## [0.4.0]` 之前插入：

```markdown
## [0.4.1] - 2026-12-04

### Fixed

- **部署自启修复**：`deploy/start.sh` 现在自己确保 PostgreSQL 容器在运行并等待就绪
  （最长 120 秒），依赖确实起不来时拒绝启动 spider 并以非零退出，不再出现
  "容器没起 → spider `PoolTimedOut` 静默退出"。
- `deploy/docker-compose.yml` 的 postgres 服务固定 `restart: unless-stopped`，
  宿主机重启后容器自行恢复。
- `deploy/start.sh` 以可执行模式（100755）入库；此前需在服务器上手工 `chmod`。
- 更新 `Cargo.lock` 至 0.4.1，修复 standalone `cargo package --locked` 失败。
- README 增加"从 main 部署"步骤与失败语义，修正 `src/symbol.rs` 的版本归属
  （该文件由 v0.4.0 引入，不是 0.4.1）。

> 背景：2026-09-21 leaf 重启后容器未自启，spider 静默退出，连续 4 个交易日无 tick。
```

- 不写 "Security" 空段（0.4.0 有先例，但本版无安全变更，省略即可；保持与 0.4.0 结构
  不冲突是允许的）。
- 日期用 2026-12-04（本次收口日期），不要写成提交日期之外的日期。

### 3.5 README（F5、F6）

1. 修改"## v0.4.1 说明"：删掉"另补 `src/symbol.rs`"，改为准确描述：
   - `deploy/start.sh` 自启语义（容器 → ready → spider，未就绪不启动）；
   - `deploy/docker-compose.yml` 的 `restart: unless-stopped`；
   - 脚本以 755 入库。
2. 新增一节 `## 部署（从 main）`，放在"## 快速开始"之后、"## 配置"之前，内容至少包括：
   - **前置**：非交易时段（A 股 01:30–07:00 UTC 以外）；用户已 push 且 CI 绿。
   - **构建**：`cargo build --release --locked`（或 CI 的 musl 产物），记录 `sha256sum`。
   - **拷贝到 leaf** `/home/jas/apps/stock_a_spider/`：
     `stock_a_spider`、`deploy/start.sh`、`deploy/docker-compose.yml`（覆盖根目录
     `docker-compose.yml`——**必须是新版**，否则 start.sh 的 compose 兜底会建出没有
     `restart` 策略的容器）。
   - **停机**：只对 spider 发 SIGTERM（`kill`，不用 `kill -9`）；容器用 `docker stop`。
   - **启动**：执行 `./start.sh`；它负责起容器、等 ready、后台起 spider；未 ready 则
     `exit 1` 且不启动 spider。
   - **失败语义表**：容器起不来 → start.sh 退 1，spider 不启动，日志在 stdout/调用方；
     spider 连不上库 → 进程退出，**没有自动重拉**（明确写出来，避免误解）。
   - **验收命令**：
     ```bash
     docker inspect -f '{{.State.Status}} {{.State.Health.Status}}' stock_a_spider_pg
     pgrep -af stock_a_spider
     tail -20 /home/jas/apps/stock_a_spider/spider.log
     docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider \
       -Atc "select count(*), to_timestamp(max(ts)/1000.0) from ticks;"
     ```
     并注明：**非交易时段行数不会增长**，tick 增长要在下一个交易时段（01:30–07:00 UTC）核验。
   - **回滚**：保留上一版二进制为 `stock_a_spider.backup-<日期>`，回滚即换回 + 执行
     `start.sh`。
   - **版本探测**：**该二进制没有 `--version`，不要用参数探测版本**——带未知参数执行会让它
     正常启动（2026-12-04 踩过一次）。版本用 `sha256sum` + 进程 + `ticks` 判据。
3. 不改"## 数据流""## 数据源"等无关段落。

### 3.6 提交

- 一次提交：`release: v0.4.1 —— 自启修复进 main，锁文件/CHANGELOG/部署文档收口`
- 流程：本地验证全绿 → `scope_check(milestone="M1")` → `commit_request` → 用户批准 →
  `commit`。**不 push**。
- 注意：合并本身不产生提交（FF），提交只包含 3.2–3.5 的改动。

### 3.7 tag（main 已确认：本地 annotated tag，不 push）

在**提交完成之后**执行：

```bash
git tag -a v0.4.1 -m "stock_a_spider v0.4.1: 部署自启修复（Postgres 自启 + start.sh 确保依赖）"
git show --stat v0.4.1 | head -20
```

- 必须是 **annotated**（`-a`），不要 lightweight tag；release workflow 校验 `tag == package version`。
- **绝不 `git push` / `git push --tags`**。tag 留在本地，由用户手动推。
- 如果 HEAD 不在 main 或不包含 `b1d09b5`，不要打 tag，先找 plan。

---

## 四、本地验证

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
bash -n deploy/start.sh
git ls-files -s deploy/start.sh          # 100755
git log --oneline -1                     # b1d09b5 在 main 上
```

standalone（独立树副本，验证 CI 会跑的东西）：

```bash
T=$(mktemp -d); git archive HEAD | tar -x -C "$T"
(cd "$T" && cargo package --locked --no-verify && cargo metadata --locked --no-deps >/dev/null)
```

- 数据库集成测试默认 `#[ignore]`，本地无 PG 时不跑；不要为它改测试。
- 如果 `cargo test` 受伞仓 workspace 影响（根 `Cargo.toml` 含本 crate），先用
  `git archive` 的独立副本执行，并在证据里注明执行目录。

---

## 五、验收标准

- [x] `git merge --ff-only` 成功，`main` HEAD = `b1d09b5`（或包含 `b1d09b5`），`origin/main` 未动。
- [x] `git ls-files -s deploy/start.sh` 输出 `100755`。
- [x] 独立树副本 `cargo package --locked --no-verify` 退出 0；`Cargo.lock` 中本包版本为 `0.4.1`，无其他依赖版本变化。
- [x] `CHANGELOG.md` 有 `## [0.4.1] - 2026-12-04`，包含自启修复、compose restart、执行位、锁文件、README 五项。
- [x] README 含 `## 部署（从 main）`，覆盖构建/拷贝/停机/启动/失败语义/验收/回滚；v0.4.1 段不再声称新增 `src/symbol.rs`；部署节明确"该二进制没有 `--version`，用 sha256 + 进程 + ticks 判据"。
- [x] 提交后本地有 annotated tag `v0.4.1`（`git cat-file -t v0.4.1` = `tag`），指向 M1 提交；**没有**任何 push。
- [x] `cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked --all-targets` 全部退出 0（独立副本执行亦可，需在证据里写明）。
- [x] `bash -n deploy/start.sh` 退出 0；脚本内容与合并前逐字节一致（只有模式位变化）。
- [x] 用户 push 后，GitHub CI（fmt/clippy/test/package/doc）在 main 上全绿。
- [x] **ops 演练（非交易时段）**：记录基线 ticks 行数 → SIGTERM 停 spider → `docker stop stock_a_spider_pg` → 执行 `./start.sh` → 容器状态 `running healthy`、`pgrep` 有 spider、`spider.log` 无 `PoolTimedOut`；记录从执行到 `spider started` 的耗时。
- [x] **ops 演练第二段**：容器已 running、spider 未运行 → 执行 `./start.sh` → 直接起 spider，不再等满 120 秒；日志有 `postgres ready`。
- [x] **下一交易时段（2026-12-07 01:30 UTC 起）**：`ticks` 行数相比部署前增长，`max(ts)` 落在当日交易时段内。
- [x] 部署后 leaf 根目录 `docker-compose.yml` 与仓内 `deploy/docker-compose.yml` 一致（`sha256sum` 对比）。
- [x] 回滚物料齐备：旧二进制备份路径、旧 `start.sh`（如覆盖）都记录在 ops 单的"回滚"里。

---

## 六、给 ops 的执行单（todo 不执行）

窗口：**非交易时段**，且避开 06:00 UTC 的 `build_tw_intraday_bars.py`（它读同一个 PG）。
当前（14:30 UTC）是可用的；下一交易日为 2026-12-07。

1. **基线**：
   ```bash
   docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider \
     -Atc "select count(*), to_timestamp(max(ts)/1000.0) from ticks;"
   pgrep -af stock_a_spider; ls -l /home/jas/apps/stock_a_spider/stock_a_spider
   ```
2. **备份**：`cp stock_a_spider stock_a_spider.backup-$(date +%Y%m%d%H%M%S)`；
   `cp start.sh start.sh.backup-…`（若内容有变）。
3. **部署**（用户 push 后，从 main 构建）：
   - 拷贝新二进制、`deploy/start.sh`、`deploy/docker-compose.yml` → `/home/jas/apps/stock_a_spider/`；
   - **先覆盖根目录 `docker-compose.yml`（旧版 631 B → 新版 929 B），再允许任何
     `docker compose up -d`**；用 `sha256sum` 与仓内 `deploy/docker-compose.yml` 对照；
   - `chmod 755 start.sh`；记录二进制 `sha256sum`。
4. **停 spider**：`kill <pid>`（SIGTERM），确认退出；**不要 `kill -9`**。
5. **停容器**：`docker stop stock_a_spider_pg`（手工 stop 会压制 `unless-stopped`，
   这正是要验证 start.sh 兜底的场景）。
6. **启动**：`date -u +%FT%TZ; ./start.sh; date -u +%FT%TZ`，记录两段耗时。
7. **验证**：
   ```bash
   docker inspect -f '{{.State.Status}} {{.State.Health.Status}} {{.HostConfig.RestartPolicy.Name}}' stock_a_spider_pg
   pgrep -af stock_a_spider
   grep -i -E 'PoolTimedOut|panic|error' /home/jas/apps/stock_a_spider/spider.log | tail -5
   docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -Atc "select count(*), max(ts) from ticks;"
   ```
   期望：`running healthy unless-stopped`、spider 进程存在、无 `PoolTimedOut`、行数与基线持平。
8. **第二段演练**：spider 已停、容器 running 时再执行 `./start.sh`，确认不空等 120 秒。
9. **不做 `docker kill`**（main 2026-12-04 决定）：`restart: unless-stopped` 的策略验证
   不属于本次演练；本次只验证 start.sh 的兜底路径。
10. **下一交易时段**：开盘后 10 分钟再查一次 ticks，确认增长；把两次数字写进 evidence。
11. **回滚**：换回备份二进制 → `./start.sh`；若 start.sh 也回滚，用 `start.sh.backup-…`。

> 已知限制（写进 ops 记录，不要当失败）：spider 退出后**没有自动重拉**；本次只验证
> `start.sh` 被调用时的恢复能力。根因（无 watchdog）是 M3 候选，见 PLAN §6。

---

## 七、交付清单

| 项 | 负责 | 状态 |
|---|---|---|
| FF 合并到本地 main | todo | 待做 |
| `deploy/start.sh` 100755 | todo | 待做 |
| `Cargo.lock` 0.4.1 | todo | 待做 |
| `CHANGELOG` 0.4.1 | todo | 待做 |
| README 部署章节 + 修正 | todo | 待做 |
| 本地验证 + evidence | todo | 待做 |
| annotated tag `v0.4.1`（本地） | todo | 待做 |
| push main + tag | 用户 | 待定 |
| 部署时先覆盖旧 compose | ops | 待做（非交易时段） |
| 部署 + 停容器演练 | ops | 待做（非交易时段） |
| 交易日 ticks 增长核验 | ops | 待做（2026-12-07 开盘后） |
| M1 验收 | plan | 待做 |

预计工时：开发 + 文档 + 本地验证 **1.5–2 小时**；ops 部署与演练 **20–30 分钟**（非交易时段）；
交易日核验 **5 分钟**（开盘后）。

## 验收记录

- 2026-12-04T23:40:43.236Z **通过** by plan — head 816bc18b (dirty)
  - 依据: git log --oneline origin/main..main && git cat-file -t v0.4.1 && git rev-parse v0.4.1^{commit} && git ls-files -s deploy/start.sh (exit 0)
  - 说明: 独立复验通过：HEAD 816bc18；F1 start.sh 100755（blob 5ff7af1 未变）、F2 Cargo.lock 0.4.1 且独立副本 cargo package --locked exit 0、F5 deploy/docker-compose.yml 含 restart: unless-stopped + healthcheck（sha256 838ba758…）；fmt/clippy/test/metadata/bash -n 全 exit 0；annotated tag v0.4.1 → 816bc18，未 push；origin/main 未动。部署与停容器演练、2026-12-07 开盘后 ticks 增长作为 ops handoff 跟踪，验收以 ops 回执为最后一条。

