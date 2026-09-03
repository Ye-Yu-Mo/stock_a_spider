use market_protocol::message::MarketMessage;
use market_protocol::types::Tick;
use market_protocol::{Market, Symbol};
use std::time::Duration;
use stock_a_spider::config::ReconnectBackoff;
use stock_a_spider::metrics::MetricsServer;
use stock_a_spider::push::PushClient;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn request(addr: std::net::SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut body = Vec::new();
    stream.read_to_end(&mut body).await.unwrap();
    String::from_utf8(body).unwrap()
}

#[tokio::test]
async fn metrics_endpoint_exposes_best_effort_health_snapshot() {
    let client =
        PushClient::new_with_capacity("ws://127.0.0.1:1/ws".into(), ReconnectBackoff::default(), 4);
    let server = MetricsServer::bind("127.0.0.1:0", client.clone())
        .await
        .unwrap();
    client.send(MarketMessage::Tick {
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

    let response = tokio::time::timeout(Duration::from_secs(1), request(server.addr(), "/metrics"))
        .await
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.contains("Content-Type: text/plain; version=0.0.4"));
    assert!(response.contains("spider_push_enqueued_total 1"));
    assert!(response.contains("spider_push_queue_capacity 4"));
    assert!(response.contains("spider_push_queue_depth 1"));

    let not_found = request(server.addr(), "/health").await;
    assert!(not_found.starts_with("HTTP/1.1 404 Not Found\r\n"));
    server.abort();
}

#[tokio::test]
async fn metrics_bind_failure_is_reported() {
    let client =
        PushClient::new_with_capacity("ws://127.0.0.1:1/ws".into(), ReconnectBackoff::default(), 1);
    let first = MetricsServer::bind("127.0.0.1:0", client.clone())
        .await
        .unwrap();
    let addr = first.addr();
    let second = MetricsServer::bind(&addr.to_string(), client).await;
    assert!(second.is_err());
    first.abort();
}
