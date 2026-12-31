# A 股在线统一帧 / 本地 SHM 客户端使用说明（M5）

> **last_verified: 2026-12-31**（M15 docs 真源收口：仅头部标注与索引核对；正文未改，M5 版）
>
> 对应：`docs/a-online-frame-contract.md`（schema=1，main + quant-core 2026-12-15 确认版）、
> `quant-core/docs/market-shm.md` §1–§3（SHM v1）。实现：`src/frame.rs`、`src/symbol_table.rs`、
> `src/shm.rs`、`python/trade_cn_shm.py`。测试向量：`tests/fixtures/trade_cn_vectors.json`。
>
> 本 M 只交付 **library + 客户端**：不改运行路径、不启停服务、不部署、不联网。
> 消费者只**读** SHM；唯一写者是 `stock_a_spider` fetcher（M6 接入）。

## 1. Rust API

`use stock_a_spider::{frame, shm, symbol_table};`

### 1.1 统一帧（`stock_a_spider::frame`）

帧 = 43 字节大端信封 + protobuf payload（`schema_version = 1`，`i64 × 1e8` 定点）：

```rust
use prost::Message as _;
use stock_a_spider::frame::{
    self, Bar, Frame, FrameHeader, Kind, Level, Quote, SeqStep, SeqTracker, StreamKey, Tick,
    canonical_symbol, parse_canonical_symbol, stream_key, validate_symbol_matches_topic,
};

// 6 位代码 → canonical symbol（5/6 → SSE；0/1/2/3 → SZSE）
let canonical = canonical_symbol("560010").unwrap(); // "SSE:560010"
let parsed = parse_canonical_symbol(&canonical).unwrap(); // market=3, code="560010"
validate_symbol_matches_topic(&canonical, "quote/SSE:560010").unwrap();

let quote = Quote {
    symbol: canonical.clone(),
    last_e8: 1_234_567_890,
    market: 3,
    in_vol: 40_000,
    out_vol: 60_000,
    bids: vec![Level { price_e8: 1_234_500_000, volume: 300 }],
    asks: vec![],
    ..Default::default()
};
let payload = quote.encode_to_vec();
let payload_len = payload.len() as u32;
let header = FrameHeader::new(
    Kind::Quote,
    frame::flags::SNAPSHOT, // bit0 snapshot / bit1 last_in_batch / bit2 has_gap_start
    42,                     // seq：按 (kind, canonical symbol) 递增，从 1 开始（同 epoch）
    1_765_800_000_123,      // ts_exchange_ms
    1_765_800_000_456,      // ts_recv_ms
    1,                      // symbol_id（0 = fallback 哨兵）
    payload_len,
);
let frame = Frame::new(header, payload).unwrap();
let bytes = frame.encode().unwrap();          // 确定性编码；CRC32C 覆盖 header[0..39]+payload
let decoded = Frame::decode(&bytes).unwrap(); // 校验顺序见下
assert_eq!(decoded.header, frame.header);
```

- 常量：`MAGIC = 0x514D5A4D`、`VERSION = 1`、`SCHEMA_VERSION = 1`、`HEADER_LEN = 43`、
  `MAX_PAYLOAD_LEN = 1 << 20`。
- `Kind`：`Quote = 6`、`Tick = 7`、`Bar = 8`；`Kind::from_u8` 对未知值返回 `None`。
- prost 消息：`Quote`（tag 1–18，含 `Level` 17 `bids` / 18 `asks`、15 `in_vol` / 16 `out_vol`）、
  `Tick`（tag 1–6，含 6 `serial`）、`Bar`（tag 1–13，含 8 `period`、11 `finalized`）。
- `Frame::decode` 校验顺序：长度 → `magic` → `version` → `kind` → `schema_version` →
  `payload_len`（≤ 1 MiB 且与实际长度一致）→ `crc32c` → protobuf。失败返回
  `FrameError`（`code()` 为 `bad_magic`/`bad_version`/`bad_kind`/`bad_schema`/`bad_len`/
  `bad_crc`/`bad_payload`，`offset()` 给出字节偏移），不 panic。
