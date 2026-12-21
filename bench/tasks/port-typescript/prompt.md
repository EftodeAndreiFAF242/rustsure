Port `legacy/board.ts` to Rust, in `src/lib.rs`. Use these signatures:

```rust
pub fn trend(delta: f64) -> i64;
pub fn export_order(ids: &[i64]) -> Vec<i64>;
pub fn preview(text: &str, max: usize) -> String; // max is at least 1
pub fn slot(name: &str, slots: u32) -> u32; // slots is never 0
pub fn totals(events: &[(&str, i64)]) -> Vec<(String, i64)>;
pub fn page(raw: Option<&str>) -> i64;
pub fn display_name(nick: Option<&str>, name: &str) -> String;
```
