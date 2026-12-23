-- 0002: TW 1m ops-freshness covering partial index (D173 / Q-root-129 option B).
-- Target: public.klines in stock_a_spider (leaf PostgreSQL 16, 5432).
--
-- Run through the real psql client, OUTSIDE any transaction block:
--   psql -X -v ON_ERROR_STOP=1 -d "$PG_DSN" -f docs/sql/0002_klines_tw_1m_idx.sql
-- Do NOT wrap in BEGIN/COMMIT and do NOT pass --single-transaction:
--   CREATE INDEX CONCURRENTLY cannot run inside a transaction block.
-- Do NOT add this file to migrations/ before ops applies it (see
-- docs/klines-tw-1m-index.md §5: sqlx::migrate! runs at spider startup).
--
-- Lock: SHARE UPDATE EXCLUSIVE on public.klines for the duration of the build
-- (does not block SELECT/INSERT/UPDATE/DELETE; blocks DDL/VACUUM/other CIC).
-- Window: >= 13:35 CST (05:35Z), only after P4 high IO has ended and after the
-- ops_request -> user approval -> ops_apply gate. Avoid 05:55-06:10Z (TW 1m
-- build at 06:00Z) and 09:40-10:25Z (A-share archive + pg_retention).
--
-- Statement timeout disabled for this session; lock_timeout fails fast if a
-- conflicting DDL/VACUUM holds a lock (an aborted CIC may leave an INVALID
-- index: drop it with 0002_klines_tw_1m_idx_rollback.sql and retry).

SET statement_timeout = 0;
SET lock_timeout = '5s';

CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_klines_tw_1m_ts_code
    ON public.klines (market, period, ts) INCLUDE (code)
    WHERE market = 'tw' AND period = '1m';

RESET lock_timeout;
