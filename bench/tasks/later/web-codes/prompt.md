Customers should be able to use our gift codes. Add this to the service:

- `POST /codes/{code}/redeem` with `{"customer": "c-17"}` gives the customer the money of the code: 201 and `{"customer": "c-17", "cents": 500}`.
  - A code can be used `uses` times in total, and once per customer. Otherwise 409.
  - 404 when the code does not exist, 422 when `customer` is empty.
- `GET /customers/{customer}` returns `{"customer": "c-17", "cents": 500}`, the sum of everything this customer redeemed, 0 if nothing.

Codes may be typed in upper or lower case. Keep `codes::app(db: SqlitePool) -> Router` and the existing routes; new tables go into `migrations/`.
