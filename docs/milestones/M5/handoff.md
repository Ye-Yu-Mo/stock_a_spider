# TDD Handoff — M5

> 机器生成：mpt-workflow。red 阶段固定测试文件 hash；green/verify 交接时校验。

- milestone: M5
- repo: stock_a_spider
- red evidence: E2
- verify command: `python3 -m unittest discover -s tests/python -p 'test_*.py' -v`
- created: 2026-12-15T09:34:44.899Z
- updated: 2026-12-15T09:52:35.699Z

## 验收项 → 测试

| 验收项 | test id | 测试文件 |
|---|---|---|
| `frame.rs`：43B 信封/CRC/字段号/端序/确定性/坏帧分类全部与契约一致；canonical symbol 与 StreamKey/SeqTracker 正确； | M5-A1 | tests/fixtures/trade_cn_vectors.json, tests/frame_contract.rs, tests/python/test_trade_cn_shm.py, tests/python_shm_client.rs, tests/shm_ring.rs |
| `symbol_table.rs`：JSON v1、append-only/不复用、sha256 前缀、fallback 不分配 0。 | M5-A2 | tests/fixtures/trade_cn_vectors.json, tests/frame_contract.rs, tests/python/test_trade_cn_shm.py, tests/python_shm_client.rs, tests/shm_ring.rs |
| `shm.rs`：头/槽字节逐字段与 market-shm v1 一致（crc 仅 frame、reserved=0、write_count/slot/epoch）； | M5-A3 | tests/fixtures/trade_cn_vectors.json, tests/frame_contract.rs, tests/python/test_trade_cn_shm.py, tests/python_shm_client.rs, tests/shm_ring.rs |
| `python/trade_cn_shm.py`：读 Rust 写的环一致（frame 解码/头/CRC/selftest）；stdlib 无第三方依赖。 | M5-A4 | tests/fixtures/trade_cn_vectors.json, tests/frame_contract.rs, tests/python/test_trade_cn_shm.py, tests/python_shm_client.rs, tests/shm_ring.rs |
| 测试向量 `tests/fixtures/trade_cn_vectors.json` 固定字节；`docs/a-online-client.md` 有 Rust/Python 用法； | M5-A5 | tests/fixtures/trade_cn_vectors.json, tests/frame_contract.rs, tests/python/test_trade_cn_shm.py, tests/python_shm_client.rs, tests/shm_ring.rs |

## 测试文件

| 路径 | sha256 |
|---|---|
| tests/fixtures/trade_cn_vectors.json | da1181122cdb26688856eef9671f6dd08fa4baf3c9b0cb160407c7eb5c193c76 |
| tests/frame_contract.rs | b6e4151978e5c5499c6d6cfccaf432a22538e76bef6b50f01b6c13fab116802a |
| tests/python/test_trade_cn_shm.py | 0d780af2cf6302fde406a30bc7158c209ec6b254035c07adebe2867c4cc29815 |
| tests/python_shm_client.rs | 5c3a16ecd35d21842a34002bb1d15f81901e773d3d56f826c20dc8953dd2a492 |
| tests/shm_ring.rs | 3659ea3bc246daa3dbc5a54d50bcef9d7c29ce94cd3f6e2ff26741a17a607e67 |

## 未决问题

- (none)

## 已接受的变更

### 2026-12-15T09:52:35.698Z by plan@stock_a_spider
- 原因: Q-stock_a_spider-M5-001（plan 2026-12-15 答 A）：red 冻结测试自身两处缺陷的测试修正——tests/frame_contract.rs raw_frame 改为 CRC32C 覆盖 header[0..39]+payload（修正坏 protobuf 用例误走 bad_crc；断言预期不变）；tests/shm_ring.rs:762 加 #[allow(clippy::type_complexity)] 消除 clippy（断言不变）。实现/契约严格 CRC 未放宽。
- 文件: tests/frame_contract.rs, tests/shm_ring.rs

