//! M6 SHM 发布器：watchlist → 符号表合并 → 统一帧 encode → `ShmWriter`。
//!
//! 契约见 `docs/a-online-frame-contract.md`：
//! - 启动时加载既有 `trade-cn-symbols.json`，合并 watchlist canonical（append-only），
//!   原子写回并把 `symbols_sha` 写入三个 writer header；`ShmWriter::create` 负责
//!   epoch+1 且清环（`write_count`/`dropped` 归零、槽头清零、`symbols_sha` 保留）；
//! - 每 `(kind, StreamKey)` 独立 `seq` 在 epoch 内从 1 递增（seq 是 epoch 作用域）；interned 命中用 `SymbolId(id)`，
//!   未命中 fallback `symbol_id = 0` + `StreamKey::Topic("<kind>/<canonical>")`；
//! - `finalized=true` 的 bar 只发一次（内存集合追踪 `(symbol, period, bar_start)`）；
//! - writer 错误/超长帧 fail-open：返回错误计数结果、不 panic、不中止 cycle；
//! - `shm.enabled = false` 时不创建任何 SHM 文件，发布调用全部跳过（软件级回滚开关）。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use market_protocol::v1::{Kline, Market, Period, Quote, QuoteSnapshot, Symbol, Tick};
use prost::Message as _;

use crate::config::Config;
use crate::frame::{self, Frame, FrameHeader, Kind, StreamKey};
use crate::shm::{self, ShmError, ShmWriter, WriteStatus};
use crate::symbol::{code_of, market_from_str, market_of};
use crate::symbol_table::{SymbolRegistry, SymbolTable, SymbolTableError};

/// 发布器错误（启动/符号表/SHM 失败）。
#[derive(Debug, thiserror::Error)]
pub enum PublisherError {
    #[error("符号表错误: {0}")]
    SymbolTable(#[from] SymbolTableError),
    #[error("SHM 错误: {0}")]
    Shm(#[from] ShmError),
    #[error("帧错误: {0}")]
    Frame(#[from] frame::FrameError),
    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("发布器配置非法: {0}")]
    Invalid(String),
}

/// 单帧发布结果（供 pipeline 汇总 stats）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PublishResult {
    /// 已写入 SHM ring。
    pub written: bool,
    /// 该帧走了 `symbol_id=0` fallback。
    pub fallback: bool,
    /// 编码/写入失败或超长被丢弃（fail-open）。
    pub error: bool,
}

impl PublishResult {
    fn error() -> Self {
        Self {
            written: false,
            fallback: false,
            error: true,
        }
    }
}

struct Writers {
    quote: ShmWriter,
    tick: ShmWriter,
    bar: ShmWriter,
}

struct ActivePublisher {
    registry: SymbolRegistry,
    writers: Writers,
    seqs: HashMap<(Kind, StreamKey), u64>,
    finalized: HashSet<(String, u32, i64)>,
}

/// SHM 发布器：单写者，持有三个 kind 的 `ShmWriter`。
pub struct Publisher {
    enabled: bool,
    root: std::path::PathBuf,
    slot_count: u32,
    slot_size: u32,
    watchlist: Vec<String>,
    active: Option<ActivePublisher>,
}

impl Publisher {
    /// 按配置构造发布器；`shm.enabled=true` 时创建根目录/符号表/三个 ring（epoch+1 且清环）。
    pub fn new(config: &Config) -> Result<Self, PublisherError> {
        let watchlist = config
            .watchlist
            .iter()
            .map(|item| {
                let market = market_from_str(&item.market).map_err(PublisherError::Invalid)?;
                if market != Market::A {
                    return Err(PublisherError::Invalid(format!(
                        "SHM 发布仅支持 A 股 watchlist（market={}）",
                        item.market
                    )));
                }
                frame::canonical_symbol(&item.code).map_err(PublisherError::Frame)
            })
            .collect::<Result<Vec<_>, _>>()?;

        let mut publisher = Self {
            enabled: false,
            root: config.shm.root.clone(),
            slot_count: config.shm.slot_count,
            slot_size: config.shm.slot_size,
            watchlist,
            active: None,
        };
        if config.shm.enabled {
            publisher.enable()?;
        }
        Ok(publisher)
    }

