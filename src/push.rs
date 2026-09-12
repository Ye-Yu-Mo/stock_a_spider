//! 实时推送：`market_protocol` 的 `TransportFrame` → WS binary frame。
//!
//! 只发消息帧，不发 heartbeat/resume（协议 §5）。
//! 断线自动重连（指数退避）；本模块明确采用 best-effort，不提供 ACK、outbox 或重放。
//!
//! - `enqueued`：消息成功进入有界内存队列；
//! - `sent`：writer 成功写入 socket，不代表对端收到；
//! - `dropped`：消息未进入队列（队列满或 writer 已停止）；
//! - `failed`：已入队消息写 socket 失败；连接/读取错误单独计数。
//!
//! 帧编码用 `prost::Message::encode_to_vec`，推送 `Message::Binary`（protobuf 二进制）。

use crate::config::ReconnectBackoff;
use futures_util::{SinkExt, StreamExt};
use market_protocol::v1::{
    Kline, MarketEnvelope, Quote, QuoteSnapshot, Symbol, Tick, TransportFrame, market_envelope,
    transport_frame,
};
use prost::Message as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc::{Receiver, Sender, channel, error::TrySendError};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const DEFAULT_QUEUE_CAPACITY: usize = 1024;

/// `PushClient::try_send` 的入队结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushSendOutcome {
    /// 消息进入有界内存队列。
    Enqueued,
    /// 队列已满，消息被丢弃。
    DroppedFull,
    /// writer 已停止，消息未进入队列。
    DroppedClosed,
}

/// 推送健康计数。
#[derive(Debug, Default)]
pub struct PushHealth {
    sent: AtomicU64,
    failed: AtomicU64,
    dropped: AtomicU64,
    enqueued: AtomicU64,
    reconnects: AtomicU64,
    connect_failures: AtomicU64,
    read_failures: AtomicU64,
    connected: AtomicBool,
}

impl PushHealth {
    /// 成功发送帧数。
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    /// 成功进入内存队列的消息数。
    pub fn enqueued(&self) -> u64 {
        self.enqueued.load(Ordering::Relaxed)
    }

    /// 因队列已满或 writer 已停止而未入队的消息数。
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// 已入队消息写 socket 失败次数。
    pub fn failed(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }

    /// 成功连接次数（包含首次连接和后续重连）。
    pub fn reconnects(&self) -> u64 {
        self.reconnects.load(Ordering::Relaxed)
    }

    /// 连接建立失败次数，不计入消息级 `failed`。
    pub fn connect_failures(&self) -> u64 {
        self.connect_failures.load(Ordering::Relaxed)
    }

    /// WebSocket 读取错误或对端关闭次数，不计入消息级 `failed`。
    pub fn read_failures(&self) -> u64 {
        self.read_failures.load(Ordering::Relaxed)
    }

    /// 最近一次连接状态。
    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }
}

/// 推送健康状态的非事务性瞬时采样。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PushHealthSnapshot {
    pub enqueued: u64,
    pub sent: u64,
    pub dropped: u64,
    pub failed: u64,
    pub connect_failures: u64,
    pub read_failures: u64,
    pub reconnects: u64,
    pub connected: bool,
    pub queue_capacity: usize,
    pub queue_depth: usize,
}

/// WS 推送客户端。内部后台 writer 持有连接，`send_*` 只入队、不阻塞数据路径。
#[derive(Debug, Clone)]
pub struct PushClient {
    sender: Sender<TransportFrame>,
    health: Arc<PushHealth>,
}

impl PushClient {
    /// 创建客户端并启动后台 writer。
    pub fn new(ws_url: String, backoff: ReconnectBackoff) -> Self {
        Self::new_with_capacity(ws_url, backoff, DEFAULT_QUEUE_CAPACITY)
    }

    /// 创建客户端并注入队列容量，供测试或明确的部署配置使用。
    pub fn new_with_capacity(ws_url: String, backoff: ReconnectBackoff, capacity: usize) -> Self {
        let (sender, receiver) = channel(capacity.max(1));
        let health = Arc::new(PushHealth::default());
        let writer_health = Arc::clone(&health);
        tokio::spawn(run_writer(ws_url, receiver, backoff, writer_health));
        Self { sender, health }
    }

    /// 将帧非阻塞地放入内存队列，并返回详细入队结果。
    pub fn try_send(&self, frame: TransportFrame) -> PushSendOutcome {
        match self.sender.try_send(frame) {
            Ok(()) => {
                self.health.enqueued.fetch_add(1, Ordering::Relaxed);
                PushSendOutcome::Enqueued
            }
            Err(TrySendError::Full(_)) => {
                self.health.dropped.fetch_add(1, Ordering::Relaxed);
                tracing::debug!(
                    phase = "enqueue",
                    outcome = "dropped",
                    reason = "queue_full",
                    "WS 推送队列已满，丢弃消息"
                );
                PushSendOutcome::DroppedFull
            }
            Err(TrySendError::Closed(_)) => {
                self.health.dropped.fetch_add(1, Ordering::Relaxed);
                tracing::debug!(
                    phase = "enqueue",
                    outcome = "dropped",
                    reason = "sender_closed",
                    "WS writer 已停止，丢弃消息"
                );
                PushSendOutcome::DroppedClosed
            }
        }
    }

