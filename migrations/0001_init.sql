-- M3 首个落库 schema。
-- 表结构由 market_protocol 类型推导；所有幂等键已用 PRIMARY KEY 表达。

CREATE TABLE IF NOT EXISTS symbols (
    market     TEXT NOT NULL,
    code       TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (market, code)
);

CREATE TABLE IF NOT EXISTS ticks (
    market     TEXT NOT NULL,
    code       TEXT NOT NULL,
    ts         BIGINT NOT NULL,
    serial     BIGINT NOT NULL,
    price      DOUBLE PRECISION NOT NULL,
    volume     DOUBLE PRECISION NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (market, code, ts, serial)
);

COMMENT ON TABLE ticks IS '轮询样本序列，非逐笔';

CREATE TABLE IF NOT EXISTS quotes (
    market     TEXT NOT NULL,
    code       TEXT NOT NULL,
    ts         BIGINT NOT NULL,
    price      DOUBLE PRECISION NOT NULL,
    open       DOUBLE PRECISION NOT NULL,
    high       DOUBLE PRECISION NOT NULL,
    low        DOUBLE PRECISION NOT NULL,
    pre_close  DOUBLE PRECISION NOT NULL,
    volume     DOUBLE PRECISION NOT NULL,
    amount     DOUBLE PRECISION NOT NULL,
    in_vol     DOUBLE PRECISION,
    out_vol    DOUBLE PRECISION,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (market, code)
);

CREATE TABLE IF NOT EXISTS klines (
    market    TEXT NOT NULL,
    code      TEXT NOT NULL,
    period    TEXT NOT NULL,
    ts        BIGINT NOT NULL,
    open      DOUBLE PRECISION NOT NULL,
    high      DOUBLE PRECISION NOT NULL,
    low       DOUBLE PRECISION NOT NULL,
    close     DOUBLE PRECISION NOT NULL,
    volume    DOUBLE PRECISION NOT NULL,
    amount    DOUBLE PRECISION NOT NULL,
    turnover  DOUBLE PRECISION,
    pre_close DOUBLE PRECISION,
    PRIMARY KEY (market, code, period, ts)
);

CREATE INDEX IF NOT EXISTS idx_ticks_ts ON ticks (ts);
CREATE INDEX IF NOT EXISTS idx_klines_ts ON klines (ts);
