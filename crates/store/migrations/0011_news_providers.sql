-- Jeszie's on/off for each IBKR news provider (Setup page). A provider
-- with no row is on: every provider the Gateway lists for the account is
-- read unless switched off here. Each change is also a row in `changes`.
CREATE TABLE news_switches (
    code        TEXT PRIMARY KEY,
    is_on       INTEGER NOT NULL,
    set_by      TEXT NOT NULL,
    set_at      TEXT NOT NULL
);
