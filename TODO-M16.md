---
sha: a53733da4fd3e6f44bb3c243244a8059ef7c6fff
status: accepted
tdd: true
phase: P3
---

# TODO-M16: P0 #1 SHM writer epoch 重启/seq 复位丢新 epoch 帧（epoch 变更清环；TDD）

> 对应 PLAN：`PLAN.md` § M16（v0.19，2027-01-01）
> 依据：audit item 309（data-main 2027-01-01 派单；用户 @everyone 代码自审）**P0 #1**。源码复核（2027-01-01，读码）：
> `src/publisher.rs:163-168,299-304`（每次 enable 重建 `seqs`，每 stream seq 从 1 起）+ `src/shm.rs:330-353`（几何匹配复用 ring，保留 `write_count`/槽内容）
> + `src/shm.rs:668-684`（`read_since` 同环混扫旧+新帧，新 epoch seq≤旧 cursor/expected 被 `got <= seq || got < expected` 跳过）。
> 现有复现：`tests/shm_publish_integration.rs::restart_increments_epoch_resets_seq_and_resumes_serial_from_pg`（PG ignored）；热切换 `shm.enabled` 走同一条 `ShmWriter::create` 复用路径。
> 执行者：test@stock_a_spider（red）→ todo@stock_a_spider（green）→ test@stock_a_spider（verify）；plan 复核/验收，data-main 批准 commit。不 push/不部署/不 ssh。
> 开发理论：Linus 完整版（`/Users/jasxu/.orca/bots/broker-main-2/memory/linus-perspective.md`；三问/五层分解/好品味/Never break userspace/简洁）+ 马列毛方法论（`memory/dev-theory.md`：实事求是、抓主要矛盾、实践检验）。源码/配置/测试/文档编辑**只用 Edit/apply_patch/可审查 git apply 补丁**（根 CLAUDE.md §6.15）；
> 禁止 python3/node heredoc、sed -i、awk、cat >、shell 重定向/tee 写文件；提交前查 `git diff`；检查/测试命令保留真实退出码（不得用管道掩盖 rc）。

## 0. 契约（钉死，red tests 按此写）

1. **epoch 变更 = 新 epoch 独占 ring**：`ShmWriter::create(root, kind, slot_count, slot_size)` 在既有文件几何匹配（kind/slot_count/slot_size/文件长度）的复用分支：
   - `epoch = old_epoch + 1`（溢出仍 `ShmError::Header` 报错）；
   - **`write_count = 0`、`dropped = 0`**（不再保留旧 epoch 计数）；
   - `symbols_sha` 保留旧值（随后由 `set_symbols_sha` 覆盖，行为不变）；
   - 清空全部槽：每个槽头 16B（seqlock u64 + len u32 + crc u32）写 0（`len=0` 空槽、seqlock 偶数稳定）；旧 epoch 帧不可再被任何 reader 读到；
   - 落盘顺序：**先写新 header（偏移 0）**，再清零槽头——旧 reader 立即看到 epoch 变化（Stale）且新 header `write_count=0` 时任何 reader 都看不到旧槽帧；中途崩溃：header 已是新 epoch/write_count=0，下一次 create 再次 epoch+1 并重新清零，安全；
   - 不再执行原「normalise 奇数 seqlock」循环（清零已覆盖）。
   - 几何不匹配/损坏的原子重建路径不变（已是 `write_count=0`、全程新文件 `rename`、epoch 仍旧 epoch+1）。
