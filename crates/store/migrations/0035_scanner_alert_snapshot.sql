-- The numbers of the row when an alert fired: price, volume, float, both
-- relative volumes, gap, change and the preset. An alert without a row here
-- (an older one) shows no numbers. New table only.
CREATE TABLE IF NOT EXISTS scanner_alert_snapshots (
    alert_id  INTEGER PRIMARY KEY,
    snapshot  TEXT NOT NULL
);
