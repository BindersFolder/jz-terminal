-- Cover per-source headline counts and newest-time lookups on news_items
-- without scanning the table's rows.
CREATE INDEX IF NOT EXISTS news_by_source_time ON news_items (source, published_at);
