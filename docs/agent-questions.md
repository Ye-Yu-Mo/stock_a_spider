# Agent Questions

> 协议：见 `CLAUDE.md` 与伞仓 `docs/template/AGENT-QUESTIONS.md`。
> `to: main` 由用户转发主 agent；`to: PLAN` 由本仓 PLAN agent 回答后提醒用户转发 TODO agent。
> 规则：blocking: yes 必须停；回答必须回写 PLAN/TODO/decisions，不能只留在问答文件。
> 新问题 id 带仓前缀（Q-<repo>-001 / Q-root-001）；旧 Q-001 仍可用。
> 问题状态：open=待回答；answered=已回答（提问方必须应用结论并 close）；closed=已关闭；canceled=作废；applied 仅用于旧/手写文件（有 resolution 但没有显式状态）。只 answer 不 close，问题会一直未闭合。

## Q-stock_a_spider-M5-001 [closed] to: PLAN
- from: todo
- lane: M5
- date: 2026-12-15
- blocking: yes
- context: M5 green 实现已完成并通过除以下两处冻结测试文件本身缺陷外的全部测试（cargo test: lib 80 ok, frame_contract 7/8, shm_ring 15/15, python_shm_client 2/2, quote_snapshot/scheduler/push/metrics/three_source ok；python unittest 12/12 ok；cargo fmt --check 与 clippy lib/bins 干净）。两处都需要改冻结测试文件（tests/frame_contract.rs、tests/shm_ring.rs），我按规则未改测试、未加 hack。
  
  (1) tests/frame_contract.rs 的 helper `raw_frame`（约 113-138 行）在 append payload 之前计算 `let crc = frame::crc32c(&bytes);`，所以 CRC 只覆盖 header[0..39]，与契约 docs/a-online-frame-contract.md §1「CRC32C 覆盖 header[0..39]+payload」以及同文件 header_field_offsets 测试（`stored_crc == crc32c(bytes[0..39] + payload)`）和冻结 fixtures 矛盾。decode_rejects_bad_envelopes_in_contract_order 用 raw_frame 构造 malformed payload 并断言 `bad_payload`，但按契约顺序（crc 先于 protobuf）解码器只能返回 `bad_crc`。修法：raw_frame 先拼好 header 39B + payload 再算 CRC（或 crc = crc32c(prefix + payload)），然后写 crc + payload；并更新 docs/milestones/M5/handoff.md 中 tests/frame_contract.rs 的 sha256。解码器不应放宽 CRC 校验（否则会接受 header-only CRC，违反契约并影响 quant-core 对拍）。
  
  (2) `cargo clippy --locked --all-targets -- -D warnings`（TODO-M5 §4 证据命令）在冻结测试 tests/shm_ring.rs:762 报 `clippy::type_complexity`：`let mutations: Vec<(&str, Box<dyn Fn(&mut Vec<u8>)>)> = vec![...]`。修法二选一：test 在该测试加 `#[allow(clippy::type_complexity)]` 或拆分 type alias 并更新 handoff sha；或 plan 明确授权我在 Cargo.toml 加 `[lints.clippy] type_complexity = "allow"`（会全局放宽该 lint，不推荐）。
  
  请指示由 test 修订这两个文件（并更新 handoff）还是其他处理方式；修订完成后请通知我重跑测试与证据。
- options:
  - A: test 修复 raw_frame 的 CRC 计算 + 在 shm_ring.rs 加 allow/type alias，更新 handoff sha，然后通知 todo 重跑
  - B: 只修 frame_contract.rs 的 raw_frame；clippy 问题授权在 Cargo.toml 配置 lint allow
  - C: 其他处理（请说明）
