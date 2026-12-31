-- Rollback for 0003: drop env PK/columns, restore old PK (trade_date, market, account).
--
-- STATUS (2026-12-31): SUPERSEDED — 随 0003_equity_daily_env.sql 作废（G18），禁止执行；
-- 方案 A 新建 public.equity_daily_env 表（database stock_a_spider / schema public；OP-B op-mybx7hkf-7b8b27 2026-12-31 已建表），旧表不 ALTER；回滚见 market_data docs/equity-env-schema-20261230.md。
-- WARNING: restoring the old PK fails if the same (trade_date, market, account) exists in more
-- than one env. Before running, check:
--   SELECT trade_date, market, account, count(*) FROM public.equity_daily
--   GROUP BY 1,2,3 HAVING count(*) > 1;
-- If duplicates exist, stop and report to main/plan; do NOT delete rows without approval
-- (equity rows are authoritative history; allow_migrating=false).
-- Rollback also removes the writer's env columns, so a running env-aware writer must be
-- paused first (ops + market_data coordination) to avoid write failures.

BEGIN;

-- 安全门（SUPERSEDED/G18，2026-12-31）：即使被误执行也立即中止事务，不执行下方任何历史回滚 DDL。
DO $$
BEGIN
    RAISE EXCEPTION '0003_equity_daily_env_rollback.sql is SUPERSEDED (G18) and must not be executed; use market_data/docs/equity-env-schema-20261230.md section 2 for the new table public.equity_daily_env (database stock_a_spider) plan.';
END;
$$;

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
