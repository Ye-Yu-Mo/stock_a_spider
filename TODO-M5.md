---
sha: 9b806ac811c7b44c20d6e111c438f3e6ab19282f
status: accepted
tdd: true
phase: P3
---

# TODO-M5: Track C——A 股统一帧编解码 + 本地 SHM 分发库（Rust API / Python client）

> 对应 PLAN：`PLAN.md` § M5（v0.5，2026-12-15）　状态：待实现　事实基准：2026-12-15
> 依据：`docs/a-online-track-c.md` §3、`docs/a-online-frame-contract.md`（main 签核 + quant-core 2026-12-15 确认）、
> `quant-core/docs/{qc-dist,qc-dist-phase2,market-shm}.md`、`quant-core/crates/qc-market-fwd/{src,python}/**`（仅对齐契约/布局，不引 crate 依赖）。
> 执行者：test（red）→ todo（green）→ test（verify）　验收：plan
>
> **只代码+测试+文档；不部署、不改 cron、不 ssh/不动线上、不接外部网络**（测试全 tmp 目录/内存/本机）。
> 边界：本 M 只交付 **library + client**（不改 `main.rs`/`pipeline.rs`/`db.rs`/`push.rs`，不启停真实服务）；M6/M7 接入。

## 0. 边界

- **做什么**：
  - **T1 `src/frame.rs`**：A 股统一帧（qc-dist 43B 大端信封 + prost payload，schema=1，定点 `i64×1e8`）：
    - 常量：`MAGIC=0x514D5A4D`、`VERSION=1`、`SCHEMA_VERSION=1`、`HEADER_LEN=43`、`MAX_PAYLOAD_LEN=1<<20`；flags
      bit0 snapshot/bit1 last_in_batch/bit2 has_gap_start；
    - `Kind`: Quote=6、Tick=7、Bar=8（未知 kind 解码拒绝 `bad_kind`）；`FrameHeader`/`Frame`；
    - prost 消息（字段号按 `a-online-frame-contract.md` §2/§3，**与 quant-core 确认版一致**）：
      `Quote`（1 symbol/2 last_e8/3 open_e8/4 high_e8/5 low_e8/6 bid_e8/7 ask_e8/8 bid_qty/9 ask_qty/
      10 total_vol/11 total_amount_e8/12 prev_close_e8/13 market/14 flags/15 in_vol/16 out_vol/
      17 repeated Level bids/18 repeated Level asks）、`Level{1 price_e8,2 volume}`、
      `Tick`（1 symbol/2 price_e8/3 volume/4 side/5 trade_ts_ms/6 serial）、
      `Bar`（1 symbol/2 open_e8/3 high_e8/4 low_e8/5 close_e8/6 volume/7 total_amount_e8/
      8 period [1=1m,2=5m,6=1d]/9 bar_start_ms/10 bar_close_ms/11 finalized/12 prev_close_e8/13 trades）；
    - 编码：header 大端（偏移按契约）+ payload；`crc32c` 覆盖 `header[0..39]+payload`；
    - 解码校验顺序：magic → version → kind → schema_version → payload_len(≤1MiB 且与实际长度一致) → crc32c → protobuf；
      错误分类 `bad_magic/bad_version/bad_kind/bad_schema/bad_len/bad_crc/bad_payload`（错误带 offset），不 panic；
    - canonical symbol：`SSE:<6位>`/`SZSE:<6位>`（按 5/6→SSE、0/1/2/3→SZSE；其他返回错误/预留 BSE）；
      `parse_canonical_symbol`；payload.symbol 与 topic/符号串一致性校验辅助（`validate_symbol_matches_topic`）；
    - `StreamKey`（`SymbolId(u16)` / `Topic(String)`）与 `SeqTracker`（First/InOrder/Duplicate/Backwards/Gap{from,to}），
      seq/gap 键：id≠0→(kind,id)，id=0→(kind,canonical topic)；不含 ZMQ，仅纯逻辑。
  - **T2 `src/symbol_table.rs`**：`trade-cn-symbols.json`（v1）：`{"version":1,"symbols":{"1":"SSE:560010",...}}`；
    parse/to_json 确定性；校验 id≠0/唯一/非空/重复名拒绝；`save_atomic`（tmp+rename，0600，返回文件 bytes SHA-256 前 8 字节 BE u64）；
    `resolve_or_fallback(canonical) -> (u16, bool)`：命中返回 id，未命中返回 `(0, true)`（**symbol_id=0 哨兵不分配**，不丢帧）；
    `add`/`ensure` append-only（不复用、超过 u16 拒绝）；`SymbolRegistry` 合并 watchlist 与既有表。
  - **T3 `src/shm.rs`**：布局与 `quant-core/docs/market-shm.md` §1–§3 / quant-core 2026-12-15 确认**逐字节一致**：
    - 根默认 `/dev/shm/trade-cn`（无 `/dev/shm` 时回退 `$TMPDIR/trade-cn`，可显式覆盖）；文件
      `trade-cn-quote.shm`/`trade-cn-tick.shm`/`trade-cn-bar.shm` + `trade-cn-symbols.json`；目录 0700/文件 0600；
    - 64B 头（BE）：`QMSM`/version=1/kind(6/7/8)/header_len=64/slot_count(2^n, 默认 4096)/slot_size(默认 2048)/
      epoch/write_count/dropped/symbols_sha/reserved 16B=0；
    - 槽 `64 + idx*(16+slot_size)`：seqlock(u64, 偶稳奇写) / len(u32, 0=空) / crc32c(u32，**仅 frame[0..len]**) / frame 字节；
      未用字节 0；
    - `ShmWriter::create`：匹配既有几何 → 保留槽内容/write_count、normalise 奇数 seqlock、epoch+1 原地写；不匹配 → 临时文件+rename 重建；
      `write_frame`：`len>slot_size` 丢弃+`dropped+=1`；否则 seqlock 奇→写 len/crc/frame→偶；`write_count+=1`（slot 取写前值）；
      `set_symbols_sha`；`sync`；**不引 unsafe/mmap**（`std::os::unix::fs::FileExt` pread/pwrite）；
    - `ShmReader::open(root, kind)`：校验 magic/version/kind/header_len/geometry/长度；`header()/epoch()/write_count()/dropped()/symbols_sha()`；
      `latest(symbol_id)`、`latest_by_symbol(&str)`（id=0 fallback 按 payload.symbol 匹配）、
      `read_since(seq, StreamKey) -> ReadOutcome::{Empty,Frames,Overwritten{lost:Vec<Gap>,frames}}`（多段 gap、不补 0、
      epoch 变 → `Stale{opened,current}`）；`retained_frames() -> Vec<Frame>`（M7 录制器/运维扫描 fallback topic 用）；
      slot 校验 seqlock 双读 + crc + `Frame::decode` + kind 匹配；
    - 默认 kind 映射、文件命名/校验错误类型。
  - **T4 `python/trade_cn_shm.py`**（仅 stdlib：mmap/struct/json/crc32c 表/最小 protobuf varint 解码）：
    `ShmReader`（header/epoch/write_count/latest/latest_by_symbol/read_since/iter_from/retained_frames/stream_keys）、`crc32c`、`decode_frame`
    （解 Quote/Tick/Bar 字段，含 5 档 levels/serial/finalized）；CLI `--selftest <root>`、`--dump <root> <kind>`、
    `--tail`；损坏/截断/坏 crc 明确报错（非零）；`symbol_id=0` 按 payload symbol 分桶。
  - **T5 测试/向量**：
    - Rust：`tests/frame_contract.rs`（信封字节偏移/端序/CRC、坏帧分类、Quote/Tick/Bar 编解码往返、Levels、
      fallback/StreamKey/SeqTracker、确定性、fixed bytes 向量）；`tests/shm_ring.rs`（头/槽布局字节、roundtrip、环绕、
      overwritten/gap、epoch 重启、dropped 超长、坏 crc 拒绝、seqlock 并发压力、symbol table/fallback、Stale）；
      `tests/python_shm_client.rs`（Rust 写 tmp shm → 调 `python3 python/trade_cn_shm.py --selftest` 读回一致）；
      `tests/fixtures/trade_cn_vectors.json`（冻结的帧/头/槽字节测试向量，与 quant-core 共享复核）；
      `tests/python/test_trade_cn_shm.py`（Python reader 的 unittest：纯 stdlib）。
    - 文档：`docs/a-online-client.md`（Rust/Python API 与示例、消费者接法、禁网络/只读约定）；
      `docs/a-online-frame-contract.md` 补「实现确认/测试向量」小节；README/CHANGELOG 升版本（0.6.0）。
