//! M20 验收测试：东财第三源并发单只请求 + 终态早退 + 保持请求顺序（wiremock，非 PG）。
//!
//! 契约见 `TODO-M20.md` §0 / §3：
//! - 5 标的 × 200ms 延迟经 `FallbackChain(source_timeout_ms=800)` 的 `fetch_quote_data`
//!   返回 `Ok(5)`，顺序 == 请求顺序，耗时 < 800ms（串行实现 ≈ 1000ms → 超时 Err）；
//! - 乱序延迟（300/20/100ms）仍按请求顺序返回；
//! - 任一标的 HTTP 500（Err）或 `data:null`（缺标的 → Unavailable）立即早退 abort
//!   其余在途请求（< 1s 返回，不等 3s 慢请求）；
//! - 空请求 `Ok(vec![])` 且不发 HTTP；单只成功保持既有解析语义。
//!
//! red 阶段（当前 `fetch_quotes_inner` 串行）预期失败：
//! - 5 × 200ms 超 800ms 预算 → `Err(Transport("eastmoney 超时（800 ms）"))`；
//! - 两个早退用例会等满 3s 慢请求 → `< 1s` 断言失败。

use market_protocol::v1::{Market, Symbol};
use std::time::Duration;
use stock_a_spider::source::eastmoney::EastmoneySource;
use stock_a_spider::source::fallback::FallbackChain;
use stock_a_spider::source::{QuoteSource, SourceError};
use stock_a_spider::symbol::symbol;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BASE_TS_SECS: i64 = 1_787_904_716; // 2026-08-28 16:11:56 +08:00

fn a_symbol(code: &str) -> Symbol {
    symbol(Market::A, code)
}

/// 测试用标的均为 6 开头 → 东财 secid 市场号 `1`。
fn sh_secid(code: &str) -> String {
    format!("1.{code}")
}

/// 按 `src/source/eastmoney.rs::parse_eastmoney` 现有字段构造合法单只响应。
fn eastmoney_body(code: &str, price: f64, ts_secs: i64) -> String {
    let high = price + 0.1;
    let low = price - 0.1;
    let pre_close = price - 0.05;
    format!(
        r#"{{"rc":0,"rt":4,"data":{{"f43":{price},"f44":{high},"f45":{low},"f46":{price},"f47":1000,"f48":1000000.0,"f49":400,"f57":"{code}","f58":"测试证券","f60":{pre_close},"f86":{ts_secs}}}}}"#
    )
}

async fn mount_quote(mock: &MockServer, code: &str, price: f64, ts_secs: i64, delay: Duration) {
    let body = eastmoney_body(code, price, ts_secs);
    Mock::given(method("GET"))
        .and(path("/api/qt/stock/get"))
        .and(query_param("secid", sh_secid(code)))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(delay)
                .set_body_raw(body, "application/json"),
        )
        .mount(mock)
        .await;
}

fn chain_over(source: EastmoneySource) -> FallbackChain {
    FallbackChain::new(vec![Box::new(source)]).with_source_timeout(Duration::from_millis(800))
}

#[tokio::test]
async fn five_symbols_each_200ms_finish_within_800ms_budget_in_request_order() {
    let mock = MockServer::start().await;
    let codes = ["600000", "600001", "600002", "600003", "600004"];
    for (i, code) in codes.iter().enumerate() {
        mount_quote(
            &mock,
            code,
            10.0 + 0.1 * i as f64,
            BASE_TS_SECS + i as i64,
            Duration::from_millis(200),
        )
        .await;
    }
    let symbols: Vec<Symbol> = codes.iter().map(|code| a_symbol(code)).collect();
    let chain = chain_over(EastmoneySource::new(mock.uri()));

    let started = tokio::time::Instant::now();
    let data = chain
        .fetch_quote_data(&symbols)
        .await
        .unwrap_or_else(|e| panic!("5 标的 × 200ms 应在 800ms 预算内并发完成，实际 Err: {e}"));
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_millis(800),
        "并发墙钟应 ≈ 最慢单只 200ms（< 800ms 预算），实际 {elapsed:?}"
    );
    assert_eq!(data.len(), 5);
    for (i, item) in data.iter().enumerate() {
        let want_price = 10.0 + 0.1 * i as f64;
        assert_eq!(
            item.quote.price,
            Some(want_price),
            "第 {i} 项价格/顺序错：期望 {want_price}（对应 {}）",
            codes[i]
        );
        assert_eq!(
            item.quote.ts,
            Some((BASE_TS_SECS + i as i64) * 1000),
            "第 {i} 项 ts 应对应 {}",
            codes[i]
        );
        assert_eq!(item.snapshot, None, "东财不提供盘口快照，应为 None");
    }
    let health = chain.health();
    assert_eq!(health.ok_cycles("eastmoney"), 1);
    assert_eq!(health.err_cycles("eastmoney"), 0);
}

