-- In-app Point & Tell troubleshooting / feature pins saved by the user.
CREATE TABLE IF NOT EXISTS scanner_dev_pins (
    id INTEGER PRIMARY KEY,
    created_at TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'bug',
    note TEXT NOT NULL,
    page TEXT NOT NULL,
    symbol TEXT,
    element_label TEXT NOT NULL,
    selector TEXT NOT NULL,
    rect_json TEXT NOT NULL,
    context_json TEXT NOT NULL,
    resolved INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS scanner_idx_dev_pins_resolved_id ON scanner_dev_pins(resolved, id DESC);
