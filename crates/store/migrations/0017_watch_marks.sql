-- A news watch looks at headlines that arrived since its last look (the
-- highest news_items id it has seen), published within a day; a scan watch
-- records when its scan last ran (not every look).
ALTER TABLE watches ADD COLUMN seen_news_id INTEGER NOT NULL DEFAULT 0;
ALTER TABLE watches ADD COLUMN last_scan_at TEXT;
