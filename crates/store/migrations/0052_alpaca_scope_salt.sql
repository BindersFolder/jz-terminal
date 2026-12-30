-- The random salt the Alpaca account binding key and the screen's sizer scope
-- are made with, kept so both stay the same across starts; one row.

CREATE TABLE IF NOT EXISTS alpaca_scope_salt (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    salt TEXT NOT NULL
);
