-- Jeszie's feedback on the workspace (2026-11-27).

-- A drawing can be hidden from its chart (and shown again) by Jeszie,
-- whoever drew it. Hiding and deleting are recorded in drawing_changes.
ALTER TABLE drawings ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;

-- The chat's settings, set on the Setup page by Jeszie only (never a
-- secret): the two gears' models and efforts and the daily cap. Each change
-- is also a row in `changes`.
CREATE TABLE chat_settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    set_by      TEXT NOT NULL,
    set_at      TEXT NOT NULL
);

-- Each reply's gear (quick or deep), the model that wrote it and what it cost.
ALTER TABLE chat_messages ADD COLUMN gear TEXT NOT NULL DEFAULT '';
ALTER TABLE chat_messages ADD COLUMN model TEXT NOT NULL DEFAULT '';
ALTER TABLE chat_messages ADD COLUMN cost_usd REAL NOT NULL DEFAULT 0;
-- Which reply a request was for (0: a check from the server's terminal).
ALTER TABLE claude_usage ADD COLUMN message_id INTEGER NOT NULL DEFAULT 0;
ALTER TABLE claude_usage ADD COLUMN purpose TEXT NOT NULL DEFAULT 'chat';
