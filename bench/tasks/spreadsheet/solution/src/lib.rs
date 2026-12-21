use std::collections::{HashMap, HashSet};

type Cell = (u32, u32);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value { Empty, Number(i64), Error }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetError { BadCell, BadFormula, Cycle }

/// Postfix order, so evaluating needs a stack of numbers and no recursion.
#[derive(Debug, Clone)]
enum Op { Num(i64), Cell(Cell), Neg, Bin(u8) }

#[derive(Debug, Default)]
pub struct Sheet {
    cells: HashMap<Cell, Vec<Op>>,
    history: Vec<(Cell, Option<Vec<Op>>)>,
    /// How many formulas mention each cell. A cell nobody mentions closes no cycle.
    uses: HashMap<Cell, usize>,
}

impl Sheet {
    pub fn new() -> Sheet { Sheet::default() }

    pub fn set(&mut self, cell: &str, input: &str) -> Result<(), SetError> {
        let cell = parse_cell(cell).ok_or(SetError::BadCell)?;
        let input = input.trim();
        let new = if input.is_empty() {
            None
        } else if let Some(formula) = input.strip_prefix('=') {
            Some(parse(formula).ok_or(SetError::BadFormula)?)
        } else {
            Some(vec![Op::Num(input.parse().map_err(|_| SetError::BadFormula)?)])
        };
        if new.as_ref().is_some_and(|ops| self.reaches(ops, cell)) {
            return Err(SetError::Cycle);
        }
        let old = self.replace(cell, new);
        self.history.push((cell, old));
        Ok(())
    }

    pub fn undo(&mut self) -> bool {
        let Some((cell, old)) = self.history.pop() else { return false };
        self.replace(cell, old);
        true
    }

    fn replace(&mut self, cell: Cell, new: Option<Vec<Op>>) -> Option<Vec<Op>> {
        for c in new.iter().flat_map(|o| refs(o)) {
            *self.uses.entry(c).or_default() += 1;
        }
        let old = match new {
            Some(ops) => self.cells.insert(cell, ops),
            None => self.cells.remove(&cell),
        };
        for c in old.iter().flat_map(|o| refs(o)) {
            if let Some(n) = self.uses.get_mut(&c) {
                *n -= 1;
            }
        }
        old
    }

    fn reaches(&self, ops: &[Op], target: Cell) -> bool {
        let used = self.uses.get(&target).is_some_and(|n| *n > 0);
        if !used && !refs(ops).any(|c| c == target) {
            return false;
        }
        let mut seen = HashSet::new();
        let mut todo: Vec<Cell> = refs(ops).collect();
        while let Some(c) = todo.pop() {
            if c == target {
                return true;
            }
            if seen.insert(c) {
                todo.extend(self.cells.get(&c).into_iter().flat_map(|o| refs(o)));
            }
        }
        false
    }

    pub fn get(&self, cell: &str) -> Value {
        let Some(start) = parse_cell(cell) else { return Value::Empty };
        if !self.cells.contains_key(&start) {
            return Value::Empty;
        }
        let mut done: HashMap<Cell, Option<i64>> = HashMap::new();
        let mut todo = vec![start];
        while let Some(&c) = todo.last() {
            let ops = self.cells.get(&c).map_or(&[][..], |o| o);
            let before = todo.len();
            todo.extend(refs(ops).filter(|r| !done.contains_key(r)));
            if todo.len() == before {
                done.insert(c, if ops.is_empty() { Some(0) } else { eval(ops, &done) });
                todo.pop();
            }
        }
        done[&start].map_or(Value::Error, Value::Number)
    }
}

fn refs(ops: &[Op]) -> impl Iterator<Item = Cell> + '_ {
    ops.iter().filter_map(|op| if let Op::Cell(c) = op { Some(*c) } else { None })
}

fn eval(ops: &[Op], known: &HashMap<Cell, Option<i64>>) -> Option<i64> {
    let mut stack = Vec::new();
    for op in ops {
        let value = match op {
            Op::Num(n) => *n,
            Op::Cell(c) => (*known.get(c)?)?,
            Op::Neg => stack.pop().and_then(i64::checked_neg)?,
            Op::Bin(sign) => {
                let (b, a): (i64, i64) = (stack.pop()?, stack.pop()?);
                match sign {
                    b'+' => a.checked_add(b),
                    b'-' => a.checked_sub(b),
                    b'*' => a.checked_mul(b),
                    _ => a.checked_div(b),
                }?
            }
        };
        stack.push(value);
    }
    stack.pop()
}

fn parse_cell(name: &str) -> Option<Cell> {
    let split = name.find(|c: char| !c.is_ascii_alphabetic())?;
    let (letters, digits) = name.split_at(split);
    if letters.is_empty() || letters.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let column = letters.bytes().fold(0, |n, b| n * 27 + u32::from(b.to_ascii_uppercase() - b'@'));
    digits.parse().ok().filter(|row| *row > 0).map(|row| (column, row))
}

/// Shunting-yard: operators wait on a stack of their own, so depth costs memory only.
fn parse(text: &str) -> Option<Vec<Op>> {
    let (mut out, mut wait, mut i, mut operand) = (Vec::new(), Vec::<u8>::new(), 0, true);
    let bytes = text.as_bytes();
    let rank = |op: u8| match op { b'+' | b'-' => 1, b'*' | b'/' => 2, b'n' => 3, _ => 0 };
    let emit = |out: &mut Vec<Op>, op| out.push(if op == b'n' { Op::Neg } else { Op::Bin(op) });
    while let Some(&b) = bytes.get(i) {
        let start = i;
        i += 1;
        match b {
            b' ' => {}
            b'(' if operand => wait.push(b),
            b'-' if operand => wait.push(b'n'),
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' if operand => {
                while bytes.get(i).is_some_and(u8::is_ascii_alphanumeric) { i += 1; }
                let word = &text[start..i];
                out.push(if b.is_ascii_digit() { Op::Num(word.parse().ok()?) } else { Op::Cell(parse_cell(word)?) });
                operand = false;
            }
            b')' if !operand => loop {
                match wait.pop()? { b'(' => break, op => emit(&mut out, op) }
            },
            b'+' | b'-' | b'*' | b'/' if !operand => {
                while let Some(op) = wait.pop_if(|op| rank(*op) >= rank(b)) { emit(&mut out, op); }
                wait.push(b);
                operand = true;
            }
            _ => return None,
        }
    }
    while let Some(op) = wait.pop() {
        if op == b'(' { return None; }
        emit(&mut out, op);
    }
    (!operand).then_some(out)
}
