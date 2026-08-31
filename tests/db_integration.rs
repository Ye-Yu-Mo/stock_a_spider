//! psql 集成测试（默认 `#[ignore]`，需要 `TEST_DATABASE_URL` 指向可写数据库）。
//!
//! 运行：`TEST_DATABASE_URL=postgres://... cargo test --test db_integration -- --ignored`

use market_protocol::types::{Kline, Period, Quote, Tick};
use market_protocol::{Market, Symbol};
use std::env;
use stock_a_spider::db::Db;

fn dsn() -> String {
    env::var("TEST_DATABASE_URL")
        .or_else(|_| env::var("DATABASE_URL"))
        .unwrap_or_else(|_| "postgres://postgres:postgres@localhost:5432/stock_a_spider".into())
}

fn symbol() -> Symbol {
    Symbol::new(Market::A, "560010")
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn migration_is_idempotent_and_writes_are_idempotent() {
    let db = Db::connect(&dsn()).await.expect("connect db");
    db.migrate().await.expect("first migrate");
    db.migrate().await.expect("second migrate should be no-op");

    db.upsert_symbol(&symbol()).await.unwrap();

    let tick = Tick {
        ts: 1_787_880_600_000,
        price: 3.2,
        volume: 100.0,
        buy_price: None,
        sell_price: None,
        inout_flag: None,
        serial: 1,
    };
    db.insert_tick(&symbol(), &tick).await.unwrap();
    db.insert_tick(&symbol(), &tick).await.unwrap();

    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ticks WHERE market = 'A' AND code = '560010' AND serial = 1",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(count, 1);

    let quote = Quote {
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
    };
    db.upsert_quote(&symbol(), &quote).await.unwrap();
    let quote2 = Quote {
        ts: quote.ts + 1,
        price: 3.21,
        ..quote
    };
    db.upsert_quote(&symbol(), &quote2).await.unwrap();

    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM quotes WHERE market = 'A' AND code = '560010'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(rows, 1);

    let kline = Kline {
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
    };
    db.upsert_kline(&symbol(), &kline).await.unwrap();
    let kline2 = Kline {
        close: 3.21,
        ..kline
    };
    db.upsert_kline(&symbol(), &kline2).await.unwrap();

    let rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM klines WHERE market = 'A' AND code = '560010' AND period = '1m' AND ts = 1787880600000",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn retention_deletes_only_old_rows() {
    let db = Db::connect(&dsn()).await.expect("connect db");
    db.migrate().await.unwrap();

    let now = 1_787_880_600_000_i64;
    let old = now - 40 * 86_400_000;
    let tick_old = Tick {
        ts: old,
        price: 1.0,
        volume: 1.0,
        buy_price: None,
        sell_price: None,
        inout_flag: None,
        serial: 1,
    };
    let tick_new = Tick {
        ts: now,
        price: 2.0,
        volume: 2.0,
        buy_price: None,
        sell_price: None,
        inout_flag: None,
        serial: 2,
    };
    db.insert_tick(&symbol(), &tick_old).await.unwrap();
    db.insert_tick(&symbol(), &tick_new).await.unwrap();

    let stats = db.retention(30, 365, now).await.unwrap();
    assert_eq!(stats.ticks_deleted, 1);

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM ticks WHERE market = 'A' AND code = '560010'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(remaining, 1);
}