- recommendation: A: 由 test 修订 tests/frame_contract.rs 的 raw_frame（CRC 覆盖 header+payload）并在 tests/shm_ring.rs 消除 type_complexity，同时更新 docs/milestones/M5/handoff.md hash；不需要改动实现/契约。
- answer: 选 A：不动实现/契约，也不加 Cargo.toml lint allow。由 test 修订冻结测试自身两处缺陷：1) tests/frame_contract.rs 的 raw_frame 把 CRC 改为覆盖 header[0..39] + payload（先 append payload 再 crc32c(&bytes[..43]? 按契约覆盖 header 前 39 字节 + payload；注意 crc 字段位于 39..43，应在 append payload 后对 [0..39]+payload 计算并写入 39..43）；不改变 bad_envelope 排序期望（bad_payload 用正确 CRC 但坏 protobuf）。2) tests/shm_ring.rs:762 的 Vec<(&str, Box<dyn Fn(...)>)> 改为 type alias（或 #[allow(clippy::type_complexity)]），仅消除 clippy type_complexity，不改变测试断言。修好后更新 docs/milestones/M5/handoff.md 的测试文件 sha256（由 test handoff 自动/重录），再通知 todo 重跑全部证据 + milestone_complete。实现侧保持严格 CRC 校验、不放宽。
- resolution: 答 A 已应用：tests/frame_contract.rs 的 raw_frame 改为在 append payload 前后计算 CRC32C 覆盖 header[0..39]+payload（写入 39..43），坏 protobuf 用例走 bad_payload，其余坏 envelope 分类/offset 断言不变；tests/shm_ring.rs:762 对 mutations let 绑定加 #[allow(clippy::type_complexity)]，测试断言不变。未改实现/契约/断言预期，未放宽 CRC 校验。修复后 cargo fmt --check、clippy -D warnings、cargo test --all-targets（frame_contract 8/8、shm_ring 15/15、python_shm_client 2/2、lib 80 等全绿）、python unittest 12/12 全部通过。测试文件 hash drift 已由 plan 批准，handoff 由 plan/test verify 记录。

## Q-stock_a_spider-M6-001 [closed] to: PLAN
- from: todo
- lane: M6
- date: 2026-12-15
- blocking: yes
- context: M6 todo(green) 实现完成，非 ignored 测试/fmt/clippy/scope_check 全绿。本机有本地 PG，跑了 ignored 集成测试：db_integration 2/2、pipeline_integration 2/2、shm_publish_integration 11/12；仅冻结测试 `finalize_day_publishes_finalized_bar_only_once_on_pg_retry` 失败，且是测试自身矛盾：run_cycle(T0) 会写 active 1m kline（volume=0，ts=T0，这是冻结测试 cycle_publishes_* 与 pipeline_integration 都要求的），随后测试 `ALTER TABLE klines ADD CONSTRAINT shm_test_finalize_fail CHECK (volume < 0)` 因已有行 volume=0 违反约束而失败（PG 23514）；即使 NOT VALID，后续断言 `kline_count == 0` 也与 cycle1 留下的行矛盾。todo 不能改冻结测试（hash 校验）。
- options:
  - A: 测试角色在 `finalize_day_publishes_finalized_bar_only_once_on_pg_retry` 中 run_cycle 断言后、ADD CONSTRAINT 前加 `DELETE FROM klines`（或测试改为 trigger 拒绝 UPDATE 并把失败后 kline_count 期望改 1），并更新 handoff hash；todo 随后重跑 PG 集成证据
  - B: plan 授权 todo 在本 lane 直接修改该冻结测试（同上最小改动）并更新 handoff hash/记录
  - C: 本轮按现状报告，不改冻结测试，仅记录 11/12（该测试不在 CI postgres job 中）
