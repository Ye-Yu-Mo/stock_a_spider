-- 0002: TW 1m ops-freshness covering partial index (D173 / Q-root-129 option B).
--
-- STATUS (2026-12-24, v4): ACTIVE DRAFT — 待 ops@infra 低峰执行（ops_request → 批准 → ops_apply）。
-- 12-23 v3 曾因低 IO 实测 52.010 ms 走 klines_pkey 而撤回/取消；12-24 自检 P1 babc59555
-- 复现：同一 console SQL 在 leaf 高 IO（PSI full avg10=41.28 / load 6.13）下耗时 25.2 s。
-- 158 MB 的 klines_pkey 对 TW 1m 切片要读 shared hit=1401 页；本部分覆盖索引把切片缩成
-- 独立有序小索引（预估 7–12 MB），降低高 IO 下的页读/缓存占用，供
--   SELECT max(ts), count(DISTINCT code) FROM klines WHERE market='tw' AND period='1m'
-- 走 Index Only Scan。不删行、不改表结构；不 VACUUM。
--
-- Target: public.klines in stock_a_spider (leaf PostgreSQL 16, 5432).
-- Run through psql OUTSIDE any transaction block (no BEGIN/COMMIT, no --single-transaction):
--   docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider -X -v ON_ERROR_STOP=1 \
--     < docs/sql/0002_klines_tw_1m_idx.sql
-- Do NOT add to migrations/ (sqlx::migrate! runs at spider startup, would block writes).
-- Preconditions (see docs/klines-tw-1m-index.md §7): no existing/INVALID index of this name,
-- no in-progress CREATE INDEX, no long transactions, low leaf IO/PSI, not inside the
-- 05:55–06:15Z TW rebuild or 09:40–10:40Z archive/retention windows.
-- Deliberately no IF NOT EXISTS: an aborted CIC can leave an INVALID index under the same
-- name, and IF NOT EXISTS would silently skip rebuilding it; precheck must detect an
-- INVALID leftover and run the rollback script (DROP INDEX CONCURRENTLY IF EXISTS) first.

SET statement_timeout = 0;
SET lock_timeout = '5s';

CREATE INDEX CONCURRENTLY idx_klines_tw_1m_ts_code
    ON public.klines (market, period, ts) INCLUDE (code)
    WHERE market = 'tw' AND period = '1m';

RESET lock_timeout;
