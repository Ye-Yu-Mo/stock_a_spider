//! A 股在线统一帧编解码（M5）。
//!
//! 契约见 `docs/a-online-frame-contract.md`（main + quant-core 2026-12-15 确认版）：
//! 43 字节大端信封 + protobuf payload，`schema_version = 1`，定点 `i64 × 1e8`。
//! CRC32C（Castagnoli）覆盖 `header[0..39] + payload`。
//!
//! 本模块是纯编解码/纯逻辑，不含 I/O、不接网络、不含 ZMQ。

use std::fmt;

use prost::Message as _;

/// 帧信封 magic（"QMZM"，大端 `0x514D5A4D`）。
pub const MAGIC: u32 = 0x514D_5A4D;
/// 帧信封版本。
pub const VERSION: u8 = 1;
/// payload schema 版本（不兼容变更 = 新版本）。
pub const SCHEMA_VERSION: u16 = 1;
/// 信封字节长度。
pub const HEADER_LEN: usize = 43;
/// payload 最大字节数（1 MiB）。
pub const MAX_PAYLOAD_LEN: u32 = 1 << 20;

/// 信封 `flags` 位定义（与 qc-dist 一致）。
pub mod flags {
    /// 快照帧。
    pub const SNAPSHOT: u8 = 1 << 0;
    /// 批次中最后一帧。
    pub const LAST_IN_BATCH: u8 = 1 << 1;
    /// 批次开头存在 gap。
    pub const HAS_GAP_START: u8 = 1 << 2;
}

/// payload 级 `flags` 位定义（与 43B 信封 flags 命名空间独立）。
pub mod payload_flags {
    /// `last_e8` 缺失。
    pub const LAST_MISSING: u32 = 1 << 0;
    /// 买卖一价由中间价回退。
    pub const BID_ASK_FALLBACK_MID: u32 = 1 << 1;
    /// 交易所时间缺失。
    pub const EXCHANGE_TS_MISSING: u32 = 1 << 2;
}

/// 帧错误：带稳定分类码与字节偏移，解码失败不 panic。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameError {
    code: &'static str,
    offset: usize,
    detail: String,
}

impl FrameError {
    /// 构造一个带分类码和偏移的错误。
    pub fn new(code: &'static str, offset: usize, detail: impl Into<String>) -> Self {
        Self {
            code,
            offset,
            detail: detail.into(),
        }
    }

    /// 稳定错误分类码：`bad_magic`/`bad_version`/`bad_kind`/`bad_schema`/
    /// `bad_len`/`bad_crc`/`bad_payload`/`bad_symbol`。
    pub fn code(&self) -> &'static str {
        self.code
    }

    /// 错误在帧内对应的字节偏移（短帧为实际长度）。
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// 人类可读细节。
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at offset {}: {}",
            self.code, self.offset, self.detail
        )
    }
}

impl std::error::Error for FrameError {}

/// 统一帧 kind：6=quote，7=tick，8=bar。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// 行情快照（含五档盘口）。
    Quote,
    /// 逐笔/轮询成交样本。
    Tick,
    /// K 线（1m/5m/1d）。
    Bar,
}

impl Kind {
    /// 线上编码值。
    pub fn as_u8(self) -> u8 {
        match self {
            Kind::Quote => 6,
            Kind::Tick => 7,
            Kind::Bar => 8,
        }
    }