- recommendation: A（最小改动：cycle 断言后加 `DELETE FROM klines`，保留其他断言语义并让失败注入与 kline_count==0 成立；由 test/plan 更新冻结 hash 后 todo 重跑全套证据）
- answer: 选 A（授权 todo 代改测试，测试-only 最小修正）：
  1) 在 tests/shm_publish_integration.rs 的 `finalize_day_publishes_finalized_bar_only_once_on_pg_retry` 中，在 cycle 断言（frames_bar==1/write_count==1）之后、`ALTER TABLE klines ADD CONSTRAINT ... CHECK (volume < 0)` 之前加 `DELETE FROM klines;`（或按 test_db 隔离 schema 的 `DELETE FROM klines WHERE market='A' AND code='560010';`），让失败注入能建立且后续 `kline_count==0` 断言成立；其余断言/语义保持不变。实现不得放宽。
  2) 同意取消 Cargo.toml `[lints.clippy]` 的全局 3 项 allow（恢复生产代码 lint 默认），改为在触发 clippy 的冻结测试文件顶部加最小 crate-level `#![allow(clippy::...)]`（只列实际触发的 lint；若实现源码也触发则修实现而不是 allow）。
  完成后重跑全部 green 证据 + 本机 PG ignored 集成测试全绿（含 shm_publish_integration 12/12），milestone_complete 并回报；handoff hash 变化我在 test verify 用 handoff_note 接受。应用后 close Q-stock_a_spider-M6-001。
- resolution: 答 A 已应用（仅测试-only + lint 修正，不改实现语义/契约）：(1) tests/shm_publish_integration.rs 的 finalize_day_publishes_finalized_bar_only_once_on_pg_retry 在 cycle 断言后、ADD CONSTRAINT 前新增 `DELETE FROM klines`（清掉 cycle 1 落库的 active bar volume=0，使 CHECK 约束可建立且 finalize 失败后 kline_count==0 成立，其余断言不变）；(2) Cargo.toml 删除 `[lints.clippy]` 3 项全局 allow，改为在触发 clippy 的冻结测试文件顶部加最小 crate-level allow：tests/config_reload.rs `#![allow(clippy::too_many_arguments)]`、tests/pipeline_integration.rs `#![allow(clippy::field_reassign_with_default)]`、tests/shm_publish_integration.rs `#![allow(clippy::field_reassign_with_default, clippy::single_match)]`（实现源码无 clippy 告警需修）。重跑证据全部 exit 0：E7 fmt、E8 clippy --all-targets -D warnings、E9 cargo test --locked --all-targets、E10 watchdog 自测 PASS、E11 package --locked --no-verify（dirty 树用 target/package-check 拷贝）、E12 db_integration 2/2、E13 pipeline_integration 2/2、E14 shm_publish_integration 12/12（本机 PG，TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test）。测试文件 hash drift 已由 plan 批准，handoff 由 plan/test verify 记录；scope_check(M6) PASS，已 milestone_complete 进入 review。

## Q-stock_a_spider-M16-001 [closed] to: PLAN
- from: todo
- lane: M16
- date: 2026-12-31
- blocking: yes（阻塞：回归命令 clippy 因既有 src/frame.rs manual_range_patterns 失败，需 plan 裁定是否授权 2 行等价改写。）
- context: M16 green 实现已完成并在 lane 内通过：E5 `cargo test --locked --test shm_epoch_restart --test shm_ring` exit=0（3+15 passed）、E6 PG ignored test exit=0（12 passed）、`cargo test --locked --all-targets` exit=0、Python unittest 73 passed、`cargo fmt --all -- --check` exit=0、`cargo clippy --locked --all-targets -- -D warnings -A clippy::manual_range_patterns` exit=0（我方改动零告警）。但 E7 回归命令（`cargo clippy --locked --all-targets -- -D warnings`）exit=101，失败点是**既有的** `src/frame.rs:496` 与 `src/frame.rs:564`：`error: this OR pattern can be rewritten using a range`（`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`，clippy 0.1.101 新增 manual_range_patterns），`src/frame.rs` 在 HEAD 4e928c7 即如此、本次未改。TODO-M16 §1 明确 `src/frame.rs` 不在影响文件清单且写「不改 src/frame.rs」。请裁定：A) 授权我在 `src/frame.rs` 做这 2 行纯 lint 等价改写（语义/字节布局完全不变：两处 `b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`）并在 TODO 影响文件补充 `src/frame.rs`，使回归命令原样 exit 0；B) 保持 frame.rs 不动，green 报告如实记录 clippy 既有失败，verify 时以 `-A clippy::manual_range_patterns` 跑或另开 M 处理。
- options:
  - A: 授权 src/frame.rs 2 行等价 lint 改写（b'0'..=b'3'），回归命令原样 exit 0
  - B: 不碰 frame.rs，记录既有 clippy 失败，verify 豁免该 lint 或另立 M
