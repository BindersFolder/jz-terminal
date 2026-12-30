-- Global chart display defaults (Chart Settings 1, migration 41):
-- one row of versioned JSON for display, appearance, passive trade lines,
-- and axis preferences. Display only: nothing reads this table to place,
-- change or cancel an order.

CREATE TABLE IF NOT EXISTS chart_settings (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    version     INTEGER NOT NULL,
    body        TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
