-- Journal Pack A (migration 40). New tables only; no existing table changes.
--
-- scanner_trade_grades: Jeszie's optional A/B/C/D grade and stop price on a
-- trade log row (`scanner_trades.id`).
-- scanner_entry_grades: an optional A/B/C/D grade and stop price kept before
-- entry (for a symbol) or right after a fill (`fills.id`), carried onto the
-- trade log row when it is made. Fills and orders are read only, never written.
CREATE TABLE IF NOT EXISTS scanner_trade_grades (
    trade_id    INTEGER PRIMARY KEY,
    grade       TEXT NOT NULL DEFAULT '' CHECK (grade IN ('', 'A', 'B', 'C', 'D')),
    stop_price  REAL CHECK (stop_price IS NULL OR stop_price > 0),
    updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS scanner_entry_grades (
    id          INTEGER PRIMARY KEY,
    symbol      TEXT NOT NULL,
    fill_id     INTEGER UNIQUE,
    grade       TEXT NOT NULL CHECK (grade IN ('A', 'B', 'C', 'D')),
    stop_price  REAL CHECK (stop_price IS NULL OR stop_price > 0),
    created_by  TEXT NOT NULL,
    created_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS scanner_entry_grades_by_symbol ON scanner_entry_grades (symbol, created_at);

-- scanner_report_cards: one daily report card per day. P&L is read from
-- `scanner_trades` at read time and never stored here.
CREATE TABLE IF NOT EXISTS scanner_report_cards (
    day              TEXT PRIMARY KEY,
    process_goal     TEXT NOT NULL DEFAULT '',
    grade_premarket  TEXT NOT NULL DEFAULT '' CHECK (grade_premarket IN ('', 'A', 'B', 'C', 'D', 'F')),
    grade_open       TEXT NOT NULL DEFAULT '' CHECK (grade_open IN ('', 'A', 'B', 'C', 'D', 'F')),
    grade_midday     TEXT NOT NULL DEFAULT '' CHECK (grade_midday IN ('', 'A', 'B', 'C', 'D', 'F')),
    grade_afterhours TEXT NOT NULL DEFAULT '' CHECK (grade_afterhours IN ('', 'A', 'B', 'C', 'D', 'F')),
    grade_overnight  TEXT NOT NULL DEFAULT '' CHECK (grade_overnight IN ('', 'A', 'B', 'C', 'D', 'F')),
    notes            TEXT NOT NULL DEFAULT '',
    updated_by       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);

-- scanner_checklist_items: editable pre-market candidate checklist items.
-- scanner_checklist_ticks: ticks saved per symbol per day; read-only to
-- everything else.
CREATE TABLE IF NOT EXISTS scanner_checklist_items (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    items_json  TEXT NOT NULL,
    updated_by  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS scanner_checklist_ticks (
    day          TEXT NOT NULL,
    symbol       TEXT NOT NULL,
    checked_json TEXT NOT NULL DEFAULT '[]',
    updated_by   TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    PRIMARY KEY (day, symbol)
);