    /// 运行时开关（配置热更新 `shm.enabled`）：关闭即丢弃 writers，开启时重新初始化。
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), PublisherError> {
        if enabled == self.enabled {
            return Ok(());
        }
        if enabled {
            self.enable()
        } else {
            self.active = None;
            self.enabled = false;
            tracing::warn!(root = %self.root.display(), "SHM 发布已关闭（回滚开关）");
            Ok(())
        }
    }

    fn enable(&mut self) -> Result<(), PublisherError> {
        fs::create_dir_all(&self.root)?;
        fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700))?;

        let symbols_path = shm::symbols_path(&self.root);
        let table = if symbols_path.exists() {
            SymbolTable::load(&symbols_path)?
        } else {
            SymbolTable::default()
        };
        let mut registry = SymbolRegistry::new(table);
        registry.merge_watchlist(&self.watchlist)?;
        let symbols_sha = registry.table().save_atomic(&symbols_path)?;

        let mut quote =
            ShmWriter::create(&self.root, Kind::Quote, self.slot_count, self.slot_size)?;
        quote.set_symbols_sha(symbols_sha)?;
        let mut tick = ShmWriter::create(&self.root, Kind::Tick, self.slot_count, self.slot_size)?;
        tick.set_symbols_sha(symbols_sha)?;
        let mut bar = ShmWriter::create(&self.root, Kind::Bar, self.slot_count, self.slot_size)?;
        bar.set_symbols_sha(symbols_sha)?;

        tracing::info!(
            root = %self.root.display(),
            symbols = registry.table().len(),
            slot_count = self.slot_count,
            slot_size = self.slot_size,
            quote_epoch = quote.epoch(),
            tick_epoch = tick.epoch(),
            bar_epoch = bar.epoch(),
            "SHM 发布器已就绪"
        );
        self.active = Some(ActivePublisher {
            registry,
            writers: Writers { quote, tick, bar },
            seqs: HashMap::new(),
            finalized: HashSet::new(),
        });
        self.enabled = true;
        Ok(())
    }

    /// 实际使用的 SHM 根目录。
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    /// 发布 Quote 帧（kind=6）。
    pub fn publish_quote(
        &mut self,
        symbol: &Symbol,
        quote: &Quote,
        snapshot: Option<&QuoteSnapshot>,
        ts_recv_ms: i64,
    ) -> PublishResult {
        if !self.enabled {
            return PublishResult::default();
        }
        let canonical = match canonical_of(symbol) {
            Ok(canonical) => canonical,
            Err(err) => {
                tracing::warn!(error = %err, "quote 帧 canonical 解析失败，丢弃");
                return PublishResult::error();
            }
        };
        let payload = build_quote(&canonical, quote, snapshot).encode_to_vec();
        let ts_exchange_ms = quote.ts.unwrap_or(0);
        self.publish_payload(
            Kind::Quote,
            &canonical,
            frame::flags::SNAPSHOT,
            ts_exchange_ms,
            ts_recv_ms,
            payload,
        )
    }

    /// 发布 Tick 帧（kind=7）。
    pub fn publish_tick(&mut self, symbol: &Symbol, tick: &Tick, ts_recv_ms: i64) -> PublishResult {
        if !self.enabled {
            return PublishResult::default();
        }
        let canonical = match canonical_of(symbol) {
            Ok(canonical) => canonical,
            Err(err) => {
                tracing::warn!(error = %err, "tick 帧 canonical 解析失败，丢弃");
                return PublishResult::error();
            }
        };
        let payload = build_tick(&canonical, tick).encode_to_vec();
        let ts_exchange_ms = tick.ts.unwrap_or(0);
        self.publish_payload(
            Kind::Tick,
            &canonical,
            0,
            ts_exchange_ms,
            ts_recv_ms,
            payload,
        )
    }

    /// 发布 Bar 帧（kind=8）；`finalized=true` 的同一 bar 只发一次。
    pub fn publish_bar(
        &mut self,
        symbol: &Symbol,
        kline: &Kline,
        finalized: bool,
        ts_recv_ms: i64,
    ) -> PublishResult {
        if !self.enabled {
            return PublishResult::default();
        }
        let canonical = match canonical_of(symbol) {
            Ok(canonical) => canonical,
            Err(err) => {
                tracing::warn!(error = %err, "bar 帧 canonical 解析失败，丢弃");
                return PublishResult::error();
            }
        };
        let period = kline
            .period
            .and_then(|value| Period::try_from(value).ok())
            .unwrap_or(Period::Unspecified);
        let bar_start_ms = kline.ts.unwrap_or(0);
        let key = (canonical.clone(), period as i32 as u32, bar_start_ms);
        if finalized && let Some(active) = self.active.as_mut() {
            prune_finalized(&mut active.finalized, ts_recv_ms);
        }
        if let Some(active) = self.active.as_ref()
            && active.finalized.contains(&key)
        {
            return PublishResult::default();
        }
        let payload = build_bar(&canonical, kline, period, finalized).encode_to_vec();
        let outcome =
            self.publish_payload(Kind::Bar, &canonical, 0, bar_start_ms, ts_recv_ms, payload);
        if outcome.written
            && finalized
            && let Some(active) = self.active.as_mut()
        {
            active.finalized.insert(key);
        }
        outcome
    }

    fn publish_payload(
        &mut self,
        kind: Kind,
        canonical: &str,
        flags: u8,
        ts_exchange_ms: i64,
        ts_recv_ms: i64,
        payload: Vec<u8>,
    ) -> PublishResult {
        if !self.enabled {
            return PublishResult::default();
        }
        let Some(active) = self.active.as_mut() else {
            return PublishResult::default();
        };
        if payload.len() > frame::MAX_PAYLOAD_LEN as usize {
            tracing::warn!(
                kind = %kind,
                symbol = canonical,
                len = payload.len(),
                "帧 payload 超过上限，丢弃"
            );
            return PublishResult::error();
        }
        let (symbol_id, fallback) = active.registry.resolve_or_fallback(canonical);
        let stream_key = frame::stream_key(kind, symbol_id, canonical);
        let seq = active
            .seqs
            .get(&(kind, stream_key.clone()))
            .copied()
            .unwrap_or(0)
            .saturating_add(1);
        let header = FrameHeader::new(
            kind,
            flags,
            seq,
            ts_exchange_ms,
            ts_recv_ms,
            symbol_id,
            payload.len() as u32,
        );
        let frame = match Frame::new(header, payload) {
            Ok(frame) => frame,
            Err(err) => {
                tracing::warn!(kind = %kind, symbol = canonical, error = %err, "帧构造失败，丢弃");
                return PublishResult::error();
            }
        };
        let bytes = match frame.encode() {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(kind = %kind, symbol = canonical, error = %err, "帧编码失败，丢弃");
                return PublishResult::error();
            }
        };
        let writer = match kind {
            Kind::Quote => &mut active.writers.quote,
            Kind::Tick => &mut active.writers.tick,
            Kind::Bar => &mut active.writers.bar,
        };
        match writer.write_frame(&bytes) {
            Ok(WriteStatus::Written { .. }) => {
                active.seqs.insert((kind, stream_key), seq);
                PublishResult {
                    written: true,
                    fallback,
                    error: false,
                }
            }
            Ok(WriteStatus::Dropped { len, slot_size }) => {
                tracing::warn!(
                    kind = %kind,
                    symbol = canonical,
                    len,
                    slot_size,
                    "帧超过 slot_size，已丢弃（fail-open）"
                );
                PublishResult::error()
            }
            Err(err) => {
                tracing::warn!(
                    kind = %kind,
                    symbol = canonical,
                    error = %err,
                    "SHM 写入失败（fail-open）"
                );
                PublishResult::error()
            }
        }
    }
}

