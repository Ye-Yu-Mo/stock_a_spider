# TDD Handoff — M7

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M7
- repo: stock_a_spider
- red evidence: E1
- verify command: `python3 -m unittest discover -s tests/python -p 'test_*.py' -v`
- created: 2026-12-15T10:05:29.301Z
- updated: 2026-12-15T10:05:29.301Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| recorder 可从 SHM quote 环（含 `symbol_id=0` fallback）读取增量并写 zstd Parquet（列/五档/定点正确，duckdb 读回一致）。 | M7-A1 | tests/python/test_trade_cn_book_recorder.py |
| 每日目录 `part-*.parquet` + `manifest.json`（rows/sha256/范围/symbols/schema）+ `_SUCCESS`（最后写，含 manifest sha）； | M7-A2 | tests/python/test_trade_cn_book_recorder.py |
| 配置 JSON + 热更新（非法保留旧值+告警）；保留默认 30 天且只删 `_SUCCESS` 过期日；无网络/无端口/无 PG 写。 | M7-A3 | tests/python/test_trade_cn_book_recorder.py |
| `docs/a-online-recording.md` 含字段/路径/体积估算/保留/运行方式/与 PG+日导口径对齐； | M7-A4 | tests/python/test_trade_cn_book_recorder.py |
| CI Python 步骤安装 duckdb 并跑 pytest/unittest 全绿；`scope_check(M7)` PASS；未改 M6 文件/未部署/未联网。 | M7-A5 | tests/python/test_trade_cn_book_recorder.py |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/python/test_trade_cn_book_recorder.py | 614afe84b46133af3f1893e9ce119ea0f9a0c5a47cb225621160ddb52cac2e3d |

## 未决问题

- (none)

## 已接受的变更

- (none)
