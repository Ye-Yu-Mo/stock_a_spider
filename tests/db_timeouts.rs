//! M19（P1 #4）：PgPool `acquire_timeout` 与每连接 `statement_timeout` 实测
//! （默认 `#[ignore]`，需要 `TEST_DATABASE_URL` 指向可写测试库）。
//!
//! 运行：
//! `TEST_DATABASE_URL=postgres://jasxu@localhost:5432/stock_a_spider_m6_test \
//!  cargo test --locked --test db_timeouts -- --ignored --test-threads=1`

use std::env;
use std::time::{Duration, Instant};
use stock_a_spider::db::Db;

fn test_dsn() -> String {
    env::var("TEST_DATABASE_URL")
        .expect("TEST_DATABASE_URL must point to a disposable PostgreSQL database")
}

async fn statement_timeout_of(db: &Db) -> String {
    sqlx::query_scalar("SELECT current_setting('statement_timeout')")
        .fetch_one(db.pool())
        .await
        .expect("read statement_timeout")
}

fn is_default_10s(value: &str) -> bool {
    value == "10s" || value == "10000ms"
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn statement_timeout_cancels_slow_query_and_pool_recovers() {
    let dsn = test_dsn();
    let db = Db::connect_with_timeouts(&dsn, Duration::from_secs(5), Duration::from_millis(120))
        .await
        .expect("connect with statement_timeout=120ms");

    let value = statement_timeout_of(&db).await;
    assert!(
        value.contains("120ms"),
        "statement_timeout should be 120ms, got {value}"
    );

    let started = Instant::now();
    let err = sqlx::query("SELECT pg_sleep(3)")
        .execute(db.pool())
        .await
        .expect_err("pg_sleep(3) must be canceled by statement_timeout");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(2500),
        "pg_sleep(3) should be canceled fast, took {elapsed:?}"
    );
    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("timeout") || msg.contains("canceling"),
        "error should mention timeout/canceling, got: {msg}"
    );

    // 超时只取消语句，不破坏连接池。
    let one: i32 = sqlx::query_scalar("SELECT 1")
        .fetch_one(db.pool())
        .await
        .expect("pool must stay usable after statement_timeout");
    assert_eq!(one, 1);
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn default_connect_uses_10s_statement_timeout() {
    let db = Db::connect(&test_dsn()).await.expect("connect");
    let value = statement_timeout_of(&db).await;
    assert!(
        is_default_10s(&value),
        "default statement_timeout should be 10s/10000ms, got {value}"
    );
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn acquire_timeout_returns_pool_timed_out_quickly_and_recovers() {
    let dsn = test_dsn();
    // sqlx 的 `acquire_timeout` 同时约束首次 connect/PG 握手；宿主高负载下实测
    // connect 36–3762ms，故初始 connect 用 1500ms 并最多重试 3 次以容忍负载尖峰。
    const MAX_RETRIES: usize = 3;
    let mut last_err = None;
    let mut connected = None;
    for attempt in 0..=MAX_RETRIES {
        if attempt > 0 {
            eprintln!("connect retry {attempt}/{MAX_RETRIES} after error: {last_err:?}");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        match Db::connect_with_timeouts(&dsn, Duration::from_millis(1500), Duration::from_secs(5))
            .await
        {
            Ok(db) => {
                connected = Some(db);
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }
    let db = connected.unwrap_or_else(|| {
        panic!(
            "connect with acquire_timeout=1500ms failed after {MAX_RETRIES} retries: {last_err:?}"
        )
    });

    // 占满 max_connections=5。
    let mut held = Vec::with_capacity(5);
    for _ in 0..5 {
        held.push(
            db.pool()
                .acquire()
                .await
                .expect("acquire within max_connections=5"),
        );
    }

    let started = Instant::now();
    let err = db
        .pool()
        .acquire()
        .await
        .expect_err("6th acquire must time out");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(6000),
        "6th acquire should time out within 6000ms, took {elapsed:?}"
    );
    assert!(
        matches!(err, sqlx::Error::PoolTimedOut),
        "expected PoolTimedOut, got {err:?}"
    );

    drop(held);
    // 等待连接归还连接池。
    tokio::time::sleep(Duration::from_millis(100)).await;
    let conn = db
        .pool()
        .acquire()
        .await
        .expect("acquire must recover after releasing connections");
    drop(conn);
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn connect_in_schema_keeps_default_10s_statement_timeout() {
    let dsn = test_dsn();
    let schema = format!("spider_m19_timeouts_{}", std::process::id());
    let db = Db::connect_in_schema(&dsn, &schema)
        .await
        .expect("connect_in_schema");

    let value = statement_timeout_of(&db).await;
    assert!(
        is_default_10s(&value),
        "connect_in_schema statement_timeout should be 10s/10000ms, got {value}"
    );

    let drop_sql = format!("DROP SCHEMA IF EXISTS \"{schema}\" CASCADE");
    sqlx::query(&drop_sql)
        .execute(db.pool())
        .await
        .expect("drop temp schema");
}