    /// 将帧非阻塞地放入内存队列。`true` 只代表入队成功，不代表对端已收到。
    pub fn send(&self, frame: TransportFrame) -> bool {
        self.try_send(frame) == PushSendOutcome::Enqueued
    }

    /// 推送一条 Quote 行情。
    pub fn send_quote(&self, symbol: &Symbol, quote: &Quote) -> bool {
        self.send(market_frame(
            symbol,
            market_envelope::Payload::Quote(*quote),
        ))
    }

    /// 推送一条 Tick 行情。
    pub fn send_tick(&self, symbol: &Symbol, tick: &Tick) -> bool {
        self.send(market_frame(symbol, market_envelope::Payload::Tick(*tick)))
    }

    /// 推送一条 Kline 行情。
    pub fn send_kline(&self, symbol: &Symbol, kline: &Kline) -> bool {
        self.send(market_frame(
            symbol,
            market_envelope::Payload::Kline(*kline),
        ))
    }

    /// 推送一条盘口快照。
    pub fn send_snapshot(&self, symbol: &Symbol, snapshot: &QuoteSnapshot) -> bool {
        self.send(market_frame(
            symbol,
            market_envelope::Payload::QuoteSnapshot(snapshot.clone()),
        ))
    }

    /// 推送健康状态的非事务性瞬时采样。
    pub fn health_snapshot(&self) -> PushHealthSnapshot {
        let queue_capacity = self.sender.max_capacity();
        let queue_depth = queue_capacity.saturating_sub(self.sender.capacity());
        PushHealthSnapshot {
            enqueued: self.health.enqueued(),
            sent: self.health.sent(),
            dropped: self.health.dropped(),
            failed: self.health.failed(),
            connect_failures: self.health.connect_failures(),
            read_failures: self.health.read_failures(),
            reconnects: self.health.reconnects(),
            connected: self.health.connected(),
            queue_capacity,
            queue_depth,
        }
    }

    /// 推送健康计数句柄。
    pub fn health(&self) -> Arc<PushHealth> {
        Arc::clone(&self.health)
    }
}

/// 把 `(symbol, payload)` 包装为 `TransportFrame` 的 market 信封。
fn market_frame(symbol: &Symbol, payload: market_envelope::Payload) -> TransportFrame {
    TransportFrame {
        payload: Some(transport_frame::Payload::Market(MarketEnvelope {
            symbol: Some(symbol.clone()),
            payload: Some(payload),
        })),
    }
}

async fn run_writer(
    ws_url: String,
    mut receiver: Receiver<TransportFrame>,
    backoff: ReconnectBackoff,
    health: Arc<PushHealth>,
) {
    let mut ws: Option<WebSocketStream<MaybeTlsStream<TcpStream>>> = None;
    let mut next_backoff = Duration::from_secs(backoff.initial_secs.max(1));

    loop {
        if ws.is_none() {
            match connect_async(&ws_url).await {
                Ok((socket, _)) => {
                    ws = Some(socket);
                    health.connected.store(true, Ordering::Relaxed);
                    health.reconnects.fetch_add(1, Ordering::Relaxed);
                    next_backoff = Duration::from_secs(backoff.initial_secs.max(1));
                    tracing::info!(url = %ws_url, "WS 已连接");
                }
                Err(err) => {
                    health.connected.store(false, Ordering::Relaxed);
                    health.connect_failures.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!(
                        phase = "connect",
                        outcome = "failed",
                        reason = "transport",
                        error = %err,
                        next_backoff_ms = next_backoff.as_millis(),
                        "WS 连接失败，等待重连"
                    );
                    tokio::time::sleep(next_backoff).await;
                    next_backoff = grow_backoff(next_backoff, &backoff);
                    continue;
                }
            }
        }

        // 同时监听发送队列和连接关闭；服务器断开时主动重连，而不是等下一次 send 失败。
        let socket = ws.as_mut().expect("ws connected above");
        tokio::select! {
            maybe_message = receiver.recv() => {
                let Some(frame) = maybe_message else {
                    health.connected.store(false, Ordering::Relaxed);
                    break;
                };
                let bytes = frame.encode_to_vec();

                if let Err(err) = socket.send(Message::Binary(bytes.into())).await {
                    health.failed.fetch_add(1, Ordering::Relaxed);
                    health.connected.store(false, Ordering::Relaxed);
                    tracing::warn!(
                        phase = "writer",
                        outcome = "failed",
                        reason = "write",
                        error = %err,
                        "WS 发送失败，丢弃当前消息并准备重连"
                    );
                    ws = None;
                    tokio::time::sleep(next_backoff).await;
                    next_backoff = grow_backoff(next_backoff, &backoff);
                } else {
                    health.sent.fetch_add(1, Ordering::Relaxed);
                }
            }
            frame = socket.next() => {
                match frame {
                    Some(Ok(Message::Close(_))) => {
                        health.connected.store(false, Ordering::Relaxed);
                        health.read_failures.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(
                            phase = "reader",
                            outcome = "failed",
                            reason = "closed",
                            "WS 连接被服务端关闭，准备重连"
                        );
                        ws = None;
                        tokio::time::sleep(next_backoff).await;
                        next_backoff = grow_backoff(next_backoff, &backoff);
                    }
                    Some(Ok(_)) => {
                        // 协议只要求 spider 发消息帧；收到服务端帧时忽略。
                    }
                    Some(Err(err)) => {
                        health.connected.store(false, Ordering::Relaxed);
                        health.read_failures.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(
                            phase = "reader",
                            outcome = "failed",
                            reason = "read",
                            error = %err,
                            "WS 读错误，准备重连"
                        );
                        ws = None;
                        tokio::time::sleep(next_backoff).await;
                        next_backoff = grow_backoff(next_backoff, &backoff);
                    }
                    None => {
                        health.connected.store(false, Ordering::Relaxed);
                        health.read_failures.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(
                            phase = "reader",
                            outcome = "failed",
                            reason = "eof",
                            "WS 连接被服务端关闭，准备重连"
                        );
                        ws = None;
                        tokio::time::sleep(next_backoff).await;
                        next_backoff = grow_backoff(next_backoff, &backoff);
                    }
                }
            }
        }
    }
}

