-- Rollback for 0002: drop the TW 1m covering partial index.
-- STATUS (2026-12-24, v4): ACTIVE — 仅在 0002 索引已执行/尝试执行后使用；也用于清理中止的
-- CREATE INDEX CONCURRENTLY 留下的 INVALID 同名索引。
-- Run through the real psql client, OUTSIDE any transaction block:
--   docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider -X -v ON_ERROR_STOP=1 \
--     < docs/sql/0002_klines_tw_1m_idx_rollback.sql
-- DROP INDEX CONCURRENTLY cannot run inside a transaction block.
-- Lock: SHARE UPDATE EXCLUSIVE (does not block SELECT/INSERT/UPDATE/DELETE).
-- No table rows are touched; no data loss. After rollback the query falls back to the
-- pre-0002 plan (Index Only Scan using klines_pkey).

SET statement_timeout = 0;
SET lock_timeout = '5s';

DROP INDEX CONCURRENTLY IF EXISTS public.idx_klines_tw_1m_ts_code;

RESET lock_timeout;
