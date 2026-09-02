//! 三源真实 fixture 一致性测试。
//!
//! 用真实 fixture 验证：
//! - OHLC/amount 三源完全一致；
//! - volume 腾讯/东财按手取整、新浪按股精确，允许 ≤1 手（100 股）的精度差；
//! - 东财 f49 外盘解析后与腾讯外盘一致。

use encoding_rs::GBK;
use stock_a_spider::source::eastmoney::parse_eastmoney;
use stock_a_spider::source::sina::{parse_sina, parse_sina_with_snapshot};
use stock_a_spider::source::tencent::{parse_tencent, parse_tencent_with_snapshot};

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
        assert_eq!(q.price, 3.208, "{name} price");
        assert_eq!(q.open, 3.211, "{name} open");
        assert_eq!(q.high, 3.245, "{name} high");
        assert_eq!(q.low, 3.204, "{name} low");
        assert_eq!(q.pre_close, 3.220, "{name} pre_close");
        assert_eq!(q.amount, 428_272_326.0, "{name} amount");
    }

    // 腾讯/东财 volume 同源同值；新浪精确到股，允许 ±100 股粒度差。
    assert_eq!(t.volume, 132_886_000.0);
    assert_eq!(e.volume, 132_886_000.0);
    assert!(
        (t.volume - s.volume).abs() <= 100.0,
        "tencent/sina volume diff too large: {} vs {}",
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
    assert!((t.ts - s.ts).abs() < 86_400_000, "tencent/sina same day");
    assert!(
        (t.ts - e.ts).abs() < 86_400_000,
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
    assert!(t_snapshot.bids.iter().all(|level| level.price > 0.0));
    assert!(t_snapshot.asks.iter().all(|level| level.price > 0.0));
    assert!(s_snapshot.bids.iter().all(|level| level.price > 0.0));
    assert!(s_snapshot.asks.iter().all(|level| level.price > 0.0));
}