fn grow_backoff(current: Duration, backoff: &ReconnectBackoff) -> Duration {
    let factor = if backoff.factor.is_finite() && backoff.factor > 1.0 {
        backoff.factor
    } else {
        2.0
    };
    let next = current.mul_f64(factor);
    let max = Duration::from_secs(backoff.max_secs.max(1));
    next.min(max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use market_protocol::v1::Market;

    fn tick(serial: i64) -> Tick {
        Tick {
            ts: Some(1),
            price: Some(1.0),
            volume: Some(1.0),
            buy_price: None,
            sell_price: None,
            inout_flag: None,
            serial: Some(serial),
        }
    }

    fn a_symbol() -> Symbol {
        crate::symbol::symbol(Market::A, "560010")
    }

    #[test]
    fn encodes_transport_frame_as_protobuf_binary() {
        let frame = market_frame(
            &a_symbol(),
            market_envelope::Payload::Quote(Quote {
                ts: Some(1),
                price: Some(3.2),
                open: Some(3.1),
                high: Some(3.3),
                low: Some(3.0),
                pre_close: Some(3.0),
                volume: Some(100.0),
                amount: Some(320.0),
                in_vol: None,
                out_vol: None,
            }),
        );
        let bytes = frame.encode_to_vec();
        assert!(!bytes.is_empty());
        let decoded = TransportFrame::decode(bytes.as_slice()).expect("valid protobuf frame");
        assert!(matches!(
            decoded.payload,
            Some(transport_frame::Payload::Market(MarketEnvelope {
                payload: Some(market_envelope::Payload::Quote(_)),
                ..
            }))
        ));
    }

    #[test]
    fn backoff_grows_and_caps() {
        let backoff = ReconnectBackoff {
            initial_secs: 1,
            max_secs: 4,
            factor: 2.0,
        };
        assert_eq!(
            grow_backoff(Duration::from_secs(1), &backoff),
            Duration::from_secs(2)
        );
        assert_eq!(
            grow_backoff(Duration::from_secs(2), &backoff),
            Duration::from_secs(4)
        );
        assert_eq!(
            grow_backoff(Duration::from_secs(4), &backoff),
            Duration::from_secs(4)
        );
    }

    #[tokio::test]
    async fn bounded_queue_rejects_when_server_is_unavailable() {
        let client = PushClient::new_with_capacity(
            "ws://127.0.0.1:1/ws".into(),
            ReconnectBackoff::default(),
            1,
        );
        let frame = market_frame(&a_symbol(), market_envelope::Payload::Tick(tick(1)));

        assert!(client.send(frame.clone()));
        assert_eq!(client.try_send(frame), PushSendOutcome::DroppedFull);
        assert_eq!(client.health().enqueued(), 1);
        assert_eq!(client.health().dropped(), 1);
        assert_eq!(client.health().failed(), 0);
        assert_eq!(client.health().sent(), 0);
    }

    #[tokio::test]
    async fn send_queues_even_when_server_down() {
        // 不应 panic；writer 在后台不断重连，send 只是入队。
        let client = PushClient::new("ws://127.0.0.1:1/ws".into(), ReconnectBackoff::default());
        assert!(client.send_tick(&a_symbol(), &tick(1)));
        // 给后台 writer 一点时间执行连接失败路径，不崩溃。
        tokio::time::timeout(Duration::from_secs(1), async {
            while client.health().connect_failures() == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("connection failure should be observed");
        assert_eq!(client.health().failed(), 0);
    }
}