#[tokio::test]
async fn out_of_order_completion_still_returns_request_order() {
    let mock = MockServer::start().await;
    let codes = ["600000", "600001", "600002"];
    let delays_ms = [300u64, 20, 100];
    let prices = [10.0, 10.1, 10.2];
    for i in 0..codes.len() {
        mount_quote(
            &mock,
            codes[i],
            prices[i],
            BASE_TS_SECS + i as i64,
            Duration::from_millis(delays_ms[i]),
        )
        .await;
    }
    let symbols: Vec<Symbol> = codes.iter().map(|code| a_symbol(code)).collect();
    let chain = chain_over(EastmoneySource::new(mock.uri()));

    let started = tokio::time::Instant::now();
    let data = chain
        .fetch_quote_data(&symbols)
        .await
        .unwrap_or_else(|e| panic!("乱序延迟批应成功，实际 Err: {e}"));
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_millis(800),
        "并发最慢 300ms 应远小于 800ms 预算，实际 {elapsed:?}"
    );
    assert_eq!(data.len(), 3);
    for (i, item) in data.iter().enumerate() {
        assert_eq!(
            item.quote.price,
            Some(prices[i]),
            "第 {i} 项必须对应请求顺序 {}（不能按完成顺序返回）",
            codes[i]
        );
        assert_eq!(
            item.quote.ts,
            Some((BASE_TS_SECS + i as i64) * 1000),
            "第 {i} 项 ts 应对应 {}",
            codes[i]
        );
    }
}

#[tokio::test]
async fn http_error_aborts_slow_siblings_and_returns_err_under_1s() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/qt/stock/get"))
        .and(query_param("secid", sh_secid("600000")))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock)
        .await;
    mount_quote(
        &mock,
        "600001",
        10.1,
        BASE_TS_SECS + 1,
        Duration::from_secs(3),
    )
    .await;

    let source = EastmoneySource::new(mock.uri());
    let symbols = [a_symbol("600000"), a_symbol("600001")];

    let started = tokio::time::Instant::now();
    let err = source
        .fetch_quotes(&symbols)
        .await
        .expect_err("1 个 500 必须使整批失败，不能返回 partial 成功");
    let elapsed = started.elapsed();

    assert!(
        matches!(err, SourceError::Transport(_)),
        "500 应返回 Transport，实际 {err:?}"
    );
    assert!(
        err.to_string().contains("500"),
        "应返回 500 错误本身而非超时/其他，实际 {err}"
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "终态 Err 应立即 abort 3s 慢请求（< 1s 返回），实际 {elapsed:?}"
    );
}

#[tokio::test]
async fn missing_symbol_aborts_slow_siblings_and_returns_unavailable_under_1s() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/qt/stock/get"))
        .and(query_param("secid", sh_secid("600000")))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(r#"{"data":null}"#, "application/json"),
        )
        .mount(&mock)
        .await;
    mount_quote(
        &mock,
        "600001",
        10.1,
        BASE_TS_SECS + 1,
        Duration::from_secs(3),
    )
    .await;

    let source = EastmoneySource::new(mock.uri());
    let symbols = [a_symbol("600000"), a_symbol("600001")];

    let started = tokio::time::Instant::now();
    let err = source
        .fetch_quotes(&symbols)
        .await
        .expect_err("data:null（缺标的）必须使整批 Unavailable");
    let elapsed = started.elapsed();

    assert!(
        matches!(err, SourceError::Unavailable(_)),
        "缺标的应返回 Unavailable，实际 {err:?}"
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "缺标的终态应立即 abort 3s 慢请求（< 1s 返回），实际 {elapsed:?}"
    );
}

#[tokio::test]
async fn empty_request_returns_empty_without_http() {
    let mock = MockServer::start().await;
    // 匹配一切 GET：实现若发出任何请求都会被记录。
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock)
        .await;

    let source = EastmoneySource::new(mock.uri());
    let quotes = source.fetch_quotes(&[]).await.expect("空请求应直接 Ok");
    assert!(quotes.is_empty());

    let chain = chain_over(EastmoneySource::new(mock.uri()));
    let data = chain
        .fetch_quote_data(&[])
        .await
        .expect("链空请求应直接 Ok");
    assert!(data.is_empty());

    let requests = mock.received_requests().await.unwrap_or_default();
    assert!(
        requests.is_empty(),
        "空请求不应发任何 HTTP，实际收到 {} 个",
        requests.len()
    );
    assert_eq!(chain.health().ok_cycles("eastmoney"), 0);
    assert_eq!(chain.health().err_cycles("eastmoney"), 0);
}

#[tokio::test]
async fn single_symbol_success_returns_quote_with_existing_parse_semantics() {
    let mock = MockServer::start().await;
    mount_quote(
        &mock,
        "600000",
        10.0,
        BASE_TS_SECS,
        Duration::from_millis(20),
    )
    .await;

    let chain = chain_over(EastmoneySource::new(mock.uri()));
    let data = chain
        .fetch_quote_data(&[a_symbol("600000")])
        .await
        .expect("单只应成功返回");

    assert_eq!(data.len(), 1);
    assert_eq!(data[0].snapshot, None);
    let q = &data[0].quote;
    assert_eq!(q.price, Some(10.0));
    assert_eq!(q.ts, Some(BASE_TS_SECS * 1000));
    assert_eq!(q.volume, Some(1000.0 * 100.0), "f47 手 → 股");
    assert_eq!(q.out_vol, Some(400.0 * 100.0), "f49 手 → 股");
    assert_eq!(q.in_vol, Some(600.0 * 100.0), "volume - out_vol");
}
