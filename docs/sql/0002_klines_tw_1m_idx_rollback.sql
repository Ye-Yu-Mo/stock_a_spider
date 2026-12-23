-- Rollback for 0002: drop the TW 1m covering partial index.
-- *** STATUS (2026-12-23 13:3x CST): HISTORICAL / WITHDRAWN (P2 撤回/取消) — no DDL was executed, never needed ***
-- Keep only if the index is later re-approved; update index name if design changes (e.g. P-min).
-- Run through the real psql client, OUTSIDE any transaction block:
--   psql -X -v ON_ERROR_STOP=1 -d "$PG_DSN" -f docs/sql/0002_klines_tw_1m_idx_rollback.sql
-- DROP INDEX CONCURRENTLY cannot run inside a transaction block.
-- Lock: SHARE UPDATE EXCLUSIVE (does not block SELECT/INSERT/UPDATE/DELETE).
-- Also removes an INVALID leftover from an aborted CREATE INDEX CONCURRENTLY.
-- No table rows are touched; no data loss.

SET statement_timeout = 0;
SET lock_timeout = '5s';

DROP INDEX CONCURRENTLY IF EXISTS public.idx_klines_tw_1m_ts_code;

RESET lock_timeout;
