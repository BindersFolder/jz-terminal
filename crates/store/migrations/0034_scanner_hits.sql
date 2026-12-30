-- The scanner's record. New tables only; no existing table changes.
--
-- scanner_hits: a snapshot of a scan row, one per symbol every few minutes
-- while its print is fresh; is_hit marks 4 of 5 pillars or up by the preset's
-- line. It is where RAN BEFORE and the trade log's scan at entry come from.
-- scanner_alerts: one row per alert event; the unique index keeps a restart
-- from saying the same event twice.
CREATE TABLE IF NOT EXISTS scanner_hits (
    id          INTEGER PRIMARY KEY,
    day         TEXT NOT NULL,
    symbol      TEXT NOT NULL,
    at          TEXT NOT NULL,
    rank        INTEGER,
    change_pct  REAL,
    met         INTEGER NOT NULL,
    is_hit      INTEGER NOT NULL DEFAULT 0,
    shown       TEXT NOT NULL,
    price       REAL,
    snapshot    TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS scanner_hits_by_symbol ON scanner_hits (symbol, at);
CREATE INDEX IF NOT EXISTS scanner_hits_by_day ON scanner_hits (day);

CREATE TABLE IF NOT EXISTS scanner_alerts (
    id        INTEGER PRIMARY KEY,
    day       TEXT NOT NULL,
    at        TEXT NOT NULL,
    symbol    TEXT NOT NULL,
    kind      TEXT NOT NULL,
    price     REAL,
    detail    TEXT NOT NULL DEFAULT '',
    dedupe    TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS scanner_alerts_once ON scanner_alerts (day, symbol, kind, dedupe);
CREATE INDEX IF NOT EXISTS scanner_alerts_by_at ON scanner_alerts (at);
