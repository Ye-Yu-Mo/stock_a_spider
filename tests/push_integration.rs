//! 本地 mock WS server 集成测试：验证 PushClient 按消息帧发送。

use futures_util::StreamExt;
use market_protocol::message::MarketMessage;
use market_protocol::types::{Kline, Level, Period, Quote, QuoteSnapshot, Tick};
use market_protocol::{Market, Symbol};
use std::time::Duration;
use stock_a_spider::config::ReconnectBackoff;
use stock_a_spider::push::PushClient;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{WebSocketStream, accept_async};

#[tokio::test]
async fn mock_webserver_receives_quote_tick_kline_in_order() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ws_url = format!("ws://{addr}/ws");

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept ws");
        let mut ws: WebSocketStream<TcpStream> = accept_async(stream).await.expect("ws handshake");
        let mut texts = Vec::new();
        while texts.len() < 4 {
            match ws.next().await {
                Some(Ok(Message::Text(text))) => texts.push(text.to_string()),
                Some(Ok(_)) => {}
                Some(Err(err)) => panic!("ws read error: {err}"),
                None => break,
            }
        }
        texts
    });

    let client = PushClient::new(
        ws_url,
        ReconnectBackoff {
            initial_secs: 1,
            max_secs: 1,
            factor: 1.0,
        },
    );

    let symbol = Symbol::new(Market::A, "560010");
    let health = client.health();
    client.send(MarketMessage::Quote {
        symbol: symbol.clone(),
        data: Quote {
            ts: 1_787_880_600_000,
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
    });
    client.send(MarketMessage::Tick {
        symbol: symbol.clone(),
        data: Tick {
            ts: 1_787_880_600_000,
            price: 3.2,
            volume: 100.0,
            buy_price: None,
            sell_price: None,
            inout_flag: None,
            serial: 1,
        },
    });
    client.send(MarketMessage::Kline {
        symbol: symbol.clone(),
        data: Kline {
            ts: 1_787_880_600_000,
            period: Period::M1,
            open: 3.1,
            high: 3.3,
            low: 3.0,
            close: 3.2,
            volume: 100.0,
            amount: 320.0,
            turnover: None,
            pre_close: None,
        },
    });

    client.send(MarketMessage::QuoteSnapshot {
        symbol: symbol.clone(),
        data: QuoteSnapshot {
            ts: 1_787_880_600_000,
            bids: vec![Level {
                price: 3.19,
                volume: 100.0,
            }],
            asks: vec![Level {
                price: 3.21,
                volume: 200.0,
            }],
        },
    });

    let texts = tokio::time::timeout(Duration::from_secs(3), server)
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

    assert_eq!(texts.len(), 4);
    let kinds: Vec<&str> = texts
        .iter()
        .map(|text| {
            let msg: MarketMessage = serde_json::from_str(text).expect("valid market message");
            match msg {
                MarketMessage::Quote { .. } => "quote",
                MarketMessage::Tick { .. } => "tick",
                MarketMessage::Kline { .. } => "kline",
                MarketMessage::QuoteSnapshot { .. } => "quote_snapshot",
            }
        })
        .collect();
    assert_eq!(kinds, vec!["quote", "tick", "kline", "quote_snapshot"]);
    match serde_json::from_str::<MarketMessage>(&texts[3]).expect("valid snapshot") {
        MarketMessage::QuoteSnapshot { data, .. } => {
            assert_eq!(
                data.bids[0],
                Level {
                    price: 3.19,
                    volume: 100.0
                }
            );
            assert_eq!(
                data.asks[0],
                Level {
                    price: 3.21,
                    volume: 200.0
                }
            );
        }
        other => panic!("expected quote snapshot, got {other:?}"),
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
            Some(Ok(Message::Text(text))) => text.to_string(),
            other => panic!("unexpected first frame: {other:?}"),
        };
        first_tx.send(first).expect("send first frame");
        drop(ws);

        // 第二次连接：重连后收到续接 serial 的消息。
        let (stream, _) = listener.accept().await.expect("accept second ws");
        let mut ws: WebSocketStream<TcpStream> =
            accept_async(stream).await.expect("second ws handshake");
        match ws.next().await {
            Some(Ok(Message::Text(text))) => text.to_string(),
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
    let symbol = Symbol::new(Market::A, "560010");
    let health = client.health();

    let tick_msg = |serial: i64| MarketMessage::Tick {
        symbol: symbol.clone(),
        data: Tick {
            ts: 1_787_880_600_000 + serial,
            price: 3.2,
            volume: 1.0,
            buy_price: None,
            sell_price: None,
            inout_flag: None,
            serial,
        },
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

    client.send(tick_msg(1));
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
    client.send(tick_msg(2));
    let second = tokio::time::timeout(Duration::from_secs(3), server)
        .await
        .expect("second frame timeout")
        .expect("mock ws server panicked");
    assert_eq!(tick_serial(&second), 2);
    assert_eq!(health.failed(), 0);
    assert_eq!(health.connect_failures(), 0);
    assert!(health.read_failures() >= 1);
}

fn tick_serial(text: &str) -> i64 {
    let msg: MarketMessage = serde_json::from_str(text).expect("valid tick message");
    match msg {
        MarketMessage::Tick { data, .. } => data.serial,
        other => panic!("expected tick, got {other:?}"),
    }
}
