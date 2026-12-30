# TDD Handoff — M12

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M12
- repo: stock_a_spider
- red evidence: E1
- verify command: `python3 -m unittest discover -s tests/python -p 'test_*.py' -v`
- created: 2026-12-30T13:08:25.286Z
- updated: 2026-12-30T13:08:25.286Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| `docs/equity-daily-env-schema.md` 含：现状实测、S1/S2/S3 键方案（推荐 S1 防跨环境覆盖理由）、env 账户映射与 | M12-A1 | tests/python/test_equity_contract.py |
| T9 red tests（`tests/python/test_equity_contract.py`）+ T10 实现（`python/equity_contract.py` + | M12-A2 | tests/python/test_equity_contract.py |
| T2 ops 只读抽取配置与基线；T3/T4 与 M283/M284/M95 双向确认；T5 ops 迁移执行与只读复核； | M12-A3 | tests/python/test_equity_contract.py |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/python/test_equity_contract.py | a331d6d57cf2821867b4f676e63bea4cfc5262b8dee60be8e938826ef8172c89 |

## 未决问题

- (none)

## 已接受的变更

- (none)