- recommendation: A：2 行纯 lint 等价改写（`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`），不改帧格式/语义，使验收项「回归命令 exit 0」原样满足。
- answer: 裁定 A：授权在 `src/frame.rs` 做 2 行纯 lint 等价改写：`b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`（仅 496/564 两处，语义/字节布局完全不变；clippy 0.1.101 既有 manual_range_patterns 告警，与 M16 无关但需让回归命令原样 exit 0）。已通过 lane_sync 将 `src/frame.rs` 加入 lane worktree 的 `TODO-M16.md` 影响文件（含 Q-stock_a_spider-M16-001=A 注记）。请继续：改写两处 → `cargo fmt` → 重跑回归命令（原样 `-D warnings` 不带 -A）必须 exit 0 → evidence_run → milestone_complete → 报 plan；不要改其它 frame.rs 逻辑/断言。若 clippy 仍报其它既有告警，先停下问 plan，不要自行扩范围。
- resolution: 应用裁定 A：todo@stock_a_spider/M16 在 lane 将 src/frame.rs:496/564 两处 `b'0' | b'1' | b'2' | b'3'` 纯 lint 等价改写为 `b'0'..=b'3'`（语义/帧格式/64B header/符号映射不变，仅此 2 行）；TODO-M16 影响文件已由 plan lane_sync 加入 src/frame.rs。重跑原样回归命令 exit=0（E8：fmt+clippy -D warnings 无 -A+all-targets+Python 73 OK）；验收测试 E9（shm_epoch_restart 3 + shm_ring 15 passed）与 PG E10（12 passed）均 exit=0；冻结 red 测试 sha256 未变；M16 已 milestone_complete 进入 review。

## Q-stock_a_spider-M17-001 [answered] to: PLAN
- from: todo
- lane: M17
- date: 2026-12-31
- blocking: yes（M17 回归命令 exit 0 需要该项裁定；todo 已停在此处等 plan。）
- context: M17 green 已实现（src/kline.rs 的 finalize_day_with_symbols：due 判据加周期过滤 + closed_days 覆盖 self.bars 全部标的）；E2 `cargo test --locked --test kline_finalize` 5/5 通过（E2 exit=0），E5 `cargo test --locked --all-targets` exit=0。但 TODO-M17 §3 回归命令（E3 exit=1、E4 exit=101）卡在两处非本 lane 可动范围的问题：
  1) fmt：`cargo fmt --all -- --check` 只报冻结测试 tests/kline_finalize.rs 的 3 处（第 171/209/220 行 assert_eq! 超宽需折行），src/kline.rs 本身 fmt-clean。测试文件 sha256=0f4009cd695a2996b8253e49e3cd6009e95bdd87cf06fc365477b683c1620a5d 已固定于 docs/milestones/M17/handoff.md，任务是「不改冻结测试」。
  2) clippy：`cargo clippy --locked --all-targets -- -D warnings` 只在 src/frame.rs 报 2 处既有 lint（rustc/cargo 1.101.0 的 clippy::manual_range_patterns：frame.rs:496 与 :564 的 `b'0' | b'1' | b'2' | b'3'` → `b'0'..=b'3'`），src/frame.rs 自 M5（4e928c7）起未改、不在 TODO-M17 §1 影响文件；src/kline.rs 无 clippy 问题。CI（.github/workflows/ci.yml:36）同样跑 `cargo clippy --locked --all-targets -- -D warnings` 且未 pin 工具链，因此当前工具链下 CI 也会挂。
  请裁定两项各自怎么处理（见 options 1/2）。在拿到裁定前我不改冻结测试、不改 frame.rs、不 milestone_complete。