/// 裁剪 finalized 去重集合：只保留当前 CN 自然日 + 前 1 个 CN 自然日的 bar。
fn prune_finalized(finalized: &mut HashSet<(String, u32, i64)>, now_ms: i64) {
    let cutoff = crate::kline::cn_day_start(now_ms) - 86_400_000;
    finalized.retain(|(_, _, bar_start_ms)| *bar_start_ms >= cutoff);
}

fn canonical_of(symbol: &Symbol) -> Result<String, PublisherError> {
    if market_of(symbol) != Market::A {
        return Err(PublisherError::Invalid("SHM 发布仅支持 A 股标的".into()));
    }
    Ok(frame::canonical_symbol(code_of(symbol))?)
}

fn to_e8(value: Option<f64>) -> i64 {
    value
        .filter(|v| v.is_finite())
        .map(|v| (v * 1e8).round() as i64)
        .unwrap_or(0)
}

fn to_qty(value: Option<f64>) -> i64 {
    value
        .filter(|v| v.is_finite())
        .map(|v| v.round() as i64)
        .unwrap_or(0)
}

fn level_to_frame(level: &market_protocol::v1::Level) -> frame::Level {
    frame::Level {
        price_e8: to_e8(level.price),
        volume: to_qty(level.volume),
    }
}

