# TDD Handoff — M18

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M18
- repo: stock_a_spider
- red evidence: E2
- verify command: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test cargo test -p stock_a_spider --locked --test pipeline_price_validation -- --ignored --test-threads=1`
- created: 2026-12-31T19:41:21.303Z
- updated: 2026-12-31T19:41:21.303Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| price=0 / 负数 / NaN / None 样本不建 bar、不改已有 bar、不 rollover、不 panic。 | M18-A1 | tests/pipeline_price_validation.rs, tests/price_guard.rs |
| pipeline 零价标的 `stats.stale+=1`，无 quote/tick/bar 帧、无 PG 行、不推进 serial/volume；同轮有效标的照常；全零价周期 `quotes==0`。 | M18-A2 | tests/pipeline_price_validation.rs, tests/price_guard.rs |
| 零价样本后有效样本正常建/收 bar，数值不含 0 污染。 | M18-A3 | tests/pipeline_price_validation.rs, tests/price_guard.rs |
| `LAST_MISSING` 对 price 缺失/非有限/≤0 置位，有效正价不置位。 | M18-A4 | tests/pipeline_price_validation.rs, tests/price_guard.rs |
| 停牌 `parse_f64` 既有测试全绿；日期 stale 语义不变；`CycleStats` 字段不变；`git diff` 仅影响文件；编辑来源合规（§6.15）。 | M18-A5 | tests/pipeline_price_validation.rs, tests/price_guard.rs |
| 回归命令 exit 0（含 PG 测试本地实跑证据）；`scope_check(M18)` PASS；不 push。 | M18-A6 | tests/pipeline_price_validation.rs, tests/price_guard.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/pipeline_price_validation.rs | 097b0b7cef3f842cc510cca0e28ee5c1316ea8d01239a7f0c963b31dcd32d245 |
| tests/price_guard.rs | ce2eba19ee5b33467db08b59a83abd51e84d7dcf505683fd82320f415e75df51 |

## 未决问题

- (none)

## 已接受的变更

- (none)
