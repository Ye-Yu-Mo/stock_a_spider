//! 本地 mock WS server 集成测试：验证 PushClient 按 protobuf binary 消息帧发送。

use futures_util::StreamExt;
use market_protocol::v1::{
    Kline, Level, Market, Period, Quote, QuoteSnapshot, Symbol, Tick, TransportFrame,
    market_envelope, transport_frame,
};
use prost::Message as _;
use std::time::Duration;
use stock_a_spider::config::ReconnectBackoff;
use stock_a_spider::push::PushClient;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{WebSocketStream, accept_async};

fn symbol() -> Symbol {
    stock_a_spider::symbol::symbol(Market::A, "560010")
}

/// 从 `TransportFrame` 提取行情载荷种类，供断言消息顺序。
fn frame_kind(frame: &TransportFrame) -> &'static str {
    match &frame.payload {
        Some(transport_frame::Payload::Market(envelope)) => match &envelope.payload {
            Some(market_envelope::Payload::Quote(_)) => "quote",
            Some(market_envelope::Payload::Tick(_)) => "tick",
            Some(market_envelope::Payload::Kline(_)) => "kline",
            Some(market_envelope::Payload::QuoteSnapshot(_)) => "quote_snapshot",
            None => "unknown",
        },
        _ => "unknown",
    }
}

fn tick_serial(frame: &TransportFrame) -> i64 {
    match &frame.payload {
        Some(transport_frame::Payload::Market(envelope)) => match &envelope.payload {
            Some(market_envelope::Payload::Tick(tick)) => tick.serial.expect("tick serial present"),
            other => panic!("expected tick, got {other:?}"),
        },
        _ => panic!("expected market frame"),
    }
}

#[tokio::test]
async fn mock_webserver_receives_quote_tick_kline_in_order() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ws_url = format!("ws://{addr}/ws");

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept ws");
        let mut ws: WebSocketStream<TcpStream> = accept_async(stream).await.expect("ws handshake");
        let mut frames = Vec::new();
        while frames.len() < 4 {
            match ws.next().await {
                Some(Ok(Message::Binary(bytes))) => {
                    frames.push(TransportFrame::decode(&bytes[..]).expect("decode frame"));
                }
                Some(Ok(_)) => {}
                Some(Err(err)) => panic!("ws read error: {err}"),
                None => break,
            }
        }
        frames
    });

    let client = PushClient::new(
        ws_url,
        ReconnectBackoff {
            initial_secs: 1,
            max_secs: 1,
            factor: 1.0,
        },
    );

    let symbol = symbol();
    let health = client.health();
    client.send_quote(
        &symbol,
        &Quote {
            ts: Some(1_787_880_600_000),
            price: Some(3.2),
            open: Some(3.1),
            high: Some(3.3),
            low: Some(3.0),
            pre_close: Some(3.0),
            volume: Some(100.0),
            amount: Some(320.0),
            in_vol: None,
            out_vol: None,
        },
    );
    client.send_tick(
        &symbol,
        &Tick {
            ts: Some(1_787_880_600_000),
            price: Some(3.2),
            volume: Some(100.0),
            buy_price: None,
            sell_price: None,
            inout_flag: None,
            serial: Some(1),
        },
    );
    client.send_kline(
        &symbol,
        &Kline {
            ts: Some(1_787_880_600_000),
            period: Some(Period::M1 as i32),
            open: Some(3.1),
            high: Some(3.3),
            low: Some(3.0),
            close: Some(3.2),
            volume: Some(100.0),
            amount: Some(320.0),
            turnover: None,
            pre_close: None,
        },
    );

    client.send_snapshot(
        &symbol,
        &QuoteSnapshot {
            ts: Some(1_787_880_600_000),
            bids: vec![Level {
                price: Some(3.19),
                volume: Some(100.0),
            }],
            asks: vec![Level {
                price: Some(3.21),
                volume: Some(200.0),
            }],
        },
    );

    let frames = tokio::time::timeout(Duration::from_secs(3), server)
        .await
        .expect("mock ws server timeout")
        .expect("mock ws server panicked");

    for _ in 0..30 {
        if health.sent() >= 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(health.enqueued(), 4);
    assert_eq!(health.sent(), 4);
    assert_eq!(health.failed(), 0);
    assert_eq!(health.connect_failures(), 0);
    assert_eq!(health.dropped(), 0);

    assert_eq!(frames.len(), 4);
    let kinds: Vec<&str> = frames.iter().map(frame_kind).collect();
    assert_eq!(kinds, vec!["quote", "tick", "kline", "quote_snapshot"]);
    match &frames[3].payload {
        Some(transport_frame::Payload::Market(envelope)) => match &envelope.payload {
            Some(market_envelope::Payload::QuoteSnapshot(snapshot)) => {
                assert_eq!(
                    snapshot.bids[0],
                    Level {
                        price: Some(3.19),
                        volume: Some(100.0)
                    }
                );
                assert_eq!(
                    snapshot.asks[0],
                    Level {
                        price: Some(3.21),
                        volume: Some(200.0)
                    }
                );
            }
            other => panic!("expected quote snapshot, got {other:?}"),
        },
        other => panic!("expected market frame, got {other:?}"),
    }
}

