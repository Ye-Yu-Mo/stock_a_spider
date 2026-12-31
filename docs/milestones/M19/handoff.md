# TDD Handoff — M19

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M19
- repo: stock_a_spider
- red evidence: E11
- verify command: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test --locked --test db_timeouts -- --ignored --test-threads=1`
- created: 2026-12-31T19:07:48.494Z
- updated: 2026-12-31T19:07:48.494Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| `run_close_step` 三态语义正确；never-returning stub 下主循环 Close 重试驱动 3 轮在有限时间推进，仅 `Done` mark 成功。 | M19-A1 | tests/close_timeout.rs, tests/config_reload.rs, tests/db_timeouts.rs |
| main.rs Close 分支 finalize 与 retention 都用 `close_task_timeout_ms` 包装；超时/失败 warn 不 mark，下一轮重试（`close_tasks_pending` 语义不变）。 | M19-A2 | tests/close_timeout.rs, tests/config_reload.rs, tests/db_timeouts.rs |
| `Db::connect_with_timeouts` 的 `acquire_timeout` 与 `statement_timeout` 在本地 PG 实测生效（`pg_sleep(1)` 快速中断 + 后续查询恢复；占满池 acquire 快速 `PoolTimedOut`）；`Db::connect`/`connect_in_schema` 默认 5000/10000ms 语义保留。 | M19-A3 | tests/close_timeout.rs, tests/config_reload.rs, tests/db_timeouts.rs |
| 配置默认值/TOML/env/校验（>0）/热更新（close 安全参数生效、psql 结构参数保留旧值）符合契约；`config.toml.example` 同步。 | M19-A4 | tests/close_timeout.rs, tests/config_reload.rs, tests/db_timeouts.rs |
| `cargo fmt -p stock_a_spider -- --check`、`cargo clippy -p stock_a_spider --locked --all-targets -- -D warnings`、`cargo test -p stock_a_spider --locked --all-targets` exit 0（scoped `-p stock_a_spider`：canonical 在伞仓 workspace 内，不得全 workspace 成员执行）；PG 测试本地实跑记录；`scope_check(M19)` PASS；编辑来源合规（§6.15）；不 push。 | M19-A5 | tests/close_timeout.rs, tests/config_reload.rs, tests/db_timeouts.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/close_timeout.rs | 3e39132e0866cf282498980bec14a8b1cef339720ab1703850db93171c1a0e2a |
| tests/config_reload.rs | b53593e0cd84ae321696090d57a1b207e6fe92c5591092feae327e2b2b5c5737 |
| tests/db_timeouts.rs | aaf816636d35e8245b071ebde12395a8f96db6cd2431a7a14183b1797bb635b3 |

## 未决问题

- (none)

## 已接受的变更

- (none)