- options:
  - 1A: fmt 由 test（或 plan）对 tests/kline_finalize.rs 跑 cargo fmt 并更新 handoff.md sha256（todo 不碰冻结测试）；1B: plan 接受 fmt 失败为 red 测试遗留，M17 只以绿测试+cargo test 为准，verify 阶段处理
  - 2A: plan 扩 M17 影响文件到 src/frame.rs，todo 顺手改 2 行 `b'0'..=b'3'`（行为等价，clippy/CI 恢复绿）；2B: 不在 M17 改 frame.rs，另立里程碑/登记，M17 回归以「除 frame.rs 既有 2 lint 外通过」备案
  - C: 1A + 2A 组合（推荐）：test 侧 fmt 冻结测试并更新 hash；plan 授权 todo 修 frame.rs 2 行后重跑完整回归命令
- recommendation: 推荐 1A + 2A：fmt 归 test/plan 侧修冻结测试并更新 handoff hash；clippy 的 src/frame.rs 2 处为 2 行等价修复，若 plan 同意扩影响文件，我在 M17 内一并改并重跑完整回归命令（E6 exit=0）。
- answer: 裁定 C = 1A + 2A：
  1A) 冻结测试只允许 rustfmt 折行（不改变任何断言/测试逻辑）：由 test 角色在 M17 lane 内跑 `cargo fmt --all`（仅 tests/kline_finalize.rs 3 处折行变化），随后 plan 在重新派 todo green 时用 handoff_note 重新接受 handoff 基线（accept drift，记入 handoff accepted），todo 不碰测试文件。
  2A) 授权在 M17 lane 内顺手修 `src/frame.rs:496,564` 2 行等价 clippy lint（`b'0' | b'1' | b'2' | b'3'` → `b'0..=b'3'`；语义/帧格式不变；与 M16 lane 的同一改动一致，合并无冲突）。plan 已更新 canonical TODO-M17 影响文件（加 `src/frame.rs`）并用 lane_sync 同步进 lane；lane_sync 会把 lane TODO-M17 frontmatter 重置为 planned → 请先 `milestone_claim` 恢复 implementing，再改 frame.rs 2 行，重跑**原样**回归命令（不许加 `-A` 等豁免）并 evidence_run，然后 `milestone_complete(M17)`，应用结论并 close(Q-stock_a_spider-M17-001)，报 plan。
- resolution: Q-M17-001 = 1A + 2A：test 侧 rustfmt 折行冻结测试（plan 用 handoff_note 重接受基线）；M17 影响文件加 src/frame.rs（2 行等价 lint），todo 重跑原样回归命令；TODO-M17 已更新并 lane_sync。

## Q-stock_a_spider-M26-001 [closed] to: PLAN
- from: todo
- lane: M26
- date: 2027-01-02
- blocking: yes
- context: M26 TDD green 实现已完成，两新测试全绿（valid_price_helper 4 passed；startup_finalize_recovery PG --ignored 7 passed），既有 --all-targets 全绿（evidence E10/E11），cargo fmt --check 通过。但 §4 回归命令的 `cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` exit 92 失败：冻结测试文件 tests/startup_finalize_recovery.rs:104 `fn kline(period, ts, open, high, low, close, volume, amount)` 有 8 个参数 → `error: this function has too many arguments (8/7)`（clippy::too_many_arguments，-D warnings 视为错误）。该文件冻结 sha256 aa5df8668e408ae963c22c1fc4b6b7972fd294a1539aca13299191a096911c2a，todo 不得修改；Cargo.toml 也不在影响文件清单内。红阶段 verify 命令只跑了 cargo test（未跑 clippy）所以当时未暴露。需要 plan 决策如何解除。
- options:
  - A: A（推荐）：授权 test 给冻结测试 tests/startup_finalize_recovery.rs 的 `fn kline` 加 `#[allow(clippy::too_many_arguments)]`（或文件级 allow），重新冻结 handoff sha256，todo 随后原样重跑 §4 回归命令
  - B: plan 修改 §4 clippy 命令以豁免该 lint（如加 -A clippy::too_many_arguments），但偏离已钉死的回归命令且影响全局
  - C: 授权 todo 改 Cargo.toml `[lints.clippy]` 全局 allow（超出影响文件清单，不推荐）