- **不做什么**：不改 `src/main.rs`/`src/pipeline.rs`/`src/db.rs`/`src/push.rs`/`src/config.rs`（M6）；不改 broker/THS/真钱/EC；
  不部署/不改 cron/不 ssh；不引入与 quant-core 的 crate 依赖；不实现 M7 录制脚本。
- **禁止改动**：`docs/a-online-inventory.md`、`docs/a-online-track-c.md`、`migrations/**`、`deploy/**`、其它仓、M1–M4 证据。

### 0.1 影响文件

- **影响文件**:
  - `Cargo.toml`
  - `Cargo.lock`
  - `CHANGELOG.md`
  - `README.md`
  - `src/lib.rs`
  - `src/frame.rs`
  - `src/shm.rs`
  - `src/symbol_table.rs`
  - `python/trade_cn_shm.py`
  - `tests/frame_contract.rs`
  - `tests/shm_ring.rs`
  - `tests/python_shm_client.rs`
  - `tests/python/test_trade_cn_shm.py`
  - `tests/fixtures/trade_cn_vectors.json`
  - `docs/a-online-client.md`
  - `docs/a-online-frame-contract.md`
  - `.github/workflows/ci.yml`

## 1. 任务要点（red → green）

- **red 先行**：test 先写上述测试（按契约字段号/字节布局/错误分类断言）→ 运行应失败（缺模块/未实现）；
  记录 red 证据后再交 todo green。
