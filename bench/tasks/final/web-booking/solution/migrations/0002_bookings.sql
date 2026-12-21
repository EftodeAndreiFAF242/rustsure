CREATE TABLE bookings (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id INTEGER NOT NULL REFERENCES events (id),
    email    TEXT    NOT NULL,
    person   TEXT    NOT NULL,
    seats    INTEGER NOT NULL,
    UNIQUE (event_id, person)
);