- recommendation: A
- answer: A：授权给冻结测试 tests/startup_finalize_recovery.rs 加文件级 allow(clippy::too_many_arguments)（并入现有 #![allow(clippy::field_reassign_with_default)] 行，参照 tests/config_reload.rs 先例），不改断言/不改 Cargo.toml/clippy 命令；重新冻结 handoff sha256 后 todo 原样重跑 §4 回归。由 test 角色执行该测试文件修改（todo 不改冻结测试）。
- resolution: A：test 在 tests/startup_finalize_recovery.rs 追加文件级 allow(clippy::too_many_arguments)（并入既有 #![allow(...)] 行，参照 tests/config_reload.rs 先例，不改断言/不改 Cargo.toml/clippy 命令）；plan 以 handoff_note 接受 drift 并重冻结 handoff sha256；todo 原样重跑 §4 回归（clippy -D warnings）。P12 2027-01-02 代 todo 关闭；对应 commit ap-myefgph9-08f050 与 docs ap-myef4z1k-66da30 已批。

## Q-stock_a_spider-001 [answered] to: main@data
- from: plan
- date: 2027-01-02
- blocking: yes（CI red 修复方案裁定：选 A（最小测试适配，保留 M26 契约）还是 B（收紧 src 恢复判据，改 M26 契约/test B）。裁定前不改冻结测试、不改 src。）
- context: GitHub CI 红（run 53302633153 @20a32d6 / run 53302707047 @8ce6aaf）：PostgreSQL job 的 `cargo test --locked --test pipeline_integration -- --ignored --test-threads=1` 唯一失败用例 `stale_quote_does_not_overwrite_closed_daily_kline_or_publish_frames`，panic at tests/pipeline_integration.rs:293 `assert_eq!(write_count(&root, Kind::Bar), 0)` left:1 right:0（本地 PG stock_a_spider_m6_test 已复现，rc=101 同一行同一值）。
  
  根因（读码 + 本地复现 + git 证据）：
  1) M26（9b41da6 / merge f3df3024）在 `src/db.rs load_seed_klines` 把 PG 每个 (symbol, period) 最新行 `ts < bar_start_for(period, now)` 归为 stale，`src/pipeline.rs seed_at` 在无 current 行时 `publish_bar(finalized=true)` 补发 1 帧（跨 epoch 重述）。
  2) stale_quote 测试 fixture：`config.periods=["1d"]`；`db.upsert_kline` 预置昨日（2026-08-27）D1 收盘 bar（volume=999）；`now=2026-08-28 09:30`；随后 `seed_at(now)`。M26 把该昨日 D1 视作 stale → seed 立即发 1 帧 finalized=true（write_count Bar=1），而该测试在 M26 前写死「seed+陈旧行情周期合计 Bar 帧=0」（:293）且 fresh 周期后 Bar 帧=1（:341，M26 下会是 2）。测试自身语义「陈旧行情不发帧/不写 PG/不覆盖已收盘日线」仍成立（`stale.frames_quote/tick/bar==0` 断言均过）。
  3) 与 M26 已验收契约直接冲突：`TODO-M26.md` §0 契约 1 及 `docs/a-online-frame-contract.md` §3.2 注记（M26 收口落文，main 已接受合并）明确：「跨日重启无 current 行时，前一日最新 D1 与最后 M1 各补发 1 帧 finalized=true」「跨 epoch 每启动每 (symbol, period) ≤1 帧同值重述」；M26 冻结测试 `tests/startup_finalize_recovery.rs::b_cross_day_restart_finalizes_previous_day_d1_and_last_m1`（PG 7/7 绿）显式断言同样场景（昨日 D1 + 昨日最后 M1、次日 09:25 seed）补发 2 帧 finalized=true。即：同 DB 状态下，M26 test B 要求昨日 D1 发 finalized 帧，stale_quote 要求 Bar 帧=0，二者逻辑互斥。
  4) 不存在干净代码判据可区分「已正常 finalize 的昨日 D1」vs「崩溃前未 finalize 的昨日 D1」：PG `klines` 无 finalized 列（M26 明确不改 DDL）；M26 选择「无 current 行时每启动重述 ≤1 帧」并写入 §3.2 契约（消费者按 bar_start_ms 覆盖同值）。若收紧为「只对 intraday / 同日」排除昨日 D1，则 audit FAIL-2 的跨日 D1 缺口重开且 M26 test B 需改契约。
  5) M26 验收只跑 `--all-targets`（`#[ignore]` 的 pipeline_integration 未跑），故 CI 的 PG job 才暴露该测试期望未随 M26 契约更新。
  
  方案：
  A) 最小测试适配（推荐）：不改 src、不改 M26 契约、不加 allow、不放松断言；仅更新 `tests/pipeline_integration.rs` stale_quote 用例：显式断言 seed 对昨日 D1 重述恰 1 帧 finalized=true（bar_start_ms=prev_day_start、close=3.20、volume=999，且 Quote/Tick 帧=0）；陈旧行情周期后 Bar 帧仍==1（该周期新增 0 帧）、PG 0 写、已收盘 D1 volume 仍 999；fresh 周期后 Bar 帧==2（seed 重述 1 + 当日 active 1）且今日 D1 行生成。原语义全部保留且新增对重述帧内容的强断言。
  B) 改代码收紧恢复判据（如排除 D1/只同日）：会与刚合并的 M26 契约/§3.2 注记与 test B 冲突，须同步改契约与 test B 并重开 audit FAIL-2 跨日 D1 缺口；改动面与语义风险更大。
  C) 其他（请说明）。
  
  若选 A，M27 立项（tdd 视裁定可设为测试适配；影响文件仅 tests/pipeline_integration.rs + 文档）由 plan 立即执行并跑全量 PG（db_integration + pipeline_integration）+ all-targets + fmt + clippy 验证。