- canonical symbol：`SSE:<6位>`（5/6 开头）、`SZSE:<6位>`（0/1/2/3 开头）；其他拒绝
  （`bad_symbol`，BSE 预留）。
- 流键与 seq 跟踪：
  ```rust
  let key = stream_key(Kind::Quote, 1, "SSE:560010");        // StreamKey::SymbolId(1)
  let fb = stream_key(Kind::Quote, 0, "SSE:510300");          // StreamKey::Topic("quote/SSE:510300")
  let mut tracker = SeqTracker::new();
  assert_eq!(tracker.observe(1), SeqStep::First(1));
  assert_eq!(tracker.observe(2), SeqStep::InOrder(2));
  let step = tracker.observe(5); // SeqStep::Gap { from: 3, to: 4 }
  ```

### 1.2 符号表（`stock_a_spider::symbol_table`）

`trade-cn-symbols.json` v1：`{"version":1,"symbols":{"1":"SSE:560010",...}}`。

```rust
use stock_a_spider::symbol_table::{SymbolRegistry, SymbolTable};

let mut table = SymbolTable::parse(
    r#"{"version":1,"symbols":{"1":"SSE:560010","2":"SZSE:000001"}}"#,
).unwrap();
assert_eq!(table.resolve_or_fallback("SSE:560010"), (1, false));
assert_eq!(table.resolve_or_fallback("SSE:510300"), (0, true)); // fallback 不分配 0

let sha = table.save_atomic(std::path::Path::new("trade-cn-symbols.json")).unwrap();
// sha = 文件 bytes 的 SHA-256 前 8 字节（大端 u64），写入 SHM 头 symbols_sha

let mut registry = SymbolRegistry::new(table);
let changed = registry
    .merge_watchlist(&["SSE:560010".into(), "SSE:510300".into()])
    .unwrap(); // 已有 id 不变；新代码 append max(id)+1；移除不复用
```

- id ≠ 0、唯一、非空、不重名；`add`/`ensure` append-only（不复用空洞、超过 u16 拒绝）。
- `save_atomic`：同目录临时文件 + rename，权限 0600，失败清理临时文件。

### 1.3 SHM ring（`stock_a_spider::shm`）

布局与 `quant-core/docs/market-shm.md` §1–§3 逐字节一致：

- 根：`default_root()` → `TRADE_CN_SHM_ROOT` → `/dev/shm/trade-cn`（存在 `/dev/shm` 时）
  → `$TMPDIR/trade-cn`（macOS/无 `/dev/shm` 回退）；目录 0700、文件 0600。
- 文件：`trade-cn-quote.shm` / `trade-cn-tick.shm` / `trade-cn-bar.shm`；
  符号表 `trade-cn-symbols.json`（与 qc-market-fwd 的 `qc-market-*` 不共名/不共 root）。
- 64B 头（大端）：`QMSM`、`version=1`、`kind`、`header_len=64`、`slot_count`（2^n，默认 4096）、
  `slot_size`（默认 2048）、`epoch`、`write_count`、`dropped`、`symbols_sha`、`reserved` 16B=0。
- 槽：偏移 `64 + index * (16 + slot_size)`；`seqlock u64`（偶稳奇写）/ `len u32`（0=空）/
  `crc32c u32`（**仅覆盖 `frame[0..len]`**）/ frame 字节（未用字节 0）。

写者（单写者；实现只用 `FileExt` pread/pwrite，无 unsafe/mmap）：

```rust
use stock_a_spider::frame::Kind;
use stock_a_spider::shm::{ShmWriter, WriteStatus};

let mut writer = ShmWriter::create(root, Kind::Quote, 4096, 2048).unwrap(); // 目录 0700/文件 0600
writer.set_symbols_sha(sha).unwrap();
let status = writer.write_frame(&frame_bytes).unwrap();
assert!(matches!(status, WriteStatus::Written { write_count: 1 }));
writer.sync().unwrap();
```

