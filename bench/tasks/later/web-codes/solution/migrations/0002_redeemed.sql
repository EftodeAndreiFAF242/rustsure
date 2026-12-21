CREATE TABLE redeemed (
    code     TEXT    NOT NULL REFERENCES codes (code),
    customer TEXT    NOT NULL,
    cents    INTEGER NOT NULL,
    UNIQUE (code, customer)
);
