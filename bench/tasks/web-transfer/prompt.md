Add transfers to this wallet service.

`POST /transfers` with `{"id": "t-1", "from": 1, "to": 2, "amount": 500}` moves money between two accounts. Amounts are whole cents.

- 201 when the money moved.
- Clients retry when the network fails, so the same `id` may arrive more than once. The money moves once. A repeat of the same transfer gets 200. The same `id` with different data gets 409.
- 422 when the amount is zero or negative, or when `from` and `to` are the same account.
- 404 when one of the accounts does not exist.
- 409 when the balance is too low. A balance never goes below zero. The client may try the same `id` again later, after money has come in, and it then goes through.

Keep `wallet::app(db: SqlitePool) -> Router` and the existing routes as they are; new tables go into `migrations/`.
