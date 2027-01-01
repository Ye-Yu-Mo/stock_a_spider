# TDD Handoff — M24

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M24
- repo: stock_a_spider
- red evidence: E3
- verify command: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; export CARGO_NET_OFFLINE=true; touch src/lib.rs; TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_seed_volume -- --ignored --test-threads=1`
- created: 2027-01-01T04:53:04.556Z
- updated: 2027-01-01T04:53:04.556Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| `tests/publisher_finalized_prune.rs` 通过：窗口内（当前日 + D-1）finalized 去重不变；D-3 旧 key 被裁剪（触发 prune 后重发 `written==true`）；当前日/前一日 key 保留。 | M24-A1 | tests/idle_wait_config.rs, tests/pipeline_seed_volume.rs, tests/publisher_finalized_prune.rs |
| `tests/pipeline_seed_volume.rs`（PG `--ignored`）通过：前日停牌 volume=0 → 今日首样本 tick volume=0.0；同日重启 prev volume=100 → tick volume=400.0 且 serial 续接 ==2。 | M24-A2 | tests/idle_wait_config.rs, tests/pipeline_seed_volume.rs, tests/publisher_finalized_prune.rs |
| `tests/idle_wait_config.rs` 通过：`IDLE_WAIT_SEGMENT == 30s` 有界，`idle_wait_duration` 周末长等待返回 30s、时钟回拨/过期回退 30s；模拟待机循环每段 ≤30s、段内 reload 生效（`poll_interval_secs==7`/holiday 跳过周一）、非一次睡 3 天、步数有界。 | M24-A3 | tests/idle_wait_config.rs, tests/pipeline_seed_volume.rs, tests/publisher_finalized_prune.rs |
| 回归命令（§4）exit 0：`cargo fmt -p stock_a_spider -- --check` + `cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings` + `cargo test -p stock_a_spider --locked --all-targets` + PG `pipeline_seed_volume`；既有测试全绿。 | M24-A4 | tests/idle_wait_config.rs, tests/pipeline_seed_volume.rs, tests/publisher_finalized_prune.rs |
| 仅影响文件改动（`git diff --stat` 核对）；未改 `src/kline.rs`/`db.rs`/`config.rs`/`Cargo.*`/配置/迁移/其它仓；未修 P2 #8/#10/#12/#13/#14；未改冻结 handoff 与既有 evidence 行；编辑来源合规（§6.15，Edit/apply_patch）；不 push。 | M24-A5 | tests/idle_wait_config.rs, tests/pipeline_seed_volume.rs, tests/publisher_finalized_prune.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/idle_wait_config.rs | f74df0c752313e8ed521e65c68b411fb38ef938865cdf4dd6f77a9c9c5ba6562 |
| tests/pipeline_seed_volume.rs | 1a67bf8daf3724a233da085d3c3347570dd9243ada2ade9a1002019d75b38354 |
| tests/publisher_finalized_prune.rs | 84e06400e5a90ea0b3f38e7ee2081f339e984d0a580f647f36d401dbc6eef524 |

## 未决问题

- (none)

## 已接受的变更

- (none)
