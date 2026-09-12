//! 三源真实 fixture 一致性测试。
//!
//! 用真实 fixture 验证：
//! - OHLC/amount 三源完全一致；
//! - volume 腾讯/东财按手取整、新浪按股精确，允许 ≤1 手（100 股）的精度差；
//! - 东财 f49 外盘解析后与腾讯外盘一致。

use encoding_rs::GBK;
use market_protocol::v1::Market;
use stock_a_spider::source::QuoteSource;
use stock_a_spider::source::eastmoney::parse_eastmoney;
use stock_a_spider::source::sina::{SinaSource, parse_sina, parse_sina_with_snapshot};
use stock_a_spider::source::tencent::{TencentSource, parse_tencent, parse_tencent_with_snapshot};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DAY_START: i64 = 1_787_846_400_000; // 2026-08-28 00:00:00 +08:00

fn decode_gbk(bytes: &[u8]) -> String {
    let (text, _, _) = GBK.decode(bytes);
    text.into_owned()
}

#[test]
fn three_sources_real_fixtures_agree_within_volume_precision() {
    let t_bytes = include_bytes!("fixtures/tencent_560010.gbk");
    let t_body = decode_gbk(t_bytes);
    let (_, t) = parse_tencent(&t_body, DAY_START).unwrap().remove(0);

    let s_bytes = include_bytes!("fixtures/sina_560010.gbk");
    let s_body = decode_gbk(s_bytes);
    let (_, s) = parse_sina(&s_body).unwrap().remove(0);

    let e_body = include_str!("fixtures/eastmoney_560010.json");
    let (_, e) = parse_eastmoney(e_body).unwrap().unwrap();

    for (name, q) in [("tencent", &t), ("sina", &s), ("eastmoney", &e)] {
        assert_eq!(q.price, Some(3.208), "{name} price");
        assert_eq!(q.open, Some(3.211), "{name} open");
        assert_eq!(q.high, Some(3.245), "{name} high");
        assert_eq!(q.low, Some(3.204), "{name} low");
        assert_eq!(q.pre_close, Some(3.220), "{name} pre_close");
        assert_eq!(q.amount, Some(428_272_326.0), "{name} amount");
    }

    // 腾讯/东财 volume 同源同值；新浪精确到股，允许 ±100 股粒度差。
    assert_eq!(t.volume, Some(132_886_000.0));
    assert_eq!(e.volume, Some(132_886_000.0));
    assert!(
        (t.volume.unwrap() - s.volume.unwrap()).abs() <= 100.0,
        "tencent/sina volume diff too large: {:?} vs {:?}",
        t.volume,
        s.volume
    );

    // 东财 f49 外盘应解析为与腾讯一致的外盘/内盘。
    assert_eq!(e.out_vol, Some(63_795_300.0));
    assert_eq!(e.in_vol, Some(69_090_700.0));
    assert_eq!(e.out_vol, t.out_vol);
    assert_eq!(e.in_vol, t.in_vol);

    // 新浪 hq_str 不提供内外盘，保持 None。
    assert_eq!(s.in_vol, None);
    assert_eq!(s.out_vol, None);

    // 真实 fixture 抓取时间不同，但同一交易日即可。
    assert!(
        (t.ts.unwrap() - s.ts.unwrap()).abs() < 86_400_000,
        "tencent/sina same day"
    );
    assert!(
        (t.ts.unwrap() - e.ts.unwrap()).abs() < 86_400_000,
        "tencent/eastmoney same day"
    );
}

#[test]
fn tencent_and_sina_book_snapshots_have_five_levels_and_matching_volumes() {
    let t_body = decode_gbk(include_bytes!("fixtures/tencent_560010.gbk"));
    let (_, _, t_snapshot) = parse_tencent_with_snapshot(&t_body, DAY_START)
        .unwrap()
        .remove(0);

    let s_body = decode_gbk(include_bytes!("fixtures/sina_560010.gbk"));
    let (_, _, s_snapshot) = parse_sina_with_snapshot(&s_body).unwrap().remove(0);

    assert_eq!(t_snapshot.bids.len(), 5);
    assert_eq!(t_snapshot.asks.len(), 5);
    assert_eq!(s_snapshot.bids.len(), 5);
    assert_eq!(s_snapshot.asks.len(), 5);
    // 两个源单位均已归一为股；采样时刻不同，价格允许随行情变化。
    assert_eq!(t_snapshot.bids[0].volume, s_snapshot.bids[0].volume);
    assert_eq!(t_snapshot.asks[0].volume, s_snapshot.asks[0].volume);
    assert!(
        t_snapshot
            .bids
            .iter()
            .all(|level| level.price.is_some_and(|p| p > 0.0))
    );
    assert!(
        t_snapshot
            .asks
            .iter()
            .all(|level| level.price.is_some_and(|p| p > 0.0))
    );
    assert!(
        s_snapshot
            .bids
            .iter()
            .all(|level| level.price.is_some_and(|p| p > 0.0))
    );
    assert!(
        s_snapshot
            .asks
            .iter()
            .all(|level| level.price.is_some_and(|p| p > 0.0))
    );
}

#[tokio::test]
async fn public_batch_sources_reject_duplicate_codes() {
    let t_mock = MockServer::start().await;
    let t_fixture = include_bytes!("fixtures/tencent_560010.gbk");
    let mut t_body = t_fixture.to_vec();
    t_body.push(b'\n');
    t_body.extend_from_slice(t_fixture);
    Mock::given(method("GET"))
        .and(path("/q=sh560010"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(t_body, "text/plain"))
        .mount(&t_mock)
        .await;
    let t_source = TencentSource::new(t_mock.uri());
    let t_error = t_source
        .fetch_quotes(&[stock_a_spider::symbol::symbol(Market::A, "560010")])
        .await
        .expect_err("Tencent duplicate code must fail");
    assert!(matches!(
        t_error,
        stock_a_spider::source::SourceError::Parse(_)
    ));

    let s_mock = MockServer::start().await;
    let s_fixture = include_bytes!("fixtures/sina_560010.gbk");
    let mut s_body = s_fixture.to_vec();
    s_body.push(b'\n');
    s_body.extend_from_slice(s_fixture);
    Mock::given(method("GET"))
        .and(path("/list=sh560010"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(s_body, "text/plain"))
        .mount(&s_mock)
        .await;
    let s_source = SinaSource::new(s_mock.uri());
    let s_error = s_source
        .fetch_quotes(&[stock_a_spider::symbol::symbol(Market::A, "560010")])
        .await
        .expect_err("Sina duplicate code must fail");
    assert!(matches!(
        s_error,
        stock_a_spider::source::SourceError::Parse(_)
    ));
}