    /// 字符串名（topic 前缀/文件名/JSON 报告用）。
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Quote => "quote",
            Kind::Tick => "tick",
            Kind::Bar => "bar",
        }
    }

    /// 从线上编码值解析；未知 kind 返回 `None`。
    pub fn from_u8(value: u8) -> Option<Kind> {
        match value {
            6 => Some(Kind::Quote),
            7 => Some(Kind::Tick),
            8 => Some(Kind::Bar),
            _ => None,
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// CRC32C（Castagnoli）。
pub fn crc32c(data: &[u8]) -> u32 {
    crc32c::crc32c(data)
}

/// 43 字节大端帧信封。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    /// 信封版本（必须等于 [`VERSION`]）。
    pub version: u8,
    /// 帧 kind。
    pub kind: Kind,
    /// 信封 flags 位。
    pub flags: u8,
    /// payload schema 版本（必须等于 [`SCHEMA_VERSION`]）。
    pub schema_version: u16,
    /// 按 `(kind, canonical symbol)` 单调递增，从 1 开始（同一 writer epoch 内）。
    pub seq: u64,
    /// 交易所/源时间 epoch ms。
    pub ts_exchange_ms: i64,
    /// leaf 接收/组帧时间 epoch ms。
    pub ts_recv_ms: i64,
    /// A 股 interned u16；0 为 fallback 哨兵。
    pub symbol_id: u16,
    /// payload 字节数。
    pub payload_len: u32,
}

impl FrameHeader {
    /// 用当前协议版本构造信封。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        kind: Kind,
        flags: u8,
        seq: u64,
        ts_exchange_ms: i64,
        ts_recv_ms: i64,
        symbol_id: u16,
        payload_len: u32,
    ) -> Self {
        Self {
            version: VERSION,
            kind,
            flags,
            schema_version: SCHEMA_VERSION,
            seq,
            ts_exchange_ms,
            ts_recv_ms,
            symbol_id,
            payload_len,
        }
    }

    /// 是否为快照帧。
    pub fn is_snapshot(&self) -> bool {
        self.flags & flags::SNAPSHOT != 0
    }
}

/// 完整统一帧：信封 + 原始 protobuf payload。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// 帧信封。
    pub header: FrameHeader,
    /// protobuf payload 原始字节。
    pub payload: Vec<u8>,
}

impl Frame {
    /// 校验信封一致性后构造帧。
    pub fn new(header: FrameHeader, payload: Vec<u8>) -> Result<Self, FrameError> {
        validate_header(&header, payload.len())?;
        Ok(Self { header, payload })
    }

    /// 按契约编码为 `header(43B) + payload`，CRC32C 覆盖 `header[0..39] + payload`。
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        validate_header(&self.header, self.payload.len())?;
        let mut bytes = Vec::with_capacity(HEADER_LEN + self.payload.len());
        bytes.extend_from_slice(&MAGIC.to_be_bytes());
        bytes.push(self.header.version);
        bytes.push(self.header.kind.as_u8());
        bytes.push(self.header.flags);
        bytes.extend_from_slice(&self.header.schema_version.to_be_bytes());
        bytes.extend_from_slice(&self.header.seq.to_be_bytes());
        bytes.extend_from_slice(&self.header.ts_exchange_ms.to_be_bytes());
        bytes.extend_from_slice(&self.header.ts_recv_ms.to_be_bytes());
        bytes.extend_from_slice(&self.header.symbol_id.to_be_bytes());
        bytes.extend_from_slice(&(self.payload.len() as u32).to_be_bytes());
        let crc = crc32c::crc32c_append(crc32c(&bytes), &self.payload);
        bytes.extend_from_slice(&crc.to_be_bytes());
        bytes.extend_from_slice(&self.payload);
        Ok(bytes)
    }

    /// 按契约顺序校验并解码：magic → version → kind → schema_version →
    /// payload_len → crc32c → protobuf。
    pub fn decode(bytes: &[u8]) -> Result<Self, FrameError> {
        if bytes.len() < HEADER_LEN {
            return Err(FrameError::new(
                "bad_len",
                bytes.len(),
                format!("frame shorter than {HEADER_LEN} byte header"),
            ));
        }
        let magic = u32::from_be_bytes(bytes[0..4].try_into().expect("4 bytes"));
        if magic != MAGIC {
            return Err(FrameError::new(
                "bad_magic",
                0,
                format!("magic 0x{magic:08x} != 0x{MAGIC:08x}"),
            ));
        }
        let version = bytes[4];
        if version != VERSION {
            return Err(FrameError::new(
                "bad_version",
                4,
                format!("unsupported frame version {version}"),
            ));
        }
        let kind = Kind::from_u8(bytes[5])
            .ok_or_else(|| FrameError::new("bad_kind", 5, format!("unknown kind {}", bytes[5])))?;
        let schema_version = u16::from_be_bytes(bytes[7..9].try_into().expect("2 bytes"));
        if schema_version != SCHEMA_VERSION {
            return Err(FrameError::new(
                "bad_schema",
                7,
                format!("unsupported schema version {schema_version}"),
            ));
        }
        let payload_len = u32::from_be_bytes(bytes[35..39].try_into().expect("4 bytes"));
        let actual_len = bytes.len() - HEADER_LEN;
        if payload_len > MAX_PAYLOAD_LEN || payload_len as usize != actual_len {
            return Err(FrameError::new(
                "bad_len",
                35,
                format!(
                    "payload_len {payload_len} (max {MAX_PAYLOAD_LEN}) does not match {actual_len} received bytes"
                ),
            ));
        }
        let payload = &bytes[HEADER_LEN..];
        let stored_crc = u32::from_be_bytes(bytes[39..43].try_into().expect("4 bytes"));
        let actual_crc = crc32c::crc32c_append(crc32c(&bytes[..39]), payload);
        if stored_crc != actual_crc {
            return Err(FrameError::new(
                "bad_crc",
                39,
                format!("crc mismatch: stored 0x{stored_crc:08x}, computed 0x{actual_crc:08x}"),
            ));
        }
        let header = FrameHeader {
            version,
            kind,
            flags: bytes[6],
            schema_version,
            seq: u64::from_be_bytes(bytes[9..17].try_into().expect("8 bytes")),
            ts_exchange_ms: i64::from_be_bytes(bytes[17..25].try_into().expect("8 bytes")),
            ts_recv_ms: i64::from_be_bytes(bytes[25..33].try_into().expect("8 bytes")),
            symbol_id: u16::from_be_bytes(bytes[33..35].try_into().expect("2 bytes")),
            payload_len,
        };
        decode_payload(kind, payload)?;
        Ok(Self {
            header,
            payload: payload.to_vec(),
        })
    }
}

