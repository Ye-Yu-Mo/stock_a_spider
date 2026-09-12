use encoding_rs::GBK;
use market_protocol::v1::{Level, Market, Symbol};
use stock_a_spider::source::QuoteSource;
use stock_a_spider::source::sina::{SinaSource, parse_sina_with_snapshot};
use stock_a_spider::source::tencent::{TencentSource, parse_tencent_with_snapshot};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn decode_gbk(bytes: &[u8]) -> String {
    let (text, _, _) = GBK.decode(bytes);
    text.into_owned()
}

fn symbol(code: &str) -> Symbol {
    stock_a_spider::symbol::symbol(Market::A, code)
}

#[test]
fn tencent_fixture_parses_five_book_levels() {
    let body = decode_gbk(include_bytes!("fixtures/tencent_560010.gbk"));
    let (code, quote, snapshot) = parse_tencent_with_snapshot(&body, 1_787_846_400_000)
        .expect("Tencent fixture should parse")
        .remove(0);

    assert_eq!(code, "560010");
    assert_eq!(quote.price, Some(3.208));
    assert_eq!(snapshot.ts, quote.ts);
    assert_eq!(
        snapshot.bids,
        vec![
            Level {
                price: Some(3.207),
                volume: Some(35_500.0)
            },
            Level {
                price: Some(3.206),
                volume: Some(2_400.0)
            },
            Level {
                price: Some(3.205),
                volume: Some(62_300.0)
            },
            Level {
                price: Some(3.204),
                volume: Some(5_300.0)
            },
            Level {
                price: Some(3.203),
                volume: Some(63_200.0)
            },
        ]
    );
    assert_eq!(
        snapshot.asks,
        vec![
            Level {
                price: Some(3.208),
                volume: Some(167_100.0)
            },
            Level {
                price: Some(3.211),
                volume: Some(21_000.0)
            },
            Level {
                price: Some(3.212),
                volume: Some(62_500.0)
            },
            Level {
                price: Some(3.213),
                volume: Some(98_300.0)
            },
            Level {
                price: Some(3.214),
                volume: Some(97_300.0)
            },
        ]
    );
}

#[test]
fn sina_fixture_parses_five_book_levels_in_share_units() {
    let body = decode_gbk(include_bytes!("fixtures/sina_560010.gbk"));
    let (code, quote, snapshot) = parse_sina_with_snapshot(&body)
        .expect("Sina fixture should parse")
        .remove(0);

    assert_eq!(code, "560010");
    assert_eq!(quote.price, Some(3.208));
    assert_eq!(snapshot.ts, quote.ts);
    assert_eq!(
        snapshot.bids,
        vec![
            Level {
                price: Some(3.207),
                volume: Some(35_500.0)
            },
            Level {
                price: Some(3.207),
                volume: Some(2_400.0)
            },
            Level {
                price: Some(3.206),
                volume: Some(62_300.0)
            },
            Level {
                price: Some(3.205),
                volume: Some(5_300.0)
            },
            Level {
                price: Some(3.204),
                volume: Some(63_200.0)
            },
        ]
    );
    assert_eq!(
        snapshot.asks,
        vec![
            Level {
                price: Some(3.208),
                volume: Some(167_100.0)
            },
            Level {
                price: Some(3.208),
                volume: Some(21_000.0)
            },
            Level {
                price: Some(3.211),
                volume: Some(62_500.0)
            },
            Level {
                price: Some(3.212),
                volume: Some(98_300.0)
            },
            Level {
                price: Some(3.213),
                volume: Some(97_300.0)
            },
        ]
    );
}

