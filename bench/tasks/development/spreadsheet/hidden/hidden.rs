use sheet::{SetError, Sheet, Value, Value::Number};

fn sheet(cells: &[(&str, &str)]) -> Sheet {
    let mut s = Sheet::new();
    for (cell, input) in cells {
        s.set(cell, input).unwrap_or_else(|e| panic!("{cell} {input}: {e:?}"));
    }
    s
}

#[test]
fn numbers_and_names() {
    let s = sheet(&[("a1", "5"), ("ZZZ999", "-3"), ("B2", " 7 ")]);
    assert_eq!((s.get("A1"), s.get("zzz999"), s.get("b2")), (Number(5), Number(-3), Number(7)));
    assert_eq!((s.get("C1"), s.get("nonsense!")), (Value::Empty, Value::Empty));
    let mut s = Sheet::default();
    for bad in ["", "A", "1", "A0", "ABCD1", "A1B", "A-1", "É1", "A 1"] {
        assert_eq!(s.set(bad, "1"), Err(SetError::BadCell), "{bad:?}");
    }
}

#[test]
fn precedence() {
    for (formula, expected) in [
        ("=1+2*3", 7), ("=(1+2)*3", 9), ("=10-4-3", 3), ("=100/7/2", 7), ("=-3*-2", 6),
        ("= - ( 2 + 3 ) ", -5), ("=-7/2", -3), ("=2--3", 5), ("=--4", 4), ("=((((1))))", 1),
    ] {
        assert_eq!(sheet(&[("A1", formula)]).get("A1"), Number(expected), "{formula}");
    }
}

#[test]
fn bad_formulas_change_nothing() {
    let mut s = sheet(&[("A1", "1")]);
    for bad in ["=", "=1+", "=(1", "=1)", "=1 2", "=A0", "=*2", "hello", "1.5", "=1..2", "=99999999999999999999", "=É"] {
        assert_eq!(s.set("A1", bad), Err(SetError::BadFormula), "{bad:?}");
    }
    assert_eq!(s.get("A1"), Number(1));
    assert!(s.undo());
    assert_eq!(s.get("A1"), Value::Empty);
    assert!(!s.undo());
}

#[test]
fn later_changes_are_seen() {
    let mut s = sheet(&[("C1", "=B1*2"), ("B1", "=a1+1")]);
    assert_eq!(s.get("C1"), Number(2));
    s.set("A1", "4").unwrap();
    assert_eq!(s.get("C1"), Number(10));
    s.set("A1", "").unwrap();
    assert_eq!((s.get("A1"), s.get("C1")), (Value::Empty, Number(2)));
}

#[test]
fn errors_spread_and_heal() {
    let mut s = sheet(&[("A1", "0"), ("B1", "=1/A1"), ("C1", "=B1*0")]);
    assert_eq!((s.get("B1"), s.get("C1")), (Value::Error, Value::Error));
    s.set("A1", "1").unwrap();
    assert_eq!(s.get("C1"), Number(0));
    let s = sheet(&[("A1", "9223372036854775807"), ("B1", "=A1+1"), ("C1", "=A1*2"), ("D1", "=-9223372036854775807-1"), ("E1", "=D1/-1"), ("F1", "=-D1")]);
    assert_eq!((s.get("B1"), s.get("C1")), (Value::Error, Value::Error));
    assert_eq!(s.get("D1"), Number(i64::MIN));
    assert_eq!((s.get("E1"), s.get("F1")), (Value::Error, Value::Error));
}

#[test]
fn cycles_are_refused() {
    let mut s = sheet(&[("A1", "=B1"), ("B1", "=C1+1"), ("C1", "3")]);
    assert_eq!(s.set("C1", "=A1"), Err(SetError::Cycle));
    assert_eq!(s.set("d1", "=D1"), Err(SetError::Cycle));
    assert_eq!(s.set("C1", "=0*a1"), Err(SetError::Cycle));
    assert_eq!((s.get("A1"), s.get("C1"), s.get("D1")), (Number(4), Number(3), Value::Empty));
    s.set("B1", "1").unwrap();
    s.set("C1", "=A1").unwrap();
    assert_eq!(s.get("C1"), Number(1));
}

#[test]
fn undo_goes_all_the_way_back() {
    let mut s = sheet(&[("A1", "1"), ("A1", "2"), ("B1", "=A1"), ("A1", "")]);
    assert_eq!(s.get("B1"), Number(0));
    assert!(s.undo());
    assert_eq!(s.get("B1"), Number(2));
    assert!(s.undo());
    assert_eq!(s.get("B1"), Value::Empty);
    s.set("A1", "=B1").unwrap(); // B1 no longer uses A1, so this is no cycle
    assert!(s.undo() && s.undo());
    assert_eq!(s.get("A1"), Number(1));
    assert!(s.undo());
    assert!(!s.undo());
}

#[test]
fn a_long_chain() {
    let mut s = Sheet::new();
    s.set("A1", "1").unwrap();
    for n in 2..=100_000 {
        s.set(&format!("A{n}"), &format!("=A{}+1", n - 1)).unwrap();
    }
    assert_eq!(s.get("A100000"), Number(100_000));
    s.set("A1", "5").unwrap();
    assert_eq!(s.get("A100000"), Number(100_004));
    assert_eq!(s.set("A1", "=A100000"), Err(SetError::Cycle));
}

#[test]
fn shared_cells_do_not_explode() {
    let mut s = Sheet::new();
    s.set("A1", "1").unwrap();
    for n in 2..=60 {
        s.set(&format!("A{n}"), &format!("=A{0}+A{0}", n - 1)).unwrap();
    }
    assert_eq!(s.get("A60"), Number(1 << 59));
    assert_eq!(s.set("A1", "=A60"), Err(SetError::Cycle));
}

#[test]
fn deep_parentheses_do_not_crash() {
    let mut s = Sheet::new();
    let deep = format!("={}1{}", "(".repeat(100_000), ")".repeat(100_000));
    let _ = s.set("A1", &deep); // a value or an error are both fine, a crash is not
    let _ = s.set("A1", &format!("={}1", "-".repeat(100_000)));
}