2. **seq 语义不变**：每 `(kind, stream_key)` 每 epoch 从 1 递增（`Publisher` 逻辑不改）；**seq 是 epoch 作用域**；`read_since`/`latest`/`latest_by_symbol`/`retained_frames` 的扫描逻辑不改——epoch 隔离由写者清环保证。
3. **`read_since(0, SymbolId(1))` 新 epoch 正确**：重启/热切换后只返回新 epoch 帧（seq=1 起，新 payload/新 `ts_exchange_ms`/`ts_recv_ms`），**不得**混入旧 epoch 帧、不得因旧帧占 seq 而丢弃新帧、不得报假 `lost` gap；`retained_frames()`/`latest*` 亦只见新 epoch 帧；`write_count` 写 1 帧后为 1。
4. **跨重启 stale cursor 契约**：
   - 旧 `ShmReader`（reopen 前，`opened_epoch` 为旧 epoch）的任何数据读取（`latest`/`latest_by_symbol`/`retained_frames`/`read_since(任意 seq, ..)`）必须返回 `ShmError::Stale { opened: 旧, current: 新 }`——不得静默返回旧帧或空；
   - 调用方按既有契约（`docs/a-online-client.md` §1.3/§3.4）`ShmError::Stale` → 重新 `open` 并**清空本地 seq cursor（置 0）**；reopen 后 `read_since(0, key)` 取得新 epoch 全部帧；
   - 新 reader 若仍传入旧 epoch 的 cursor（>0，违反契约）：不得返回任何旧 epoch 帧；新 epoch 中 `seq <= cursor` 的新帧被跳过（文档明确：cursor 仅在同一 epoch 内有效，跨 epoch 必须清零）；测试覆盖该调用方违约行为只作为「不返回旧帧」断言，不要求兼容旧 cursor 语义。
5. **Publisher 两条路径都覆盖**：① 进程重启：同 root 再次 `Publisher::new(&config)`；② 热切换：`Publisher::set_enabled(false)` → `set_enabled(true)`（`apply_runtime_config` 同路径），都走 `ShmWriter::create` 新 epoch 清环。新 epoch 的 quote/tick/bar 流 `read_since(0, StreamKey::SymbolId(1))` 均返回新帧；符号表 append-only / id 稳定 / `symbols_sha` 写回不变。
6. **文档同步**：`docs/a-online-client.md` §1.3 写者语义改为「几何匹配 → epoch+1 且清环（write_count/dropped 归零、槽清零、symbols_sha 保留）」；读者段明确 seq 为 epoch 作用域、Stale 后 reopen + cursor 清零；`docs/a-online-frame-contract.md` 如提及 epoch/seq/保留窗口口径同步（先 `rg` 核对现状，仅改漂移句）。
7. **既有测试按新契约更新（范围明确）**：
   - `tests/shm_ring.rs::epoch_restart_keeps_slots_and_marks_old_reader_stale` → 改为 epoch 重启清环语义（可重命名 `epoch_restart_resets_ring_and_marks_old_reader_stale`）：restart 后 `write_count==0`、`retained_frames()` 空、旧 reader `latest`/`read_since` 仍 `Stale{1,2}`；新 reader 写新帧后只看到新 epoch 帧；
   - `tests/shm_publish_integration.rs::restart_increments_epoch_resets_seq_and_resumes_serial_from_pg`（PG ignored）：`write_count` 断言改新 epoch 从 0 计（cycle 后每 kind `write_count==1`）；seq==1/serial 从 PG 续接/symbol table 断言保留；补 `read_since(0, SymbolId(1))` 返回新 epoch 帧（seq=1、新 ts）断言、`retained_frames` 仅 1 帧断言；
   - 不改其它未受影响的冻结测试断言。

## 1. 影响文件

- **影响文件**:
  - `src/shm.rs`
  - `src/publisher.rs`
  - `src/frame.rs`（仅 clippy 0.1.101 `manual_range_patterns` 等价 lint 改写：`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`，2 处；不改语义/帧格式/64B header；Q-stock_a_spider-M16-001 裁定 A）
  - `tests/shm_ring.rs`
  - `tests/shm_publish_integration.rs`
  - `tests/shm_epoch_restart.rs`（新，非 PG 复现）
  - `docs/a-online-client.md`
  - `docs/a-online-frame-contract.md`
  - `docs/evidence/M16.jsonl`
  - `docs/milestones/M16/handoff.md`
  - `TODO-M16.md`
  - `PLAN.md`

> 不改 `src/frame.rs` 语义/帧格式/64B header 布局（仅允许 Q-M16-001 裁定的 2 行 clippy 等价 lint 改写 `b'0'..=b'3'`）、`python/trade_cn_shm.py`（扫描逻辑不改；Python 全量测试必须绿）、`src/symbol_table.rs`、`Cargo.toml`/`Cargo.lock`（不引新依赖）、`migrations/**`、`config.toml.example`、其它仓；不部署/不 ssh/不 push。

## 2. 任务