#[test]
fn sina_standard_layout_maps_price_and_volume_pairs() {
    let mut fields = vec![String::new(); 32];
    fields[1] = "3.1".into();
    fields[2] = "3.0".into();
    fields[3] = "3.2".into();
    fields[4] = "3.3".into();
    fields[5] = "2.9".into();
    fields[6] = "3.19".into();
    fields[7] = "3.21".into();
    fields[8] = "1000".into();
    fields[9] = "3200".into();
    fields[10] = "100".into();
    fields[11] = "3.18".into();
    fields[12] = "200".into();
    fields[13] = "3.17".into();
    fields[14] = "300".into();
    fields[15] = "3.16".into();
    fields[16] = "400".into();
    fields[17] = "3.15".into();
    fields[18] = "500".into();
    fields[19] = "600".into();
    fields[20] = "3.22".into();
    fields[21] = "700".into();
    fields[22] = "3.23".into();
    fields[23] = "800".into();
    fields[24] = "3.24".into();
    fields[25] = "900".into();
    fields[26] = "3.25".into();
    fields[27] = "1000".into();
    fields[30] = "2026-08-28".into();
    fields[31] = "10:00:00".into();
    let body = format!("var hq_str_sh560010=\"{}\";", fields.join(","));

    let (_, _, snapshot) = parse_sina_with_snapshot(&body).unwrap().remove(0);
    assert_eq!(
        snapshot.bids[0],
        Level {
            price: Some(3.19),
            volume: Some(100.0)
        }
    );
    assert_eq!(
        snapshot.bids[4],
        Level {
            price: Some(3.15),
            volume: Some(500.0)
        }
    );
    assert_eq!(
        snapshot.asks[0],
        Level {
            price: Some(3.21),
            volume: Some(600.0)
        }
    );
    assert_eq!(
        snapshot.asks[4],
        Level {
            price: Some(3.25),
            volume: Some(1000.0)
        }
    );
}

#[tokio::test]
async fn tencent_http_fetch_returns_quote_and_snapshot_together() {
    let mock = MockServer::start().await;
    let fixture = include_bytes!("fixtures/tencent_560010.gbk");
    Mock::given(method("GET"))
        .and(path("/q=sh560010"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(fixture, "text/plain"))
        .mount(&mock)
        .await;

    let source = TencentSource::new(mock.uri());
    let data = source
        .fetch_quote_data(&[symbol("560010")])
        .await
        .expect("HTTP fixture should parse");
    assert_eq!(data.len(), 1);
    let snapshot = data[0].snapshot.as_ref().expect("snapshot is present");
    assert_eq!(snapshot.ts, data[0].quote.ts);
    assert_eq!(snapshot.bids.len(), 5);
    assert_eq!(snapshot.asks.len(), 5);
    mock.verify().await;
}

#[test]
fn missing_book_levels_are_legal_and_zero_volume_is_preserved() {
    let mut fields = vec![String::new(); 38];
    fields[2] = "560010".into();
    fields[3] = "3.2".into();
    fields[30] = "20260828100000".into();
    fields[9] = "3.199".into();
    fields[10] = "0".into();
    let body = format!("v_sh560010=\"{}\";", fields.join("~"));

    let (_, _, snapshot) = parse_tencent_with_snapshot(&body, 0)
        .expect("one book level is legal")
        .remove(0);
    assert_eq!(
        snapshot.bids,
        vec![Level {
            price: Some(3.199),
            volume: Some(0.0)
        }]
    );
    assert!(snapshot.asks.is_empty());
}

#[test]
fn malformed_book_number_is_parse_error() {
    let mut fields = vec![String::new(); 38];
    fields[2] = "560010".into();
    fields[3] = "3.2".into();
    fields[30] = "20260828100000".into();
    fields[9] = "bad".into();
    fields[10] = "1".into();
    let body = format!("v_sh560010=\"{}\";", fields.join("~"));

    assert!(parse_tencent_with_snapshot(&body, 0).is_err());
}

#[tokio::test]
async fn sina_http_fetch_returns_snapshot_with_referer_path() {
    let mock = MockServer::start().await;
    let fixture = include_bytes!("fixtures/sina_560010.gbk");
    Mock::given(method("GET"))
        .and(path("/list=sh560010"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(fixture, "text/plain"))
        .mount(&mock)
        .await;

    let source = SinaSource::new(mock.uri());
    let data = source
        .fetch_quote_data(&[symbol("560010")])
        .await
        .expect("HTTP fixture should parse");
    assert_eq!(data.len(), 1);
    assert_eq!(data[0].snapshot.as_ref().unwrap().bids.len(), 5);
    assert_eq!(data[0].snapshot.as_ref().unwrap().asks.len(), 5);
    mock.verify().await;
}