#[tokio::test]
async fn reconnect_continues_serial_without_reset() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ws_url = format!("ws://{addr}/ws");
    let (first_tx, first_rx) = tokio::sync::oneshot::channel();

    let server = tokio::spawn(async move {
        // 第一次连接：收到第一条 tick 后主动断开。
        let (stream, _) = listener.accept().await.expect("accept first ws");
        let mut ws: WebSocketStream<TcpStream> =
            accept_async(stream).await.expect("first ws handshake");
        let first = match ws.next().await {
            Some(Ok(Message::Binary(bytes))) => {
                TransportFrame::decode(&bytes[..]).expect("decode first frame")
            }
            other => panic!("unexpected first frame: {other:?}"),
        };
        first_tx.send(first).expect("send first frame");
        drop(ws);

        // 第二次连接：重连后收到续接 serial 的消息。
        let (stream, _) = listener.accept().await.expect("accept second ws");
        let mut ws: WebSocketStream<TcpStream> =
            accept_async(stream).await.expect("second ws handshake");
        match ws.next().await {
            Some(Ok(Message::Binary(bytes))) => {
                TransportFrame::decode(&bytes[..]).expect("decode second frame")
            }
            other => panic!("unexpected second frame: {other:?}"),
        }
    });

    let client = PushClient::new(
        ws_url,
        ReconnectBackoff {
            initial_secs: 1,
            max_secs: 1,
            factor: 1.0,
        },
    );
    let symbol = symbol();
    let health = client.health();

    let tick = |serial: i64| Tick {
        ts: Some(1_787_880_600_000 + serial),
        price: Some(3.2),
        volume: Some(1.0),
        buy_price: None,
        sell_price: None,
        inout_flag: None,
        serial: Some(serial),
    };

    // 等待首次连接成功，记录基线，用于区分“首次连接”和“断线重连”。
    for _ in 0..30 {
        if health.reconnects() >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(health.reconnects() >= 1, "initial ws connect should happen");
    let initial_connections = health.reconnects();

    client.send_tick(&symbol, &tick(1));
    let first = tokio::time::timeout(Duration::from_secs(3), first_rx)
        .await
        .expect("first frame timeout")
        .expect("first frame channel closed");
    assert_eq!(tick_serial(&first), 1);

    // writer 主动监听连接关闭，无需探测消息即可重连。
    for _ in 0..30 {
        if health.reconnects() > initial_connections {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        health.reconnects() > initial_connections,
        "PushClient should reconnect after server drop"
    );

    // 重连成功后，serial 继续递增，不回退到 1。
    client.send_tick(&symbol, &tick(2));
    let second = tokio::time::timeout(Duration::from_secs(3), server)
        .await
        .expect("second frame timeout")
        .expect("mock ws server panicked");
    assert_eq!(tick_serial(&second), 2);
    assert_eq!(health.failed(), 0);
    assert_eq!(health.connect_failures(), 0);
    assert!(health.read_failures() >= 1);
}