fn validate_header(header: &FrameHeader, payload_len: usize) -> Result<(), FrameError> {
    if header.version != VERSION {
        return Err(FrameError::new(
            "bad_version",
            4,
            format!("unsupported frame version {}", header.version),
        ));
    }
    if header.schema_version != SCHEMA_VERSION {
        return Err(FrameError::new(
            "bad_schema",
            7,
            format!("unsupported schema version {}", header.schema_version),
        ));
    }
    if payload_len > MAX_PAYLOAD_LEN as usize || header.payload_len as usize != payload_len {
        return Err(FrameError::new(
            "bad_len",
            35,
            format!(
                "header payload_len {} does not match payload {} bytes (max {MAX_PAYLOAD_LEN})",
                header.payload_len, payload_len
            ),
        ));
    }
    Ok(())
}

fn decode_payload(kind: Kind, payload: &[u8]) -> Result<(), FrameError> {
    let result = match kind {
        Kind::Quote => Quote::decode(payload).map(|_| ()),
        Kind::Tick => Tick::decode(payload).map(|_| ()),
        Kind::Bar => Bar::decode(payload).map(|_| ()),
    };
    result.map_err(|error| {
        FrameError::new(
            "bad_payload",
            HEADER_LEN,
            format!("protobuf decode failed: {error}"),
        )
    })
}

/// 五档盘口单档：价格定点 `i64 × 1e8`，量（股）。
#[derive(Clone, PartialEq, Eq, ::prost::Message)]
pub struct Level {
    /// 价格 × 1e8。
    #[prost(int64, tag = "1")]
    pub price_e8: i64,
    /// 数量（股）。
    #[prost(int64, tag = "2")]
    pub volume: i64,
}

