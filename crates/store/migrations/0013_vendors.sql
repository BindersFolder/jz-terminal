-- What the outside services ASKJ uses cost: Bigdata.com's query units and
-- Browserbase's browser seconds, per reply (message_id; 0: the news reader
-- or a Test on Setup), so each reply can show them.
CREATE TABLE vendor_usage (
    id          INTEGER PRIMARY KEY,
    day         TEXT NOT NULL,
    vendor      TEXT NOT NULL,
    units       REAL NOT NULL,
    unit        TEXT NOT NULL,
    message_id  INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL
);
CREATE INDEX vendor_usage_by_day ON vendor_usage (day);
