-- A price watch fires when the price is past its level, then not again
-- until a look has seen the price back on the other side (audit after
-- watches, finding 6): 1 while it is past since its last firing.
ALTER TABLE watches ADD COLUMN past INTEGER NOT NULL DEFAULT 0;