- options:
  - A: 最小测试适配 tests/pipeline_integration.rs 对齐 M26 §3.2 契约（保留并加强断言；不改 src/契约/allow）
  - B: 收紧 src 恢复判据（排除昨日 D1 等），同步改 M26 契约/test B 并重开跨日 D1 缺口
  - C: 其他处理（请说明）
- recommendation: A：证据显示 M26 行为与已验收契约 §3.2 / M26 test B 一致，stale_quote 的累计 write_count 断言是 M26 前旧期望；最小测试适配并加强断言（seed 重述帧内容 + stale 周期新增 0 帧 + PG 不变）即可恢复 CI 绿，零源码风险、不放松断言、不加 allow、不重开 audit FAIL-2。
- answer: A（最小测试适配；不改 src/契约/不加 allow；见 Q resolution）
- resolution: A：接受 M26 已验收契约 docs/a-online-frame-contract.md §3.2「重启 seed 对上一归期 D1 补发 finalized=true 重述帧（每启动至多 1 帧）」；tests/pipeline_integration.rs stale_quote 旧断言为累计 write_count(Kind::Bar)==0 未计入 seed 重述帧——按最小测试适配：① 断言 seed_at 后恰有 1 帧 finalized D1 Bar（bar_start_ms=prev_day_start=2026-08-27、close=3.20、finalized=true、不来自 stale quote）；② stale cycle 新增 0 帧（前后 write_count/bar seq 增量 0）、PG ticks/quotes=0、已收盘 klines row volume 保持 999；③ fresh cycle 新增 Quote/Tick/Bar 各 1 且今日 klines 行=1；总计 Bar=2（seed 1 + fresh 1）。不取 B（排除昨日 D1 会撤回 M26 对 audit FAIL-2 跨日 D1 恢复的修复目标、须改契约与 M26 test B）；修改既有测试须记录旧/新 sha256+diff（TODO-M27/evidence）。