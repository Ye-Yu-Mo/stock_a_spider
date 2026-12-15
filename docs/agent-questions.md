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