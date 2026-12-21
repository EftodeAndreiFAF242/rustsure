Port `legacy/invoice.py` to Rust, in `src/lib.rs`. Use these signatures:

```rust
pub fn split_minutes(minutes: i64, block: i64) -> (i64, i64); // block is never 0
pub fn vat(amount: f64, rate: f64) -> f64;
pub fn short_ref(reference: &str) -> String;
pub fn top_items(names: &[&str], n: usize) -> Vec<String>;
pub fn priciest(items: &[(&str, f64)]) -> Option<String>; // None for an empty list
pub fn parse_qty(text: &str) -> Option<i64>; // None also when it does not fit in i64
pub fn money(x: f64) -> String;
pub fn heading(name: &str) -> String;
```