- **契约对齐**：字段号/类型/顺序严格按 `docs/a-online-frame-contract.md`（quant-core 2026-12-15 已确认）；
  `Bar.finalized=true` 后 producer 不得再发（本 M 只做 codec，语义留 M6）；`in_vol+out_vol=total_vol` 由 fixture 锁。
- **SHM 字节对拍**：与 `quant-core/docs/market-shm.md` 逐字段；`crc32c` **只覆盖 frame[0..len]**；`reserved` 16B 全 0；
  `symbols_sha`=文件 bytes SHA-256 前 8 字节 BE；`slot=write_count%slot_count`（写前计数）；epoch 重启 +1；
  槽/头字节向量写入 `tests/fixtures/trade_cn_vectors.json` 供 quant-core 复核。
- **fallback**：未知/表外 symbol 不丢帧：`symbol_id=0` + canonical 字符串；`StreamKey::Topic` 分桶 seq；
  reader `latest_by_symbol`/`read_since(StreamKey::Topic)` 支持；`symbol_id=0` 不分配。
- **依赖**：`crc32c = "0.6"`、`sha2 = "0.10"`（纯 Rust）；不新增 unsafe；workspace/clippy/fmt 干净。
- **Python client**：仅 stdlib；字段解码用 varint/wire 手写；CLI selftest 必须能读 Rust 写的环并校验 CRC/seqlock；
  测试由 CI 的 Python 步骤运行（`python3 -m unittest discover -s tests/python`）。

## 2. 测试计划

- **测试命令**：`cargo test --locked --all-targets`
- **回归命令**：`cargo test --locked --all-targets`
- 额外：`cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、
  `python3 -m unittest discover -s tests/python -p 'test_*.py' -v`
- 回归：既有 80 tests + postgres integration tests（本 M 不改 DB/pipeline 行为，应保持绿）；`cargo package --locked`。
- Q-001 记录（2026-12-15 plan 答 A）：red 测试两处自身缺陷经批准修正——`tests/frame_contract.rs` `raw_frame` CRC 覆盖
  `header[0..39]+payload`（坏 protobuf 走 `bad_payload`）；`tests/shm_ring.rs:762` 加 `#[allow(clippy::type_complexity)]`；
  断言/实现 CRC 严格性未变，hash drift 已由 handoff_note 接受。

## 3. 验收标准

- [x] `frame.rs`：43B 信封/CRC/字段号/端序/确定性/坏帧分类全部与契约一致；canonical symbol 与 StreamKey/SeqTracker 正确；
      fallback `symbol_id=0` 路径可用。
- [x] `symbol_table.rs`：JSON v1、append-only/不复用、sha256 前缀、fallback 不分配 0。
- [x] `shm.rs`：头/槽字节逐字段与 market-shm v1 一致（crc 仅 frame、reserved=0、write_count/slot/epoch）；
      writer/reader roundtrip、环绕/Overwritten/Gaps/Stale/坏 crc/dropped/seqlock 压力测试全绿。
- [x] `python/trade_cn_shm.py`：读 Rust 写的环一致（frame 解码/头/CRC/selftest）；stdlib 无第三方依赖。
- [x] 测试向量 `tests/fixtures/trade_cn_vectors.json` 固定字节；`docs/a-online-client.md` 有 Rust/Python 用法；
      版本/CHANGELOG/README 更新；`scope_check(M5)` PASS；未改 M6/M7 文件/未部署/未联网。

## 4. 证据要求

```text
evidence_run(command="cargo fmt --all -- --check")
evidence_run(command="cargo clippy --locked --all-targets -- -D warnings")
evidence_run(command="cargo test --locked --all-targets")
evidence_run(command="python3 -m unittest discover -s tests/python -p 'test_*.py' -v")
evidence_run(command="cargo package --locked --no-verify")
```

## 5. 兼容性与回滚

- 纯新增 library/模块/client；不改运行路径；旧行为不受影响；`git revert` 回滚。部署随 M6/M7 由 ops 执行（本 M 不部署）。

## 6. 提交与交付

- lane：`a-online-frame`（M5）；test red → todo green → test verify → plan accept → commit_request。
- 合并后：M6（fetcher 接入/停旧路径）与 M7（5 档录制/runbook）可并行 lane；M5 API 稳定后不再改名。

## 验收记录

- 2026-12-15T09:53:56.590Z **通过** by plan — head 9b806ac8 (dirty)
  - 依据: rm -rf target/package-check && mkdir -p target/package-check && tar -cf - --exclude=./target --exclude=./.git --exclude=./.mcp.json . | tar -xf - -C target/package-check && cd target/package-check && CARGO_NET_OFFLINE=true cargo package --locked --no-verify (exit 0)
  - 说明: plan 验收 M5：verify 证据 E8–E13 全绿（fmt/clippy/test/python 12 tests/干净副本 package），scope_check PASS，契约/向量/Q-001 测试修正符合；接受并请 todo 走 commit_request。证据见 docs/evidence/M5.jsonl。