- [ ] **T1（test，red）**：新增 `tests/shm_epoch_restart.rs`（非 PG，最小复现 P0）覆盖契约 3/4/5：
  - Publisher 同 root 两次 `new`（epoch 1 → 2）：新 epoch `publish_quote/publish_tick/publish_bar` 后 `ShmReader::open`，`read_since(0, StreamKey::SymbolId(1))` 对三个 kind 各返回恰 1 帧（seq=1、新 payload 值/新 ts），`retained_frames()` 仅新 epoch 帧；`write_count==1`；
  - 旧 reader（epoch 1 打开，持有旧 cursor=1）在 epoch 2 写入后 `read_since(1, ...)` → `Err(Stale{1,2})`；`latest`/`retained_frames` 同样 `Stale`；reopen（epoch 2）后 `read_since(0, ...)` 拿全量新帧；
  - 热切换：`Publisher::set_enabled(false)` → `publish_*` 无帧（既有语义）→ `set_enabled(true)`（epoch+1 清环）→ 新帧 `read_since(0, ...)` 可见且不含旧 epoch 帧；
  - 更新 `tests/shm_ring.rs` 重启用例与 `tests/shm_publish_integration.rs` 重启用例（契约 7）；red 证据必须失败（当前 `src/shm.rs` 保留旧 write_count/槽 → 新帧被旧帧遮蔽/丢帧）；记录 handoff；
  - 运行 red evidence：`TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test --locked --test shm_epoch_restart`（非 PG 必失败即 red）+ PG 测试（可选本地 `--ignored`）。
- [ ] **T2（todo，green）**：最小改 `src/shm.rs` `ShmWriter::create` 复用分支（契约 1）；同步 `src/publisher.rs` 文档注释（如需）；同步 `docs/a-online-client.md` / `docs/a-online-frame-contract.md` 漂移句（契约 6）；不改 `read_since` 逻辑与帧格式；**Q-M16-001 裁定 A**：`src/frame.rs:496,564` 2 行 clippy 等价 lint 改写（`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`，语义/帧格式不变），使回归命令 `cargo clippy --locked --all-targets -- -D warnings` 原样 exit 0；使 T1 全部测试转绿；`cargo fmt`；`evidence_run` 记录 green 证据（含回归命令）；`milestone_complete`。
- [ ] **T3（test，verify）**：复跑验收测试 + 全量回归 + Python 客户端测试 + clippy/fmt（回归命令），记录 verify 证据；报告 plan。

## 3. 验收标准

- [x] 重启（同 root 再 `Publisher::new`）后 `read_since(0, SymbolId(1))` 对 quote/tick/bar 均返回新 epoch 帧（seq=1、新值/新 ts），不混旧 epoch 帧、不丢帧、无假 gap。
- [x] 热切换 `set_enabled(false→true)` 同路径验证通过。
- [x] 旧 reader 持旧 cursor 调 `read_since` 返回 `Stale{旧,新}`；reopen + cursor=0 拿全量新帧；reopen 后不返回旧 epoch 帧。
- [x] `ShmWriter::create` restart 后 `write_count==0`、`dropped==0`、`retained_frames()` 空、槽头清零；`symbols_sha`/符号表 append-only 不变；几何不匹配原子重建路径回归不变。
- [x] `docs/a-online-client.md`（+ frame-contract 如需）与实现一致；`src` 仅 Edit/可审查补丁改动（`git diff` 核查）。
- [x] 回归命令 exit 0（含 `cargo fmt -p stock_a_spider -- --check`、`cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings`、`cargo test -p stock_a_spider --locked --all-targets`、Python 单测；**scoped `-p stock_a_spider`**：canonical 在伞仓虚拟 workspace 内，不得对全 workspace 成员执行——main 2027-01-01 指正）；`scope_check(M16)` PASS；不 push。

