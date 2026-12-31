---
sha: a53733da4fd3e6f44bb3c243244a8059ef7c6fff
status: accepted
tdd: true
phase: P3
---

# TODO-M20: P1 #5 东财第三源并发请求 + 早退（5 标的 × 200ms 在 800ms 预算内；TDD）

> 对应 PLAN：`PLAN.md` § M20（v0.19，2027-01-01）
> 依据：audit item 309（data-main 2027-01-01 派单）**P1 #5**。源码复核（2027-01-01，读码）：
> `src/source/eastmoney.rs:38-102`（`fetch_quotes_inner` 对 `symbols` 串行 `fetch_one.await`；N 只总耗时 ≈ N × 单只延迟）+ `src/source/fallback.rs:184-195`（每源共享 `source_timeout_ms=800` 预算）→ watchlist ≥ 4 只时第三源必超时被取消（F8 遗留）。
> 执行者：test@stock_a_spider（red）→ todo@stock_a_spider（green）→ test@stock_a_spider（verify）；plan 复核/验收，data-main 批准 commit。不 push/不部署/不 ssh。
> 开发理论：Linus 完整版（`/Users/jasxu/.orca/bots/broker-main-2/memory/linus-perspective.md`）+ 马列毛方法论（`memory/dev-theory.md`：实事求是、抓主要矛盾、实践检验）。编辑**只用 Edit/apply_patch/可审查 git apply 补丁**（根 CLAUDE.md §6.15）；禁止脚本式改写；提交前查 `git diff`；检查/测试命令保留真实退出码。

## 0. 契约（钉死，red tests 按此写）

1. **并发**：`EastmoneySource::fetch_quotes_inner`（经 `fetch_quotes`/默认 `fetch_quote_data`）对所有 `symbols` **并发**发起单只 GET（每标的独立 tokio task；可用 `tokio::task::JoinSet` 或等价；不引新依赖——tokio 已有 `rt`/`time`；不要求 `futures` crate），墙钟耗时 ≈ 最慢单个请求（不再 N × 延迟）。
2. **顺序**：返回的 `Vec<Quote>` 必须与请求 `symbols` 顺序逐项一致（并发乱序完成时按原始下标重排；每项 `quote` 对应其请求 symbol 的响应，含 code 校验既有逻辑）。
3. **终态早退（abort）**：任一标的返回 `Err`（传输/HTTP 非 2xx/解析/代码不匹配等）或 `Ok(None)`（源活着但缺该标的 → 批量 `Unavailable`）：
   - 立即 `abort_all` 取消其余在途请求并返回该错误（`Err` 原样返回该 `SourceError`；`Ok(None)` → `SourceError::Unavailable`），**不等待**慢请求（fallback 链可立即切源/失败）；
   - 同批次同时有 `Err` 与缺标的情形，返回先到达的终态错误即可（两者都是 Err，均触发 fallback；文档注明非确定性仅限混合失败，不要求优先级）；
   - `Ok(Some(quote))` 继续等待其余任务；全部成功才返回 `Ok(quotes)`。
4. **空请求**：`symbols.is_empty()` → `Ok(Vec::new())` 且不发任何 HTTP（既有）。
5. **既有语义不变**：单只解析/字段/URL（`build_url` fields、`secid` 映射、`f43/f57/...` 解析）不改；`FallbackChain` 预算/切换语义不改；`source_timeout_ms` 默认值不改；`Ok(data).len()==symbols.len()` 契约不变。
6. **模块文档**：`src/source/eastmoney.rs` 顶部注释与 `src/source/mod.rs` 头部（「东财实现内部按单只循环请求」）同步为并发 + 早退语义（仅漂移句）。

## 1. 影响文件

- **影响文件**:
  - `src/source/eastmoney.rs`
  - `src/source/mod.rs`
  - `src/frame.rs`（仅 clippy 0.1.101 `manual_range_patterns` 等价 lint 改写：`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`，2 处；不改语义/帧格式/64B header；与 M16/M17 lane 同一改动，plan 裁定 A）
  - `tests/eastmoney_concurrency.rs`（新，wiremock，非 PG）
  - `docs/evidence/M20.jsonl`
  - `docs/milestones/M20/handoff.md`
  - `TODO-M20.md`
  - `PLAN.md`

