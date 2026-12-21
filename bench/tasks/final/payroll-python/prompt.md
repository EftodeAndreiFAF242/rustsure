Please port `legacy/payroll.py` to Rust (`src/lib.rs`). The report module will call it like this:

```rust
pub fn week_index(day: i64, start: i64) -> i64;
pub fn average(hours: &[i64]) -> Option<f64>;
pub fn initials(name: &str) -> String;
pub fn mask(account: &str) -> String;
pub fn chunks(code: &str, width: usize) -> Vec<String>; // width is at least 1
pub fn by_department(rows: &[(&str, &str)]) -> Vec<(String, Vec<String>)>;
pub fn ranking(scores: &[(&str, i64)]) -> Vec<String>;
pub fn share(part: i64, total: i64) -> String;
pub fn yes(text: &str) -> bool;
```