/// Quote（kind=6, schema=1）：字段 1–14 与 Track B 一致，15–18 为 A 股兼容追加。
#[derive(Clone, PartialEq, Eq, ::prost::Message)]
pub struct Quote {
    /// canonical symbol（`SSE:560010` / `SZSE:000001`）。
    #[prost(string, tag = "1")]
    pub symbol: String,
    /// 最后成交价 × 1e8。
    #[prost(int64, tag = "2")]
    pub last_e8: i64,
    /// 开盘价 × 1e8。
    #[prost(int64, tag = "3")]
    pub open_e8: i64,
    /// 最高价 × 1e8。
    #[prost(int64, tag = "4")]
    pub high_e8: i64,
    /// 最低价 × 1e8。
    #[prost(int64, tag = "5")]
    pub low_e8: i64,
    /// 买一价 × 1e8。
    #[prost(int64, tag = "6")]
    pub bid_e8: i64,
    /// 卖一价 × 1e8。
    #[prost(int64, tag = "7")]
    pub ask_e8: i64,
    /// 买一量（股）。
    #[prost(int64, tag = "8")]
    pub bid_qty: i64,
    /// 卖一量（股）。
    #[prost(int64, tag = "9")]
    pub ask_qty: i64,
    /// 当日累计成交量（股）。
    #[prost(int64, tag = "10")]
    pub total_vol: i64,
    /// 当日累计成交额（元 × 1e8）。
    #[prost(int64, tag = "11")]
    pub total_amount_e8: i64,
    /// 昨收 × 1e8。
    #[prost(int64, tag = "12")]
    pub prev_close_e8: i64,
    /// 市场：1=TWSE, 2=TPEX, 3=SSE, 4=SZSE（5=BSE 预留）。
    #[prost(uint32, tag = "13")]
    pub market: u32,
    /// payload flags：bit0 last_missing、bit1 bid_ask_fallback_mid、bit2 exchange_ts_missing。
    #[prost(uint32, tag = "14")]
    pub flags: u32,
    /// A 股新增：累计内盘量（股）。
    #[prost(int64, tag = "15")]
    pub in_vol: i64,
    /// A 股新增：累计外盘量（股）。
    #[prost(int64, tag = "16")]
    pub out_vol: i64,
    /// A 股新增：五档买盘。
    #[prost(message, repeated, tag = "17")]
    pub bids: Vec<Level>,
    /// A 股新增：五档卖盘。
    #[prost(message, repeated, tag = "18")]
    pub asks: Vec<Level>,
}

/// Tick（kind=7, schema=1）：字段 1–5 与 Track B 一致，6 为 A 股兼容追加。
#[derive(Clone, PartialEq, Eq, ::prost::Message)]
pub struct Tick {
    /// canonical symbol。
    #[prost(string, tag = "1")]
    pub symbol: String,
    /// 成交价 × 1e8。
    #[prost(int64, tag = "2")]
    pub price_e8: i64,
    /// 成交量（股）。
    #[prost(int64, tag = "3")]
    pub volume: i64,
    /// 0=unknown, 1=buy, 2=sell。
    #[prost(uint32, tag = "4")]
    pub side: u32,
    /// 成交/行情时间 epoch ms。
    #[prost(int64, tag = "5")]
    pub trade_ts_ms: i64,
    /// A 股新增：每标的每日单调采样游标。
    #[prost(int64, tag = "6")]
    pub serial: i64,
}

/// Bar（kind=8, schema=1）：A 股 1m/5m/1d 实时聚合 K 线。
#[derive(Clone, PartialEq, Eq, ::prost::Message)]
pub struct Bar {
    /// canonical symbol。
    #[prost(string, tag = "1")]
    pub symbol: String,
    /// 开 × 1e8。
    #[prost(int64, tag = "2")]
    pub open_e8: i64,
    /// 高 × 1e8。
    #[prost(int64, tag = "3")]
    pub high_e8: i64,
    /// 低 × 1e8。
    #[prost(int64, tag = "4")]
    pub low_e8: i64,
    /// 收 × 1e8。
    #[prost(int64, tag = "5")]
    pub close_e8: i64,
    /// 成交量（股）。
    #[prost(int64, tag = "6")]
    pub volume: i64,
    /// 成交额（元 × 1e8）。
    #[prost(int64, tag = "7")]
    pub total_amount_e8: i64,
    /// period：1=1m, 2=5m, 6=1d（与 `market_protocol.Period` 对齐）。
    #[prost(uint32, tag = "8")]
    pub period: u32,
    /// bar 起点 epoch ms。
    #[prost(int64, tag = "9")]
    pub bar_start_ms: i64,
    /// bar 结束边界 epoch ms。
    #[prost(int64, tag = "10")]
    pub bar_close_ms: i64,
    /// false=进行中；true=已收（finalized 后 producer 不得再发同 bar）。
    #[prost(bool, tag = "11")]
    pub finalized: bool,
    /// 昨收 × 1e8。
    #[prost(int64, tag = "12")]
    pub prev_close_e8: i64,
    /// 成交笔数。
    #[prost(uint32, tag = "13")]
    pub trades: u32,
}