- `ShmWriter::create`：既有几何匹配 → `epoch+1` 原地写新 header（`write_count`/`dropped`
  归零、`symbols_sha` 保留旧值），再清零全部 `slot_count` 个槽头 16B（seqlock/len/crc=0）；
  旧 epoch 帧不再保留（新 epoch 独占 ring）。不匹配/损坏 → 临时文件 + rename 原子重建
  （`epoch` 仍 +1、计数 0）。
- `write_frame`：`len > slot_size` 丢弃并 `dropped += 1`；否则 seqlock 奇 → 写 len/crc/frame
  （剩余补 0）→ 偶，槽索引取写前 `write_count % slot_count`，随后 `write_count += 1`。

读者（只读、可多读者）：

```rust
use stock_a_spider::frame::{Kind, StreamKey};
use stock_a_spider::shm::{ReadOutcome, ShmError, ShmReader};

let reader = ShmReader::open(root, Kind::Quote).unwrap();
let header = reader.header().unwrap();
let latest = reader.latest(1).unwrap();                    // Option<Frame>，按 symbol_id
let fb = reader.latest_by_symbol("SSE:510300").unwrap();   // 含 symbol_id=0 fallback
let all = reader.retained_frames().unwrap();               // 保留窗口内有效帧（旧→新）

match reader.read_since(42, StreamKey::SymbolId(1)).unwrap() {
    ReadOutcome::Empty => {}
    ReadOutcome::Frames(frames) => { /* 连续增量 */ }
    ReadOutcome::Overwritten { lost, frames } => {
        // lost: Vec<Gap{from,to}>（多段、不补 0），慢读/覆盖/seq 缺口都在这里
    }
}
// fallback 流必须用 topic 键（不把所有 id=0 混桶）
let topic = StreamKey::Topic("quote/SSE:510300".into());
let _ = reader.read_since(0, topic).unwrap();
```

- 读取校验：seqlock 双读（不稳定返回 `ShmError::Unstable`，调用方可重试）+ CRC32C +
  `Frame::decode` + kind 匹配；坏 CRC 返回 `ShmError::BadCrc`（错误串含 `crc`），
  不静默返回坏数据。
- `ShmReader::open` 校验 magic/version/kind/`header_len`/geometry/文件长度，不满足直接报错；
  更高 version 拒绝。
- **epoch 变化**：writer 重启（或 `shm.enabled` 热切换重新开启）后 `epoch+1` 且清环；
  `seq` 是 epoch 作用域（每 epoch 每流从 1 起，cursor 仅在同一 epoch 内有效）。
  旧 reader 的任何数据读取返回 `ShmError::Stale { opened, current }`，调用方应重新 `open`
  并把本地 seq cursor 清零（`read_since(0, ..)`），不得沿用旧 epoch 的 cursor。
- `read_since(seq, StreamKey::Topic(..))` 只匹配 `symbol_id=0` 且 `payload.symbol` 等于 topic
  后缀的帧；interned `SymbolId(id)` 不会混入 fallback 帧。
- 保留窗口帧按写入时间从旧到新；环绕后仅保留最后 `slot_count` 帧，更早的通过 `lost` 报告。

## 2. Python 客户端（仅 stdlib）

`python/trade_cn_shm.py` 仅依赖标准库（`mmap`/`struct`/`json`/`hashlib` + 最小 protobuf
varint 解码），只读打开 SHM；不联网、不写 SHM 文件。

