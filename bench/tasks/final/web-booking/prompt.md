Add bookings to this event service.

- `POST /events/{id}/bookings` with `{"email": "ana@example.com", "seats": 2}` books seats. It returns 201 and `{"id": 1, "email": "ana@example.com", "seats": 2}`.
  - 422 unless `seats` is from 1 to 10 and `email` contains an `@`.
  - 404 when the event does not exist.
  - 409 when not enough seats are left, or when the email already has a booking for this event. `Ana@Example.com` and `ana@example.com` are the same person.
- `DELETE /bookings/{id}` cancels a booking: 204, or 404 when there is none. The seats are free again.
- `GET /events/{id}/bookings` lists the bookings of an event as a JSON array, oldest first. `?limit=` sets the page size (default 50, never more than 100), `?after=` takes the id of the last booking on the page before.

Keep `booking::app(db: SqlitePool) -> Router` and the existing routes as they are; new tables go into `migrations/`.