/// 6 位数字代码 → canonical symbol（`SSE:<6位>` / `SZSE:<6位>`）。
///
/// 首位 5/6 → SSE，0/1/2/3 → SZSE；其他（含 4/9，预留给 BSE/其他）拒绝。
pub fn canonical_symbol(code: &str) -> Result<String, FrameError> {
    validate_code(code)?;
    let prefix = match code.as_bytes()[0] {
        b'5' | b'6' => "SSE",
        b'0' | b'1' | b'2' | b'3' => "SZSE",
        _ => {
            return Err(FrameError::new(
                "bad_symbol",
                0,
                format!("code `{code}` is not an SSE/SZSE 6-digit code"),
            ));
        }
    };
    Ok(format!("{prefix}:{code}"))
}

/// 解析后的 canonical symbol。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSymbol {
    /// 市场：3=SSE, 4=SZSE。
    pub market: u32,
    /// 6 位数字代码。
    pub code: String,
}

impl ParsedSymbol {
    /// 还原 canonical 字符串。
    pub fn canonical(&self) -> String {
        let prefix = match self.market {
            3 => "SSE",
            4 => "SZSE",
            _ => "UNKNOWN",
        };
        format!("{prefix}:{}", self.code)
    }
}

fn validate_code(code: &str) -> Result<(), FrameError> {
    let bytes = code.as_bytes();
    if bytes.len() != 6 || !bytes.iter().all(|byte| byte.is_ascii_digit()) {
        return Err(FrameError::new(
            "bad_symbol",
            0,
            format!("`{code}` is not a 6-digit code"),
        ));
    }
    Ok(())
}

/// 解析 canonical symbol（`SSE:<6位>` / `SZSE:<6位>`），市场前缀须与代码号段一致。
pub fn parse_canonical_symbol(symbol: &str) -> Result<ParsedSymbol, FrameError> {
    let (prefix, code) = symbol.split_once(':').ok_or_else(|| {
        FrameError::new(
            "bad_symbol",
            0,
            format!("`{symbol}` is not a canonical symbol"),
        )
    })?;
    let market = match prefix {
        "SSE" => 3u32,
        "SZSE" => 4u32,
        _ => {
            return Err(FrameError::new(
                "bad_symbol",
                0,
                format!("unsupported market prefix in `{symbol}`"),
            ));
        }
    };
    validate_code(code)?;
    let expected = match code.as_bytes()[0] {
        b'5' | b'6' => 3u32,
        b'0' | b'1' | b'2' | b'3' => 4u32,
        _ => {
            return Err(FrameError::new(
                "bad_symbol",
                0,
                format!("code `{code}` is not an SSE/SZSE code"),
            ));
        }
    };
    if market != expected {
        return Err(FrameError::new(
            "bad_symbol",
            0,
            format!("market prefix does not match code range in `{symbol}`"),
        ));
    }
    Ok(ParsedSymbol {
        market,
        code: code.to_string(),
    })
}

fn is_valid_canonical(symbol: &str) -> bool {
    parse_canonical_symbol(symbol).is_ok()
}

fn kind_from_topic_prefix(prefix: &str) -> bool {
    matches!(prefix, "quote" | "tick" | "bar")
}