fn build_quote(canonical: &str, quote: &Quote, snapshot: Option<&QuoteSnapshot>) -> frame::Quote {
    let (bids, asks) = match snapshot {
        Some(snapshot) => (
            snapshot.bids.iter().map(level_to_frame).collect::<Vec<_>>(),
            snapshot.asks.iter().map(level_to_frame).collect::<Vec<_>>(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let bid_e8 = bids.first().map_or(0, |level| level.price_e8);
    let bid_qty = bids.first().map_or(0, |level| level.volume);
    let ask_e8 = asks.first().map_or(0, |level| level.price_e8);
    let ask_qty = asks.first().map_or(0, |level| level.volume);
    let mut flags = 0u32;
    if quote.price.filter(|v| v.is_finite() && *v > 0.0).is_none() {
        flags |= frame::payload_flags::LAST_MISSING;
    }
    if quote.ts.is_none() {
        flags |= frame::payload_flags::EXCHANGE_TS_MISSING;
    }
    let market = frame::parse_canonical_symbol(canonical).map_or(0, |parsed| parsed.market);
    frame::Quote {
        symbol: canonical.to_string(),
        last_e8: to_e8(quote.price),
        open_e8: to_e8(quote.open),
        high_e8: to_e8(quote.high),
        low_e8: to_e8(quote.low),
        bid_e8,
        ask_e8,
        bid_qty,
        ask_qty,
        total_vol: to_qty(quote.volume),
        total_amount_e8: to_e8(quote.amount),
        prev_close_e8: to_e8(quote.pre_close),
        market,
        flags,
        in_vol: to_qty(quote.in_vol),
        out_vol: to_qty(quote.out_vol),
        bids,
        asks,
    }
}

fn build_tick(canonical: &str, tick: &Tick) -> frame::Tick {
    frame::Tick {
        symbol: canonical.to_string(),
        price_e8: to_e8(tick.price),
        volume: to_qty(tick.volume),
        side: 0,
        trade_ts_ms: tick.ts.unwrap_or(0),
        serial: tick.serial.unwrap_or(0),
    }
}

fn bar_duration_ms(period: Period) -> i64 {
    match period {
        Period::M1 => 60_000,
        Period::M5 => 300_000,
        Period::M15 => 900_000,
        Period::M30 => 1_800_000,
        Period::M60 => 3_600_000,
        Period::D1 => 86_400_000,
        Period::W1 => 7 * 86_400_000,
        Period::Month1 | Period::Unspecified => 0,
    }
}

fn build_bar(canonical: &str, kline: &Kline, period: Period, finalized: bool) -> frame::Bar {
    let bar_start_ms = kline.ts.unwrap_or(0);
    frame::Bar {
        symbol: canonical.to_string(),
        open_e8: to_e8(kline.open),
        high_e8: to_e8(kline.high),
        low_e8: to_e8(kline.low),
        close_e8: to_e8(kline.close),
        volume: to_qty(kline.volume),
        total_amount_e8: to_e8(kline.amount),
        period: period as i32 as u32,
        bar_start_ms,
        bar_close_ms: bar_start_ms.saturating_add(bar_duration_ms(period)),
        finalized,
        prev_close_e8: 0,
        trades: 0,
    }
}
