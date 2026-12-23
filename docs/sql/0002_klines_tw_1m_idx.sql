-- 0002: TW 1m ops-freshness covering partial index (D173 / Q-root-129 option B).
--
-- *** STATUS (2026-12-23 13:3x CST): HISTORICAL / WITHDRAWN (P2 撤回/取消) — NEVER EXECUTE ***
-- Superseded by ops op-mxzo3ycv-5ffd4f / op-mxzo4d4l-b0ff65: real console SQL on live
-- klines_pkey = Index Only Scan, 52.010 ms, Heap Fetches 0, shared hit=1401 (VM allvis 0.9741).
-- P2 withdrawn: no CIC, no VACUUM. Kept for history only; see docs/klines-tw-1m-index.md v3 §4.
-- Revised per plan@infra review (infra/docs/d173-p2-klines-index-review-20261223.md) and
-- ops op-mxzm0mip EXPLAIN baseline: live klines_pkey already serves (market, period, ts>=)
-- via Index Only Scan (rows=72169, cost ~27616); the real console SQL (max(ts),
-- count(DISTINCT code), no ts predicate) has NOT been EXPLAIN-ANALYZEd yet; live PK column
-- order contradicts migrations/0001 (market, code, period, ts); Heap Fetches / visibility
-- map / stale stats are unverified. P2 CREATE INDEX is deferred: first run read-only
-- metadata + real EXPLAIN (ANALYZE, BUFFERS), evaluate VACUUM (ANALYZE) as non-DDL fix,
-- then re-design if still needed (possibly (ts) INCLUDE (code) WHERE ...).
-- Keep this file as a draft; update name/DDL if the index is re-approved.
--
-- Target: public.klines in stock_a_spider (leaf PostgreSQL 16, 5432).
-- Run through psql OUTSIDE any transaction block (no BEGIN/COMMIT, no --single-transaction):
--   psql -X -v ON_ERROR_STOP=1 -d "$PG_DSN" -f docs/sql/0002_klines_tw_1m_idx.sql
-- Do NOT add to migrations/ before ops applies it (sqlx::migrate! runs at spider startup).

SET statement_timeout = 0;
SET lock_timeout = '5s';

CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_klines_tw_1m_ts_code
    ON public.klines (market, period, ts) INCLUDE (code)
    WHERE market = 'tw' AND period = '1m';

RESET lock_timeout;
