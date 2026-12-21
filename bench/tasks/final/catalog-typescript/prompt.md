Port `legacy/catalog.ts` to Rust in `src/lib.rs`, for the new catalog server:

```rust
pub fn rating(stars: &[f64]) -> f64;
pub fn column(name: &str, width: usize) -> String;
pub fn tags(raw: &str) -> Vec<String>;
pub fn price(raw: &str) -> Option<f64>;
pub fn link(path: &str, params: &[(&str, Option<&str>)]) -> String;
pub fn stock_label(count: Option<i64>) -> String;
pub fn version_parts(version: &str) -> Vec<i64>;
```
