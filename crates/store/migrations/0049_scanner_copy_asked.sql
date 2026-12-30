-- The scanner's daily list: when this program first asked Webull to make
-- a day's copy. Only after that ask may a Webull list of the same name be
-- taken as the copy. A new table only; no existing table changes.
CREATE TABLE IF NOT EXISTS scanner_daily_copy_asked (
    day  TEXT PRIMARY KEY,
    at   TEXT NOT NULL
);
