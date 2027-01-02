# TDD Handoff — M26

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M26
- repo: stock_a_spider
- red evidence: E8
- verify command: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; QDIR=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock.queue; LOG=$(mktemp /tmp/m26-red-pg2.XXXXXX); MARK=$(mktemp /tmp/m26-marker.XXXXXX); TICKET=""; cleanup(){ rc=$?; rm -f "$LOG" "$MARK"; [ -n "$TICKET" ] && rm -rf "$TICKET"; if [ "$(cat "$LOCK/pid" 2>/dev/null)" = "$$" ] || [ "$(head -1 "$LOCK/owner.pid" 2>/dev/null)" = "pid=$$" ]; then rm -f "$LOCK/owner.pid" "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; fi; exit $rc; }; trap cleanup EXIT INT TERM; mkdir -p "$QDIR"; TICKET="$QDIR/$(printf '%020d-%d' "$(date +%s)" "$$")"; mkdir "$TICKET" || { echo TICKET_FAIL; exit 98; }; got=0; waited=0; while [ "$waited" -lt 300 ]; do first=$(ls -1 "$QDIR" 2>/dev/null | sort | head -1); if [ "$first" = "$(basename "$TICKET")" ] && mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; sleep 5; waited=$((waited+5)); done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT_5MIN_REPORT_PROXY; exit 97; }; printf "pid=%s\ncmd=%s\nstarted=%s\neta=%s\n" "$$" "M26 red startup_finalize_recovery (touch->test PG --ignored)" "$(date -u +%FT%TZ)" "2-5min" > "$LOCK/owner.pid"; echo $$ > "$LOCK/pid"; rm -rf "$TICKET"; TICKET=""; df -h /System/Volumes/Data | tail -1; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo DISK_LT_15GI; exit 98; }; export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/Users/jasxu/Documents/trade_system/target; touch src/lib.rs; touch "$MARK"; perl -e 'alarm shift; exec @ARGV' 1200 env TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test startup_finalize_recovery -- --ignored --test-threads=1 > "$LOG" 2>&1; rc=$?; tail -n 160 "$LOG"; grep -q "Compiling stock_a_spider " "$LOG" || { echo NO_COMPILING_STALE_REDO; exit 96; }; (find "$CARGO_TARGET_DIR/debug/build/stock_a_spider" -path "*/out/libstock_a_spider-*.rlib" -newer "$MARK" -print -quit 2>/dev/null | grep -q . || find "$CARGO_TARGET_DIR/debug/deps" -maxdepth 1 -type f -name "libstock_a_spider-*" -newer "$MARK" -print -quit 2>/dev/null | grep -q .) || { echo ARTIFACT_MTIME_NOT_UPDATED; exit 95; }; echo TEST_EXIT=$rc; exit "$rc"`
- created: 2027-01-02T12:48:27.722Z
- updated: 2027-01-02T12:55:51.453Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| `tests/startup_finalize_recovery.rs`（PG `--ignored`）通过：A 跨分钟边界重启旧 bar 收到 `finalized=true`（`bar_start_ms`/OHLCV/`bar_close_ms` 正确）； | M26-A1 | tests/config_reload.rs, tests/kline_finalize.rs, tests/pipeline_price_validation.rs, tests/price_guard.rs, tests/startup_finalize_recovery.rs, tests/valid_price_helper.rs |
| `tests/valid_price_helper.rs` 通过；`valid_price`/`cn_day_start`/`cn_day_start_for_date` 边界断言全过； | M26-A2 | tests/config_reload.rs, tests/kline_finalize.rs, tests/pipeline_price_validation.rs, tests/price_guard.rs, tests/startup_finalize_recovery.rs, tests/valid_price_helper.rs |
| §4 回归命令 exit 0（fmt + clippy `-D warnings` + `--all-targets` test + PG `startup_finalize_recovery --ignored`）； | M26-A3 | tests/config_reload.rs, tests/kline_finalize.rs, tests/pipeline_price_validation.rs, tests/price_guard.rs, tests/startup_finalize_recovery.rs, tests/valid_price_helper.rs |
| 仅影响文件改动（`git diff --stat`）；不改 DDL/schema/帧格式/SHM 布局/config 结构/CLI/equity/其它仓； | M26-A4 | tests/config_reload.rs, tests/kline_finalize.rs, tests/pipeline_price_validation.rs, tests/price_guard.rs, tests/startup_finalize_recovery.rs, tests/valid_price_helper.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/config_reload.rs | b53593e0cd84ae321696090d57a1b207e6fe92c5591092feae327e2b2b5c5737 |
| tests/kline_finalize.rs | 76a47d2d5b64885a2dd0ad230177a7f47bfff1b22f83fdb9d502a06f6188994d |
| tests/pipeline_price_validation.rs | 097b0b7cef3f842cc510cca0e28ee5c1316ea8d01239a7f0c963b31dcd32d245 |
| tests/price_guard.rs | ce2eba19ee5b33467db08b59a83abd51e84d7dcf505683fd82320f415e75df51 |
| tests/startup_finalize_recovery.rs | 830741aa452af11c9e51427829329c5c2d51b204b7d3752d59fb599857b21aac |
| tests/valid_price_helper.rs | cc9c784cacbf8297f7361e6022978f431dbf2bc674918afe63c13cc6985f1831 |

## 未决问题

- Q-stock_a_spider-M26-001 [answered]: M26 TDD green 实现已完成，两新测试全绿（valid_price_helper 4 passed；startup_finalize_recovery PG --ignored 7 passed），既有 --all-targets 全绿（evidence E10/E11），cargo fmt --check 

## 已接受的变更

### 2027-01-02T12:55:51.452Z by plan@stock_a_spider
- 原因: Q-stock_a_spider-M26-001 答 A：plan 授权 tests/startup_finalize_recovery.rs 文件级 allow(clippy::too_many_arguments)（仅此一行，sha aa5df866…→830741aa…；断言/源码/配置未变）；E12 §4 回归 exit 0，E13/E14 全绿，plan 接受该 drift 并重冻结 handoff。
- 文件: tests/startup_finalize_recovery.rs

