//! 实时推送：`market_protocol` 消息帧 → WS text frame。
//!
//! 只发消息帧，不发 heartbeat/resume（协议 §5）。
//! 断线自动重连（指数退避）；发送失败只记日志 + 健康计数，不阻塞落库。

use crate::config::ReconnectBackoff;
use futures_util::{SinkExt, StreamExt};
use market_protocol::message::MarketMessage;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc::{Receiver, Sender, channel, error::TrySendError};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const DEFAULT_QUEUE_CAPACITY: usize = 1024;

/// 推送健康计数。
#[derive(Debug, Default)]
pub struct PushHealth {
    sent: AtomicU64,
    failed: AtomicU64,
    dropped: AtomicU64,
    enqueued: AtomicU64,
    reconnects: AtomicU64,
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

    /// 因队列已满而丢弃的消息数。
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// 发送/连接失败次数。
    pub fn failed(&self) -> u64 {
        self.failed.load(Ordering::Relaxed)
    }

    /// 成功连接次数（包含首次连接和后续重连）。
    pub fn reconnects(&self) -> u64 {
        self.reconnects.load(Ordering::Relaxed)
    }
}

/// WS 推送客户端。内部后台 writer 持有连接，`send` 只入队、不阻塞数据路径。
#[derive(Debug, Clone)]
pub struct PushClient {
    sender: Sender<MarketMessage>,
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

    /// 将消息非阻塞地放入内存队列。返回 `false` 表示队列已满或 writer 已停止；
    /// 返回 `true` 只代表入队成功，不代表 WebSocket 对端已收到。
    pub fn send(&self, message: MarketMessage) -> bool {
        match self.sender.try_send(message) {
            Ok(()) => {
                self.health.enqueued.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(TrySendError::Full(_)) => {
                self.health.dropped.fetch_add(1, Ordering::Relaxed);
                tracing::warn!("WS 推送队列已满，丢弃消息");
                false
            }
            Err(TrySendError::Closed(_)) => {
                self.health.failed.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// 推送健康计数句柄。
    pub fn health(&self) -> Arc<PushHealth> {
        Arc::clone(&self.health)
    }
}

async fn run_writer(
    ws_url: String,
    mut receiver: Receiver<MarketMessage>,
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
                    health.reconnects.fetch_add(1, Ordering::Relaxed);
                    next_backoff = Duration::from_secs(backoff.initial_secs.max(1));
                    tracing::info!(url = %ws_url, "WS 已连接");
                }
                Err(err) => {
                    health.failed.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!(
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
                let Some(message) = maybe_message else {
                    break;
                };
                let json = match serde_json::to_string(&message) {
                    Ok(json) => json,
                    Err(err) => {
                        tracing::error!(error = %err, "消息序列化失败，丢弃");
                        health.failed.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                };

                if let Err(err) = socket.send(Message::Text(json.into())).await {
                    health.failed.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!(error = %err, "WS 发送失败，丢弃当前消息并准备重连");
                    ws = None;
                    tokio::time::sleep(next_backoff).await;
                    next_backoff = grow_backoff(next_backoff, &backoff);
                } else {
                    health.sent.fetch_add(1, Ordering::Relaxed);
                }
            }
            frame = socket.next() => {
                match frame {
                    Some(Ok(_)) => {
                        // 协议只要求 spider 发消息帧；收到服务端帧时忽略。
                    }
                    Some(Err(err)) => {
                        health.failed.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(error = %err, "WS 读错误，准备重连");
                        ws = None;
                        tokio::time::sleep(next_backoff).await;
                        next_backoff = grow_backoff(next_backoff, &backoff);
                    }
                    None => {
                        tracing::warn!("WS 连接被服务端关闭，准备重连");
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
    use market_protocol::types::{Quote, Tick};
    use market_protocol::{Market, Symbol};

    #[test]
    fn serializes_market_message_as_single_line_json() {
        let msg = MarketMessage::Quote {
            symbol: Symbol::new(Market::A, "560010"),
            data: Quote {
                ts: 1,
                price: 3.2,
                open: 3.1,
                high: 3.3,
                low: 3.0,
                pre_close: 3.0,
                volume: 100.0,
                amount: 320.0,
                in_vol: None,
                out_vol: None,
            },
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert!(json.starts_with(r#"{"type":"quote""#));
        assert!(!json.contains('\n'));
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
        let message = || MarketMessage::Tick {
            symbol: Symbol::new(Market::A, "560010"),
            data: Tick {
                ts: 1,
                price: 1.0,
                volume: 1.0,
                buy_price: None,
                sell_price: None,
                inout_flag: None,
                serial: 1,
            },
        };

        assert!(client.send(message()));
        assert!(!client.send(message()));
        assert_eq!(client.health().enqueued(), 1);
        assert_eq!(client.health().dropped(), 1);
        assert_eq!(client.health().sent(), 0);
    }

    #[tokio::test]
    async fn send_queues_even_when_server_down() {
        // 不应 panic；writer 在后台不断重连，send 只是入队。
        let client = PushClient::new("ws://127.0.0.1:1/ws".into(), ReconnectBackoff::default());
        let ok = client.send(MarketMessage::Tick {
            symbol: Symbol::new(Market::A, "560010"),
            data: Tick {
                ts: 1,
                price: 1.0,
                volume: 1.0,
                buy_price: None,
                sell_price: None,
                inout_flag: None,
                serial: 1,
            },
        });
        assert!(ok);
        // 给后台 writer 一点时间执行连接失败路径，不崩溃。
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
