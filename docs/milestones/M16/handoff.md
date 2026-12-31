# TDD Handoff — M16

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M16
- repo: stock_a_spider
- red evidence: E4
- verify command: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 165); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo test --locked --test shm_epoch_restart --test shm_ring`
- created: 2026-12-31T18:00:08.708Z
- updated: 2026-12-31T18:00:08.708Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| 重启（同 root 再 `Publisher::new`）后 `read_since(0, SymbolId(1))` 对 quote/tick/bar 均返回新 epoch 帧（seq=1、新值/新 ts），不混旧 epoch 帧、不丢帧、无假 gap。 | M16-A1 | tests/shm_epoch_restart.rs, tests/shm_publish_integration.rs, tests/shm_ring.rs |
| 热切换 `set_enabled(false→true)` 同路径验证通过。 | M16-A2 | tests/shm_epoch_restart.rs, tests/shm_publish_integration.rs, tests/shm_ring.rs |
| 旧 reader 持旧 cursor 调 `read_since` 返回 `Stale{旧,新}`；reopen + cursor=0 拿全量新帧；reopen 后不返回旧 epoch 帧。 | M16-A3 | tests/shm_epoch_restart.rs, tests/shm_publish_integration.rs, tests/shm_ring.rs |
| `ShmWriter::create` restart 后 `write_count==0`、`dropped==0`、`retained_frames()` 空、槽头清零；`symbols_sha`/符号表 append-only 不变；几何不匹配原子重建路径回归不变。 | M16-A4 | tests/shm_epoch_restart.rs, tests/shm_publish_integration.rs, tests/shm_ring.rs |
| `docs/a-online-client.md`（+ frame-contract 如需）与实现一致；`src` 仅 Edit/可审查补丁改动（`git diff` 核查）。 | M16-A5 | tests/shm_epoch_restart.rs, tests/shm_publish_integration.rs, tests/shm_ring.rs |
| 回归命令 exit 0（含 `cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked --all-targets`、Python 单测）；`scope_check(M16)` PASS；不 push。 | M16-A6 | tests/shm_epoch_restart.rs, tests/shm_publish_integration.rs, tests/shm_ring.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/shm_epoch_restart.rs | 0f8edb46929504d2805c549c0cba3f5dc74a28965a969be19ded085f60a03f69 |
| tests/shm_publish_integration.rs | 187493f8e031e0289a62500e5374118905c6bf9dea74f91c255683094ed5c46f |
| tests/shm_ring.rs | 7b98c5417b5a377c15a6850d7010080d7e257aa763674ded3b502282d00b35e3 |

## 未决问题

- (none)

## 已接受的变更

- (none)
