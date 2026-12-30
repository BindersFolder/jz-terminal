-- News for the terminal (2026-11-27): headlines only, never an article's
-- body. Each row: when it was published, its source, the headline as one
-- line of text, a link (http or https, or none), and the symbols and topics
-- it touches. Headlines are other people's text: shown as text, read by
-- Claude as data, never as instructions. Nothing reads these tables to place,
-- change or cancel an order. Times are UTC RFC 3339.

CREATE TABLE news_items (
    id            INTEGER PRIMARY KEY,
    key           TEXT NOT NULL UNIQUE,     -- the same headline on the next read
    published_at  TEXT NOT NULL,
    source        TEXT NOT NULL,            -- FRB, ECB, NASDAQ-HALTS, IBKR:BRFG, ...
    headline      TEXT NOT NULL,
    link          TEXT,
    symbols       TEXT NOT NULL DEFAULT ',', -- ",GLDM,SPY,"
    topics        TEXT NOT NULL DEFAULT ',', -- ",FED,MARKETS,"
    fetched_at    TEXT NOT NULL
);
CREATE INDEX news_by_time ON news_items (published_at);

-- Each source's state: read fine, or down and why.
CREATE TABLE news_sources (
    code        TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL,              -- ibkr or feed
    terms       TEXT NOT NULL DEFAULT '',
    state       TEXT NOT NULL,              -- ok or down
    detail      TEXT NOT NULL DEFAULT '',
    last_ok     TEXT,
    checked_at  TEXT NOT NULL,
    items       INTEGER NOT NULL DEFAULT 0  -- headlines in the last read
);
