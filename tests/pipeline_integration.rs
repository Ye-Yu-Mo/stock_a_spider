//! Pipeline 到 mock WebSocket 的完整集成测试。

use futures_util::StreamExt;
use market_protocol::v1::{
    Kline, Level, Period, Quote, QuoteSnapshot, Symbol, TransportFrame, market_envelope,
    transport_frame,
};
use prost::Message as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use stock_a_spider::config::Config;
use stock_a_spider::pipeline::Pipeline;
use stock_a_spider::push::PushClient;
use stock_a_spider::source::{FallbackChain, QuoteData, QuoteSource, SourceError};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{WebSocketStream, accept_async};

mod support;
use support::TestDb;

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

#[derive(Clone)]
struct ErrorSource;

impl QuoteSource for ErrorSource {
    fn name(&self) -> &'static str {
        "failed-primary"
    }

    fn fetch_quotes(
        &self,
        _symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
        Box::pin(async { Err(SourceError::Unavailable("primary down".into())) })
    }
}

type QuoteDataSequence = Arc<Mutex<Vec<Result<Vec<QuoteData>, SourceError>>>>;

#[derive(Clone)]
struct SequenceSource {
    values: QuoteDataSequence,
}

impl QuoteSource for SequenceSource {
    fn name(&self) -> &'static str {
        "snapshot-secondary"
    }

    fn fetch_quotes(
        &self,
        _symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn fetch_quote_data(
        &self,
        _symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<QuoteData>, SourceError>> + Send>> {
        let result = self.values.lock().expect("sequence lock").remove(0);
        Box::pin(async move { result })
    }
}

fn quote(ts: i64, price: f64, volume: f64) -> Quote {
    Quote {
        ts: Some(ts),
        price: Some(price),
        open: Some(price),
        high: Some(price),
        low: Some(price),
        pre_close: Some(price),
        volume: Some(volume),
        amount: Some(price * volume),
        in_vol: None,
        out_vol: None,
    }
}

fn quote_data(ts: i64, price: f64, volume: f64) -> QuoteData {
    QuoteData {
        quote: quote(ts, price, volume),
        snapshot: Some(QuoteSnapshot {
            ts: Some(ts),
            bids: vec![Level {
                price: Some(price - 0.01),
                volume: Some(100.0),
            }],
            asks: vec![Level {
                price: Some(price + 0.01),
                volume: Some(200.0),
            }],
        }),
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn pipeline_forwards_snapshot_after_persistence_and_failover() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (ready_tx, ready_rx) = oneshot::channel();
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept ws");
        let mut ws: WebSocketStream<TcpStream> = accept_async(stream).await.expect("handshake");
        let mut messages = Vec::new();
        while messages.len() < 7 {
            match ws.next().await {
                Some(Ok(Message::Binary(bytes))) => {
                    messages.push(TransportFrame::decode(&bytes[..]).expect("decode frame"));
                }
                Some(Ok(_)) => {}
                Some(Err(err)) => panic!("ws read error: {err}"),
                None => break,
            }
        }
        ready_tx.send(()).expect("notify received all frames");
        shutdown_rx.await.expect("wait for client shutdown");
        drop(ws);
        messages
    });

    let t0 = 1_787_880_600_000_i64;
    let secondary = SequenceSource {
        values: Arc::new(Mutex::new(vec![
            Ok(vec![quote_data(t0, 3.20, 100.0)]),
            Ok(vec![quote_data(t0, 3.20, 100.0)]),
            Ok(vec![quote_data(t0 + 60_000, 3.21, 150.0)]),
        ])),
    };
    let chain = Arc::new(FallbackChain::new(vec![
        Box::new(ErrorSource),
        Box::new(secondary),
    ]));
    let health = chain.health();

    let config = Config {
        watchlist: vec![stock_a_spider::config::SymbolConfig {
            market: "A".into(),
            code: "560012".into(),
        }],
        periods: vec!["1m".into()],
        ..Config::default()
    };
    let push = PushClient::new(
        format!("ws://{addr}/ws"),
        stock_a_spider::config::ReconnectBackoff {
            initial_secs: 1,
            max_secs: 1,
            factor: 1.0,
        },
    );
    let push_health = push.health();
    let mut pipeline = Pipeline::new(chain, db.clone(), config, push).expect("pipeline");
    pipeline.seed_at(t0).await.expect("seed pipeline");

    sqlx::query("ALTER TABLE quotes ADD CONSTRAINT pipeline_test_fail CHECK (price < 0)")
        .execute(db.pool())
        .await
        .expect("add failure constraint");
    assert!(pipeline.run_cycle(t0).await.is_err());

    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let klines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes, klines), (0, 0, 0));

    sqlx::query("ALTER TABLE quotes DROP CONSTRAINT pipeline_test_fail")
        .execute(db.pool())
        .await
        .expect("remove failure constraint");

    let first = pipeline.run_cycle(t0).await.expect("first cycle");
    assert_eq!(first.snapshots, 1);
    let second = pipeline.run_cycle(t0).await.expect("second cycle");
    assert_eq!(second.klines, 1);
    assert_eq!(second.snapshots, 1);
    assert_eq!(health.err_cycles("failed-primary"), 3);
    assert_eq!(health.ok_cycles("snapshot-secondary"), 3);

    let serials: Vec<i64> = sqlx::query_scalar("SELECT serial FROM ticks ORDER BY serial")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(serials, vec![1, 2]);

    ready_rx.await.expect("mock WS received all frames");
    for _ in 0..30 {
        if push_health.sent() >= 7 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(push_health.sent(), 7);

    drop(pipeline);
    shutdown_tx.send(()).expect("shutdown mock WS");
    let messages = tokio::time::timeout(std::time::Duration::from_secs(3), server)
        .await
        .expect("ws server timeout")
        .expect("ws server task failed");
    let kinds: Vec<&str> = messages.iter().map(frame_kind).collect();
    assert_eq!(
        kinds,
        vec![
            "quote",
            "tick",
            "quote_snapshot",
            "quote",
            "tick",
            "kline",
            "quote_snapshot"
        ]
    );
    test_db.cleanup().await;
}