> 不改 `src/frame.rs` 语义/帧格式/64B header 布局（仅允许 2 行 clippy 等价 lint 改写 `b'0'..=b'3'`）、`src/source/fallback.rs`（预算/切换语义不改）、`src/source/tencent.rs`/`sina.rs`、`Cargo.toml`/`Cargo.lock`（不引新依赖）、`src/pipeline.rs`、`config.toml.example`、`docs/a-online-*.md`；不改其他仓；不部署/不 ssh/不 push；不联网（只 wiremock 本地）。

## 2. 任务

- [ ] **T1（test，red）**：新增 `tests/eastmoney_concurrency.rs`（wiremock `MockServer`；`wiremock::ResponseTemplate::set_delay`；用 `EastmoneySource::new(mock.uri())` + `FallbackChain::new(vec![Box::new(source)]).with_source_timeout(Duration::from_millis(800))`）：
  - **5 标的 × 200ms 不超时**：5 个 code（如 `600000..600004`，各自 `secid=1.<code>`，body 合法、`f57`=code、`f43` 分别为 10.0/10.1/10.2/10.3/10.4、`f86` 合法秒级 ts），每个 mock `ResponseTemplate::new(200).set_delay(Duration::from_millis(200)).set_body_raw(body, "application/json")`；`fetch_quote_data(&symbols)`（800ms 预算）→ `Ok(5)`，`quotes[i].price == 10.0 + 0.1*i`（顺序==请求顺序），耗时 < 800ms（`tokio::time::Instant` 实测；red：当前串行 ~1000ms → `Err(Transport("eastmoney 超时（800 ms）"))`）；
  - **乱序完成仍保序**：3 标的延迟分别为 300ms/20ms/100ms，不同价格 → 返回顺序 == 请求顺序，耗时 < 800ms；
  - **早退（Err）**：2 标的：`600000` 立即 500（0 延迟），`600001` 延迟 3s → `fetch_quotes(&symbols)` 在 < 1s 返回 `Err`（不等待 3s；red：当前串行顺序取决于列表——将 500 标的放第 1 位则当前实现也早不了？当前实现串行继续请求第 2 个，等 3s → 超 1s 失败 → red 成立）；
  - **早退（缺标的）**：2 标的：`600000` 立即返回 `{"data":null}`，`600001` 延迟 3s → `fetch_quotes(&symbols)` 在 < 1s 返回 `Err(SourceError::Unavailable(_))`；
  - **单只/空请求回归**：空请求 `Ok(vec![])` 且 mock 未收到请求（可用 `mock.received_requests()`）；单只成功正常返回；
  - red 证据：`cargo test --locked --test eastmoney_concurrency` 必失败（并发/早退用例超时或等 3s）；记录 handoff。
- [ ] **T2（todo，green）**：改 `src/source/eastmoney.rs::fetch_quotes_inner` 为并发 + 早退 + 保序（`JoinSet` 每标的一 task，结果按 index 存放；终态 Err/None → `abort_all()` 后返回；注意 abort 后直接 return 不 await 其余 join 结果亦可，或 `while set.join_next().await.is_some(){}` 清空）；同步 `src/source/mod.rs` / `eastmoney.rs` 顶部注释；**`src/frame.rs:496,564` 2 行 clippy 等价 lint 改写（`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`，语义/帧格式不变；plan 裁定 A），使 TODO 回归命令原样 exit 0（不得用 `-A` 等豁免）**；使 T1 全绿且既有 `src/source/eastmoney.rs` 单测/`fallback.rs` 测/`tests/three_source_consistency.rs`/`tests/quote_snapshot.rs` 全绿；`cargo fmt`；`evidence_run` green；`milestone_complete`。
- [ ] **T3（test，verify）**：复跑 T1 + 全量回归；报告 plan。

## 3. 验收标准

