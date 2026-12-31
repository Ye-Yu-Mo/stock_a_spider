# TDD Handoff — M20

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M20
- repo: stock_a_spider
- red evidence: E1
- verify command: `LOCK=/Users/jasxu/Documents/trade_system/.workflow/runtime/tmp/build.lock; got=0; for i in $(seq 1 100); do if mkdir "$LOCK" 2>/dev/null; then got=1; break; fi; if [ -f "$LOCK/pid" ]; then pid=$(cat "$LOCK/pid" 2>/dev/null || true); if [ -n "$pid" ] && ! ps -p "$pid" >/dev/null 2>&1; then rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null; continue; fi; fi; sleep 5; done; [ "$got" = 1 ] || { echo LOCK_TIMEOUT; exit 97; }; echo $$ > "$LOCK/pid"; trap 'rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null' EXIT; avail_kb=$(df -gk /System/Volumes/Data | awk 'NR==2{print $4}'); [ "$avail_kb" -ge 15728640 ] || { echo "df below 15Gi: $avail_kb KiB"; exit 96; }; export CARGO_NET_OFFLINE=true; cargo test --locked --test eastmoney_concurrency`
- created: 2026-12-31T18:27:51.495Z
- updated: 2026-12-31T18:27:51.495Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| 5 标的 × 200ms 延迟经 `FallbackChain(source_timeout_ms=800)` 返回 Ok(5) 且耗时 < 800ms；返回 quote 与请求顺序/价格逐项对应。 | M20-A1 | tests/eastmoney_concurrency.rs |
| 乱序延迟（300/20/100ms）保序。 | M20-A2 | tests/eastmoney_concurrency.rs |
| 1 个 500 + 1 个 3s 延迟 → < 1s 返回 Err（早退 abort）；1 个 `data:null` + 1 个 3s 延迟 → < 1s 返回 `Unavailable`。 | M20-A3 | tests/eastmoney_concurrency.rs |
| 空请求无 HTTP；单只/混合失败既有语义与测试全绿；未新增依赖（`Cargo.toml`/`Cargo.lock` 未改）。 | M20-A4 | tests/eastmoney_concurrency.rs |
| 模块注释同步；`git diff` 仅影响文件；编辑来源合规（§6.15）。 | M20-A5 | tests/eastmoney_concurrency.rs |
| 回归命令 exit 0；`scope_check(M20)` PASS；不 push。 | M20-A6 | tests/eastmoney_concurrency.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/eastmoney_concurrency.rs | 3aaaa62f58eb2076ff9d80ab2af60abfdd459985f7384c2f45998bdbcef599a8 |

## 未决问题

- (none)

## 已接受的变更

- (none)
