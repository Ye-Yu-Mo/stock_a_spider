use std::env;
use std::sync::atomic::{AtomicU64, Ordering};
use stock_a_spider::db::Db;

static NEXT_SCHEMA_ID: AtomicU64 = AtomicU64::new(0);

pub struct TestDb {
    pub db: Db,
    schema: String,
}

impl TestDb {
    pub async fn connect() -> Self {
        let dsn = env::var("TEST_DATABASE_URL")
            .expect("TEST_DATABASE_URL must point to a disposable PostgreSQL database");
        let id = NEXT_SCHEMA_ID.fetch_add(1, Ordering::Relaxed);
        let schema = format!("spider_test_{}_{}", std::process::id(), id);
        let db = Db::connect_in_schema(&dsn, &schema)
            .await
            .expect("connect isolated test schema");
        db.migrate().await.expect("migrate isolated test schema");
        Self { db, schema }
    }

    pub async fn cleanup(self) {
        let quoted_schema = format!("\"{}\"", self.schema.replace('"', "\"\""));
        sqlx::query(&format!("DROP SCHEMA {quoted_schema} CASCADE"))
            .execute(self.db.pool())
            .await
            .expect("drop isolated test schema");
    }
}
