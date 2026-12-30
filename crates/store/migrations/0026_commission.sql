-- A reconcile fill's commission is known (the broker reported it, $0 included)
-- or not known yet. A fill written before this with a commission other than 0
-- was reported; one with 0 cannot be told, and reads as not known yet.
ALTER TABLE reconcile_fills ADD COLUMN commission_known INTEGER NOT NULL DEFAULT 0 CHECK (commission_known IN (0, 1));
UPDATE reconcile_fills SET commission_known = 1 WHERE commission <> 0;