- **测试命令**: `cargo test -p stock_a_spider --locked --test shm_epoch_restart --test shm_ring`
- **回归命令**: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo fmt -p stock_a_spider -- --check && cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings && cargo test -p stock_a_spider --locked --all-targets && PYTHONDONTWRITEBYTECODE=1 python3 -B -m unittest discover -s tests/python -p 'test_*.py'`

## 4. 证据要求

```text
evidence_run(command="cargo test --locked --test shm_epoch_restart", milestone="M16")            # red 必失败；green/verify 必过
evidence_run(command="TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test --locked --test shm_publish_integration -- --ignored --test-threads=1", milestone="M16")  # 本地 PG（可选但推荐；CI 也跑）
evidence_run(command="<回归命令>", milestone="M16")
```

## 5. 兼容性与回滚

- 影响：writer 重启后 ring 旧 epoch 帧不再保留（旧读者按契约本就必须 reopen + cursor 清零；新读者只读新 epoch，语义更正确）；header 布局/帧格式/符号表不变；回滚 = 反向提交 `src/shm.rs` + 测试/文档 diff。
- 风险：若外部有消费者依赖「重启后 retained_frames 仍含旧 epoch 帧」——契约 §3.4 明确 Stale 后必须丢弃旧状态，且旧帧 seq 与新 epoch 冲突必错，本次修复正是消除该错误来源。
- 不部署/不 ssh/不 push；不触生产 SHM（仅本地测试 / `TMPDIR` 临时 root）。

## 6. 提交与交付

- lane 内 `commit_request(repo="stock_a_spider", message="fix(M16): P0 #1 SHM writer epoch 重启清环——epoch+1 时 write_count/dropped 归零并清零槽头，修复新 epoch 帧被旧帧遮蔽丢失 + 跨重启 Stale cursor 契约（TDD red→green→verify；evidence）", files=[...])` → data-main 批准 → `commit(approval=...)` → main `lane_merge`（不 push）。

## 验收记录

- 2026-12-31T18:34:47.279Z **通过** by plan — head a53733da (dirty)
  - 依据: LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo fmt --all -- --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked --all-targets && PYTHONDONTWRITEBYTECODE=1 python3 -B -m unittest discover -s tests/python -p 'test_*.py' (exit 0)
  - 说明: plan 验收（Linus 完整版 + 马列毛方法论）：【品味评分】🟢 好品味；【致命问题】无；【改进方向】无返工，后续可选 sync_data（非本 M）。P0 #1 根因：ShmWriter::create 复用 ring 保留旧 write_count/槽内容，新 epoch seq 从 1 起被旧帧遮蔽丢弃。修法：create 复用分支 epoch+1 时先写新 header（write_count=0/dropped=0/symbols_sha 保留）再清零全部槽头 16B，删除 odd-seqlock normalise 特判；read_since/latest/retained 扫描逻辑零改动；docs/a-online-client §1.3/§3.4 与 frame-contract 同步；src/frame.rs 2 行 b'0'..=b'3' 为 Q-M16-001=A 授权等价 lint 改写。证据：red E3/E4 exit 101；green E9 shm_epoch_restart+shm_ring 3+15 passed exit 0、E10 PG shm_publish_integration 12 passed exit 0、E8 原样回归（fmt/clippy -D warnings/test --all-targets/Python 73）exit 0；verify 独立复跑 E11/E12/E13 exit 0（测试 hash 0f8edb46/7b98c541/187493f8 一致，scope_check PASS）。影响核查：仅 src/shm.rs、src/publisher.rs（注释）、src/frame.rs（2 行 lint）、tests/shm_*、docs/a-online-client.md、docs/a-online-frame-contract.md、TODO-M16.md、evidence/handoff；不改帧格式/header 布局/symbols 表/Python client/配置/迁移；不 push/不部署。

## 合并记录

- 2027-01-01 main lane_merge（local，scoped 回归命令 exit 0）：lane `stock_a_spider-M16-d0eac6` commit `af81515d`（含 `git merge main` 解 TODO-M16 冲突：保留 M16 验收 `[x]` + canonical scoped `-p stock_a_spider` 回归命令；并含 lane 残留 `docs/evidence/M16.jsonl` E18）；merge commit `e8a6a6825d34ed0b6db6afec1f4ab3d6fdc279a3`（parents `42ac8b9` + lane `af81515d`）；approval `ap-mybwm7w9-558584`（11 files）；lane released；canonical clean；不 push。
- canonical post-merge 复跑（head `e8a6a682`）：E19 exit=0（clean；scoped `cargo fmt -p stock_a_spider -- --check` + `cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` + `cargo test -p stock_a_spider --locked --all-targets` + Python unittest 73 OK）；E20 exit=0（`TEST_DATABASE_URL=… cargo test -p stock_a_spider --locked --test shm_publish_integration -- --ignored --test-threads=1` 12 passed）。

