-- The workspace's saved layouts (F1): where its panels sit, their sizes,
-- types and links, and each panel's starting state, as the screen's JSON.
-- A layout is a screen arrangement and nothing more: nothing reads these
-- tables to place, change or cancel an order. A delete keeps the row.

CREATE TABLE IF NOT EXISTS layouts (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    version     INTEGER NOT NULL,
    body        TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    deleted_at  TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS layouts_live_name ON layouts (name COLLATE NOCASE) WHERE deleted_at IS NULL;

-- The layout library's stars and checkmarks: one row of JSON
-- {"starred": [names], "hidden": [names]}.
CREATE TABLE IF NOT EXISTS layout_marks (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    body        TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
