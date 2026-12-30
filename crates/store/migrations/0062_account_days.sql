-- Each account's day figure as last read on each New York trading day. A new table only.
CREATE TABLE IF NOT EXISTS account_days (
    account  TEXT NOT NULL,
    day      TEXT NOT NULL,
    dollars  REAL NOT NULL,
    worked   INTEGER NOT NULL,
    value    REAL,
    read_at  TEXT NOT NULL,
    PRIMARY KEY (account, day)
);
