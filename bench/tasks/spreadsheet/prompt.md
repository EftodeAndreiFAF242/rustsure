Write a small spreadsheet engine in `src/lib.rs`, with this public API:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value { Empty, Number(i64), Error }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetError { BadCell, BadFormula, Cycle }

impl Sheet { // Sheet also implements Default
    pub fn new() -> Sheet;
    pub fn set(&mut self, cell: &str, input: &str) -> Result<(), SetError>;
    pub fn get(&self, cell: &str) -> Value;
    pub fn undo(&mut self) -> bool;
}
```

- A cell name is one to three letters and a row number from 1, such as `B12`. Lower case means the same cell. `set` with a wrong name is `BadCell`; `get` with a wrong name is `Empty`.
- The input is a whole number, or `=` and a formula with numbers, cell names, `+ - * /`, unary minus and parentheses, with the usual precedence and optional spaces. An empty input clears the cell. Anything else is `BadFormula`.
- `/` divides whole numbers and cuts toward zero. Division by zero and results that do not fit in `i64` are `Value::Error`, and so is everything calculated from them. An empty cell counts as 0 in a formula.
- `get` always shows the current value, also when cells it depends on were set later.
- A `set` that would make a cell depend on itself, directly or through others, is `Cycle`. A failed `set` changes nothing.
- `undo` takes back the last successful `set` and returns false when there is nothing left. It can be called many times.
- Sheets can have 100,000 cells.