/// 校验 `payload.symbol` 与逻辑 topic（`<kind>/<canonical symbol>`）一致。
pub fn validate_symbol_matches_topic(symbol: &str, topic: &str) -> Result<(), FrameError> {
    if !is_valid_canonical(symbol) {
        return Err(FrameError::new(
            "bad_symbol",
            0,
            format!("`{symbol}` is not a canonical symbol"),
        ));
    }
    let (kind, topic_symbol) = topic.split_once('/').ok_or_else(|| {
        FrameError::new(
            "bad_symbol",
            0,
            format!("topic `{topic}` is missing kind prefix"),
        )
    })?;
    if !kind_from_topic_prefix(kind) {
        return Err(FrameError::new(
            "bad_symbol",
            0,
            format!("topic `{topic}` has unknown kind prefix"),
        ));
    }
    if topic_symbol != symbol {
        return Err(FrameError::new(
            "bad_symbol",
            0,
            format!("payload symbol `{symbol}` does not match topic `{topic}`"),
        ));
    }
    Ok(())
}

/// 流键：interned `symbol_id` 或 fallback topic 字符串。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StreamKey {
    /// interned `symbol_id`（≠0）。
    SymbolId(u16),
    /// fallback 流的 `(kind, canonical topic)` 字符串键。
    Topic(String),
}

/// 计算流键：`symbol_id != 0` 用 [`StreamKey::SymbolId`]，否则用
/// `StreamKey::Topic("<kind>/<canonical>")`（不再把所有 0 混桶）。
pub fn stream_key(kind: Kind, symbol_id: u16, symbol: &str) -> StreamKey {
    if symbol_id != 0 {
        StreamKey::SymbolId(symbol_id)
    } else {
        StreamKey::Topic(format!("{}/{}", kind.as_str(), symbol))
    }
}

/// 连续 seq 缺口（闭区间）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Gap {
    /// 缺失起点。
    pub from: u64,
    /// 缺失终点。
    pub to: u64,
}

/// `SeqTracker::observe` 的单步分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeqStep {
    /// 该流首个 seq。
    First(u64),
    /// 紧接上一个 seq。
    InOrder(u64),
    /// 等于上一个 seq。
    Duplicate(u64),
    /// 小于期望的 `expected`。
    Backwards {
        /// 期望的 seq。
        expected: u64,
        /// 实际收到的 seq。
        got: u64,
    },
    /// 大于 `last + 1`，缺失 `[from, to]`。
    Gap {
        /// 缺失起点。
        from: u64,
        /// 缺失终点。
        to: u64,
    },
}

/// 单流 seq 连续性跟踪器（纯逻辑，不含 I/O）。
#[derive(Debug, Clone, Default)]
pub struct SeqTracker {
    last: Option<u64>,
    gaps: u64,
    lost: u64,
    duplicates: u64,
    backwards: u64,
}

impl SeqTracker {
    /// 新建空跟踪器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 最近一次观察到的 seq。
    pub fn last(&self) -> Option<u64> {
        self.last
    }

    /// 观察一个 seq 并分类（更新状态与计数）。
    pub fn observe(&mut self, seq: u64) -> SeqStep {
        let Some(last) = self.last else {
            self.last = Some(seq);
            return SeqStep::First(seq);
        };
        let expected = last.saturating_add(1);
        if seq == expected {
            self.last = Some(seq);
            SeqStep::InOrder(seq)
        } else if seq == last {
            self.duplicates += 1;
            SeqStep::Duplicate(seq)
        } else if seq < last {
            self.backwards += 1;
            SeqStep::Backwards { expected, got: seq }
        } else {
            let from = expected;
            let to = seq - 1;
            self.gaps += 1;
            self.lost += to - from + 1;
            self.last = Some(seq);
            SeqStep::Gap { from, to }
        }
    }

    /// 观察到缺口段数。
    pub fn gaps(&self) -> u64 {
        self.gaps
    }

    /// 累计丢失 seq 数。
    pub fn lost(&self) -> u64 {
        self.lost
    }

    /// 重复 seq 次数。
    pub fn duplicates(&self) -> u64 {
        self.duplicates
    }

    /// 回退 seq 次数。
    pub fn backwards(&self) -> u64 {
        self.backwards
    }

    /// 以 `seq` 作为新的 last 重新同步（不清空历史计数，不制造 gap）。
    pub fn reset(&mut self, seq: u64) {
        self.last = Some(seq);
    }
}