/// 节假日场景：来源返回上一交易日的 quote 时，不得写入任何数据，也不得覆盖已收盘日线。
#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn stale_quote_does_not_overwrite_closed_daily_kline() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;

    // 2026-08-28 09:30 +08:00；前一日为 2026-08-27。
    let now = 1_787_880_600_000_i64;
    let today_start = now - 34_200_000; // 09:30 → 当日 00:00
    let prev_day_start = today_start - 86_400_000;
    let prev_quote_ts = prev_day_start + 36_000_000; // 前一日 10:00

    let symbol = stock_a_spider::symbol::symbol(market_protocol::v1::Market::A, "560012");

    db.upsert_kline(
        &symbol,
        &Kline {
            ts: Some(prev_day_start),
            period: Some(Period::D1 as i32),
            open: Some(3.20),
            high: Some(3.20),
            low: Some(3.20),
            close: Some(3.20),
            volume: Some(999.0),
            amount: Some(999.0),
            turnover: None,
            pre_close: None,
        },
    )
    .await
    .expect("seed closed daily kline");

    let secondary = SequenceSource {
        values: Arc::new(Mutex::new(vec![
            // 第一轮：上一交易日的陈旧行情。
            Ok(vec![quote_data(prev_quote_ts, 3.20, 999.0)]),
            // 第二轮：当日行情。
            Ok(vec![quote_data(now + 60_000, 3.30, 1_500.0)]),
        ])),
    };
    let chain = Arc::new(FallbackChain::new(vec![Box::new(secondary)]));

    let config = Config {
        watchlist: vec![stock_a_spider::config::SymbolConfig {
            market: "A".into(),
            code: "560012".into(),
        }],
        periods: vec!["1d".into()],
        ..Config::default()
    };
    let push = PushClient::new(
        "ws://127.0.0.1:9/ws".into(),
        stock_a_spider::config::ReconnectBackoff {
            initial_secs: 1,
            max_secs: 1,
            factor: 1.0,
        },
    );
    let mut pipeline = Pipeline::new(chain, db.clone(), config, push).expect("pipeline");
    pipeline.seed_at(now).await.expect("seed pipeline");

    let stale = pipeline.run_cycle(now).await.expect("stale cycle");
    assert_eq!(stale.stale, 1);
    assert_eq!(stale.quotes, 0);

    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes), (0, 0));

    let closed_volume: f64 = sqlx::query_scalar("SELECT volume FROM klines WHERE ts = $1")
        .bind(prev_day_start)
        .fetch_one(db.pool())
        .await
        .expect("closed daily kline still present");
    assert_eq!(closed_volume, 999.0, "已收盘日线不得被陈旧行情覆盖");

    let fresh = pipeline.run_cycle(now).await.expect("fresh cycle");
    assert_eq!(fresh.stale, 0);
    assert_eq!(fresh.quotes, 1);

    let ticks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ticks")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let quotes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quotes")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((ticks, quotes), (1, 1));

    let today_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM klines WHERE ts = $1")
        .bind(today_start)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(today_rows, 1, "当日行情应正常生成当日日线");

    test_db.cleanup().await;
}
