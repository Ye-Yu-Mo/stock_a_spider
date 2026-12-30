-- Rollback for 0003: drop env PK/columns, restore old PK (trade_date, market, account).
--
-- STATUS (2026-12-30): ACTIVE DRAFT — only after user/main approval via ops_request/ops_apply.
-- WARNING: restoring the old PK fails if the same (trade_date, market, account) exists in more
-- than one env. Before running, check:
--   SELECT trade_date, market, account, count(*) FROM public.equity_daily
--   GROUP BY 1,2,3 HAVING count(*) > 1;
-- If duplicates exist, stop and report to main/plan; do NOT delete rows without approval
-- (equity rows are authoritative history; allow_migrating=false).
-- Rollback also removes the writer's env columns, so a running env-aware writer must be
-- paused first (ops + market_data coordination) to avoid write failures.

BEGIN;

SET LOCAL lock_timeout = '5s';
SET LOCAL statement_timeout = '60s';

DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM public.equity_daily
        GROUP BY trade_date, market, account
        HAVING count(*) > 1
    ) THEN
        RAISE EXCEPTION 'cannot restore old PK: duplicate (trade_date, market, account) rows exist across envs';
    END IF;
END;
$$;

ALTER TABLE public.equity_daily
    DROP CONSTRAINT IF EXISTS equity_daily_env_pkey;

ALTER TABLE public.equity_daily
    ADD CONSTRAINT equity_daily_pkey
    PRIMARY KEY (trade_date, market, account);

ALTER TABLE public.equity_daily
    DROP COLUMN IF EXISTS env_sub,
    DROP COLUMN IF EXISTS env_class;

COMMENT ON TABLE public.equity_daily IS NULL;

COMMIT;
