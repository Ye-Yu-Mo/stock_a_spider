//! psql 集成测试（默认 `#[ignore]`，需要 `TEST_DATABASE_URL` 指向可写数据库）。
//!
//! 运行：`TEST_DATABASE_URL=postgres://... cargo test --test db_integration -- --ignored`

use market_protocol::v1::{Kline, Market, Period, Quote, Symbol, Tick};

mod support;
use support::TestDb;

fn symbol(code: &str) -> Symbol {
    stock_a_spider::symbol::symbol(Market::A, code)
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn migration_is_idempotent_and_writes_are_idempotent() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    db.migrate().await.expect("second migrate should be no-op");

    let test_symbol = symbol("560010");

    db.upsert_symbol(&test_symbol).await.unwrap();

    let tick = Tick {
        ts: Some(1_787_880_600_000),
        price: Some(3.2),
        volume: Some(100.0),
        buy_price: None,
        sell_price: None,
        inout_flag: None,
        serial: Some(1),
    };
    db.insert_tick(&test_symbol, &tick).await.unwrap();
    db.insert_tick(&test_symbol, &tick).await.unwrap();

    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticks WHERE market = 'A' AND code = '560010' AND serial = 1",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(count, 1);

    let quote = Quote {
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
    };
    db.upsert_quote(&test_symbol, &quote).await.unwrap();
    let quote2 = Quote {
        ts: quote.ts.map(|t| t + 1),
        price: Some(3.21),
        ..quote
    };
    db.upsert_quote(&test_symbol, &quote2).await.unwrap();

    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM quotes WHERE market = 'A' AND code = '560010'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(rows, 1);

    let kline = Kline {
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
    };
    db.upsert_kline(&test_symbol, &kline).await.unwrap();
    let kline2 = Kline {
        close: Some(3.21),
        ..kline
    };
    db.upsert_kline(&test_symbol, &kline2).await.unwrap();

    let rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM klines WHERE market = 'A' AND code = '560010' AND period = '1m' AND ts = 1787880600000",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(rows, 1);
    test_db.cleanup().await;
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn retention_deletes_only_old_rows() {
    let test_db = TestDb::connect().await;
    let db = &test_db.db;
    let test_symbol = symbol("560011");

    let now = 1_787_880_600_000_i64;
    let old = now - 40 * 86_400_000;
    let tick_old = Tick {
        ts: Some(old),
        price: Some(1.0),
        volume: Some(1.0),
        buy_price: None,
        sell_price: None,
        inout_flag: None,
        serial: Some(1),
    };
    let tick_new = Tick {
        ts: Some(now),
        price: Some(2.0),
        volume: Some(2.0),
        buy_price: None,
        sell_price: None,
        inout_flag: None,
        serial: Some(2),
    };
    db.insert_tick(&test_symbol, &tick_old).await.unwrap();
    db.insert_tick(&test_symbol, &tick_new).await.unwrap();

    let stats = db.retention(30, 365, now).await.unwrap();
    assert!(stats.ticks_deleted >= 1);

    let old_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticks WHERE market = 'A' AND code = '560011' AND ts = $1",
    )
    .bind(old)
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(old_rows, 0);

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM ticks WHERE market = 'A' AND code = '560011'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(remaining, 1);
    test_db.cleanup().await;
}