- [x] 5 标的 × 200ms 延迟经 `FallbackChain(source_timeout_ms=800)` 返回 Ok(5) 且耗时 < 800ms；返回 quote 与请求顺序/价格逐项对应。
- [x] 乱序延迟（300/20/100ms）保序。
- [x] 1 个 500 + 1 个 3s 延迟 → < 1s 返回 Err（早退 abort）；1 个 `data:null` + 1 个 3s 延迟 → < 1s 返回 `Unavailable`。
- [x] 空请求无 HTTP；单只/混合失败既有语义与测试全绿；未新增依赖（`Cargo.toml`/`Cargo.lock` 未改）。
- [x] 模块注释同步；`git diff` 仅影响文件；编辑来源合规（§6.15）。
- [x] 回归命令 exit 0；`scope_check(M20)` PASS；不 push。

- **测试命令**: `cargo test -p stock_a_spider --locked --test eastmoney_concurrency`
- **回归命令**: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo fmt -p stock_a_spider -- --check && cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings && cargo test -p stock_a_spider --locked --all-targets`

## 4. 证据要求

```text
evidence_run(command="cargo test --locked --test eastmoney_concurrency", milestone="M20")   # red 必失败；green/verify 必过
evidence_run(command="<回归命令>", milestone="M20")
```

## 5. 兼容性与回滚

- 影响：东财第三源从串行改并发（wall clock 从 N×延迟 → max 延迟，使第三源在 800ms 预算内真正可用）；对东财的并发请求数 = watchlist 标的数（仅当腾讯+新浪都失败时触发；200 只时为 200 并发 GET，属于第三源兜底路径的预期代价，不做限流以免必然超预算）；甲错误早退不再浪费预算。
- 回滚 = 反向提交 `src/source/eastmoney.rs` + `src/source/mod.rs` 注释 + 测试 diff。
- 不部署/不 ssh/不 push；不联网（仅本地 wiremock）。

## 6. 提交与交付

- lane 内 `commit_request(repo="stock_a_spider", message="fix(M20): P1 #5 东财第三源并发单只请求 + 终态早退 abort，保持返回顺序（5 标的 × 200ms 在 800ms 预算内完成；TDD；evidence）", files=[...])` → data-main 批准 → `commit` → main `lane_merge`（不 push）。

## 验收记录

- 2026-12-31T18:50:25.427Z **通过** by plan — head a53733da (dirty)
  - 依据: LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo test --locked --test quote_snapshot --test three_source_consistency (exit 0)
  - 说明: Linus 🟢 好品味：JoinSet 并发每标的一 task + 按原始下标落位保序 + 任一 Err/Ok(None) 即 abort_all 早退（不聚合成 last_err/不等待慢请求），消除串行 N×延迟；未改解析/URL/Fallback 预算/依赖；src/frame.rs 仅 2 行等价 clippy lint（Q-M20 授权）。致命问题：无。证据：red E1 exit=101（3F/3P）→ green E2 6/6 exit=0、E5 原样回归 exit=0 → verify E7 6/6、E8 原样回归 exit=0、E9 lib 77 passed（eastmoney 10 + fallback）、E10 quote_snapshot 7 + three_source_consistency 3；冻结测试 sha 3aaaa62f 未变；scope_check PASS。

## 合并记录

- 2027-01-01 main lane_merge（local，scoped 回归命令 exit 0）：lane `stock_a_spider-M20-c503ec` 经 rebase 到 canonical `0054dc2`（去 src/frame.rs 等价 no-op；lane commit 先 `9dc3663a`，rebase 后重提 `ap-myby3id4-8f3a81` → commit `2a27ff9081cf56cc473ea3e54416a85d53f535c7`，6 files: TODO-M20.md / src/source/eastmoney.rs / src/source/mod.rs / tests/eastmoney_concurrency.rs / docs/evidence/M20.jsonl / docs/milestones/M20/handoff.md）；merge commit `92409ad739dc52444a87436bbf6355860c41b237`（parent `bea2351e` + `2a27ff90`）；lane released；canonical clean；不 push。
- canonical post-merge 复跑（head `92409ad7`）：E11 exit=0（scoped `cargo fmt -p stock_a_spider -- --check` + `cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` + `cargo test -p stock_a_spider --locked --all-targets`）；E12 exit=0（`cargo test -p stock_a_spider --locked --test eastmoney_concurrency` 6 passed）。

