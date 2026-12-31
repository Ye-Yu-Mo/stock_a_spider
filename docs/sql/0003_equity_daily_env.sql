-- 0003: equity_daily env dimension (R-CON-01 / stock_a_spider M12).
--
-- STATUS (2026-12-31): SUPERSEDED — 作废草案，禁止执行（G18）。
-- 用户已定权益走方案 A：新建独立表 public.equity_daily_env（database stock_a_spider / schema public；OP-B op-mybx7hkf-7b8b27 2026-12-31 已建表），旧表 equity_daily 冻结只读、不 ALTER。
-- 权威 DDL 为 market_data docs/equity-env-schema-20261230.md §2（M283/M284 accepted 实现读写新表）。
-- 本文件（S1：ALTER 旧 equity_daily 加 env 列 + 换 PK）与方案 A 及 M283/M284 互斥，仅留作历史记录；
-- 不进 migrations/；任何情况下不得由 ops 执行。data-main 2026-12-31 标注（经 Proxy Main 转达 console-main G18）。
--
-- 目的：equity_daily 旧 PK (trade_date, market, account) 无法区分「同名账户跨环境」
-- （如 crypto/perp_combo 同名 paper journal 与 150U 实盘子账户）。additive 两列 +
-- 新 PK 后，新 writer 按 (trade_date, market, account, env_class, env_sub) UPSERT，
-- 同名账户在两个环境的行互不覆盖；旧行 env_class/env_sub 为空串（legacy_unknown），
-- 不默认归类、不进 sim/live 环境视图（读模型/导出按空串→历史未归类展示）。
--
-- 线上实测（ops 2026-12-30 10:58Z 只读）：equity_daily count=215，
-- min(trade_date)=2026-10-22，max(trade_date)=2026-12-30，
-- max(written_at)=2026-12-30 09:39:00Z；10 列；PK (trade_date, market, account)。
-- 表极小（215 行），ALTER/DROP PK/ADD PK 均在毫秒-秒级；仍需 ACCESS EXCLUSIVE 锁，
-- 且避免与 09:35-09:40Z writer、10:10Z export_equity、10:20Z pg_retention、
-- 其它 leaf 重 IO 窗并发；执行前由 ops 只读预检锁/长事务/PSI 并留档。
--
-- Target: public.equity_daily in stock_a_spider (leaf PostgreSQL 16, 5432).
-- Run through psql (历史执行说明，已作废——禁止执行；下方安全门会立即中止事务):
--   docker exec -i stock_a_spider_pg psql -U postgres -d stock_a_spider -X -v ON_ERROR_STOP=1 \
--     < docs/sql/0003_equity_daily_env.sql
-- Preconditions (ops read-only precheck):
--   - information_schema.columns shows equity_daily has exactly 10 columns and no env_class/env_sub;
--   - pg_constraint has equity_daily_pkey PRIMARY KEY (trade_date, market, account);
--   - SELECT count(*), min(trade_date), max(trade_date) FROM equity_daily; (baseline 215 rows);
--   - 无长事务（pg_stat_activity xact_start 尽量 <30s）；leaf PSI full avg10 低；
--   - 不在 09:35-09:40Z（旧 console / 新 writer 写入）、10:10Z export、10:20Z retention 窗内。
-- Rollback: docs/sql/0003_equity_daily_env_rollback.sql

BEGIN;

-- 安全门（SUPERSEDED/G18，2026-12-31）：即使被误执行也立即中止事务，不执行下方任何历史 DDL。
-- 口径以 market_data docs/equity-env-schema-20261230.md §2 新表 public.equity_daily_env（database stock_a_spider）为准。
DO $$
BEGIN
    RAISE EXCEPTION '0003_equity_daily_env.sql is SUPERSEDED (G18) and must not be executed; use market_data/docs/equity-env-schema-20261230.md section 2 (new table public.equity_daily_env, database stock_a_spider) instead.';
END;
$$;

SET LOCAL lock_timeout = '5s';
SET LOCAL statement_timeout = '60s';

ALTER TABLE public.equity_daily
    ADD COLUMN IF NOT EXISTS env_class TEXT NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS env_sub TEXT NOT NULL DEFAULT '';

-- 旧行保持 env_class='' / env_sub=''（legacy_unknown）；若迁移前已有 env 行（重复执行）会因
-- PK 冲突失败并整体回滚，符合 fail-closed。
ALTER TABLE public.equity_daily
    DROP CONSTRAINT equity_daily_pkey;

ALTER TABLE public.equity_daily
    ADD CONSTRAINT equity_daily_env_pkey
    PRIMARY KEY (trade_date, market, account, env_class, env_sub);

COMMENT ON TABLE public.equity_daily IS
    '权益日快照（权威；writer=market_data 最小 writer；env_class/env_sub 为空串=历史未归类 legacy_unknown，不默认归类）';
COMMENT ON COLUMN public.equity_daily.env_class IS
    'live|sim；空串=迁移前历史未归类（不推断，按 EnvRegistry/批次证据另批回填）';
COMMENT ON COLUMN public.equity_daily.env_sub IS
    'real|mock|normal_simulation|tw_mock|paper|shadow|...；空串=历史未归类';

COMMIT;