```python
import sys
sys.path.insert(0, "python")
import trade_cn_shm as client

raw = open("frame.bin", "rb").read()
decoded = client.decode_frame(raw)      # {"len", "header": {...}, "payload": {...}}
print(client.crc32c(b"123456789"))      # 0xE3069283

with client.ShmReader("/dev/shm/trade-cn", "quote") as reader:
    print(reader.header())              # kind/version/epoch/write_count/dropped/slot_count/slot_size/symbols_sha
    print(reader.epoch, reader.write_count)
    latest = reader.latest(1)           # symbol_id=1 的最新帧（dict）或 None
    fb = reader.latest_by_symbol("SSE:510300")
    keys = reader.stream_keys()         # ["symbol_id:1", "topic:quote/SSE:510300", ...]
    window = reader.read_since(42, 1)   # {"epoch", "lost": [{"from","to"}], "frames": [...]}
    fb_window = reader.read_since(0, 0, symbol="SSE:510300")  # id=0 必须给 symbol
    same = reader.iter_from(42, 1)      # 同 read_since
    frames = reader.retained_frames()   # 保留窗口内有效帧（旧→新，dict 列表）
```

CLI：

```bash
# 自检：读所有已存在的 ring，校验头/槽/CRC/symbols_sha；打印 JSON 报告；失败退出码非 0
python3 python/trade_cn_shm.py --selftest /dev/shm/trade-cn

# 打印解码后的 header + 保留帧（JSON）
python3 python/trade_cn_shm.py --dump /dev/shm/trade-cn quote

# 逐行输出 JSON 帧（先输出保留帧，再跟随新写入）
python3 python/trade_cn_shm.py --tail /dev/shm/trade-cn quote
```

- `symbol_id=0` fallback 帧按 `payload.symbol` 分桶（`latest_by_symbol`/`read_since(...,
  0, symbol=...)`/`stream_keys`），不会与其他 id=0 标的混用；`read_since(seq, 0)` 缺少
  `symbol` 抛 `ValueError`。
- 损坏/截断/坏 CRC/不支持的 version/magic 抛 `ShmError`；`--selftest` 失败时退出码非 0 且
  `errors` 包含原因（如 `crc`/`symbols_sha`）。
- 解码输出显式包含默认零值字段（`side=0`、`trades=0`、`finalized=false`、空 `bids/asks`），
  与 Rust 反序列化语义一致。

## 3. 消费者接法建议

1. 订阅/启动时 `ShmReader::open(root, kind)`（Python `ShmReader(root, kind)`）；保存
   `opened_epoch` 与每个流的 `last_seq`。
2. 低延迟“看最新”场景（console 实时价、factor_maker 选取）用 `latest` / `latest_by_symbol`，
   或按 `read_since` 增量消费。
3. 增量消费按 `StreamKey` 分桶：interned 符号用 `SymbolId(id)`；`symbol_id=0` 用
   `Topic("<kind>/<canonical>")`。`lost` 只报告缺口、不补 0；seq 非单调（duplicate/backwards）
   丢弃并计数（可复用 Rust `SeqTracker`）。
4. `ShmError::Stale` → 重新 `open`、清空 `last_seq`（cursor 置 0）后 `read_since(0, ..)`；
   `Unstable` → 重试当前读取；
   `BadCrc`/坏帧 → 记录并跳过/告警，不静默读取。
5. 符号表未命中时可按 `payload.symbol` 键控并计数 fallback（`symbol_id=0` 不分配）；
   新标的由 writer 在启动/热更新 watchlist 时 append 到 `trade-cn-symbols.json` 并更新
   `symbols_sha`。
6. 历史窗口/图表/研究仍走 PG 7 天热库；SHM 只承载最新/增量。

## 4. 约束与验证

- 不联网、不部署、不启停服务；Rust 侧无 `unsafe`、无 mmap（`FileExt` pread/pwrite），
  Python 侧仅 stdlib 只读 `mmap`。
- 不引入与 `quant-core` 的 Rust crate 依赖；共享 contracts + `tests/fixtures/trade_cn_vectors.json`。
- 不在本 M 改 `src/main.rs`/`src/pipeline.rs`/`src/db.rs`/`src/push.rs`/`src/config.rs`（M6）。
- 验证命令：
  ```bash
  cargo fmt --all -- --check
  cargo clippy --locked --all-targets -- -D warnings
  cargo test --locked --all-targets
  python3 -m unittest discover -s tests/python -p 'test_*.py' -v
  cargo package --locked --no-verify
  ```
