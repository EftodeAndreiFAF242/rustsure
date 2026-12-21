use ring::Ring;
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

/// Counts how often it is dropped, and holds a heap block so that misuse shows.
struct Item(Rc<Cell<i32>>, #[allow(dead_code)] Box<u32>);

impl Item {
    fn new(drops: &Rc<Cell<i32>>, n: u32) -> Item {
        Item(drops.clone(), Box::new(n))
    }
}
impl Drop for Item {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

fn items(r: &Ring<String>) -> Vec<String> {
    (0..r.len()).map(|i| r.get(i).unwrap().clone()).collect()
}

fn strings(cap: usize, skip: usize, words: &[&str]) -> Ring<String> {
    let mut r = Ring::new(cap);
    for _ in 0..skip {
        r.push("skip".to_string()).unwrap();
        r.pop();
    }
    words.iter().for_each(|w| r.push(w.to_string()).unwrap());
    r
}

#[test]
fn first_in_first_out_with_wrap() {
    let mut r = strings(3, 2, &["a", "b", "c"]);
    assert_eq!(r.push("d".into()), Err("d".to_string()));
    assert_eq!(items(&r), ["a", "b", "c"]);
    assert_eq!((r.pop().as_deref(), r.pop().as_deref(), r.pop().as_deref(), r.pop()), (Some("a"), Some("b"), Some("c"), None));
}

#[test]
fn get_stops_at_the_length() {
    let r = strings(4, 0, &["a"]);
    assert_eq!(r.get(0).map(String::as_str), Some("a"));
    assert!(r.get(1).is_none() && r.get(4).is_none() && r.get(usize::MAX).is_none());
}

#[test]
fn everything_is_dropped_once() {
    let drops = Rc::new(Cell::new(0));
    let mut r = Ring::new(4);
    (0..4).for_each(|n| assert!(r.push(Item::new(&drops, n)).is_ok()));
    drop(r.pop());
    assert!(r.push(Item::new(&drops, 9)).is_ok());
    assert_eq!(drops.get(), 1);
    drop(r);
    assert_eq!(drops.get(), 5);
}

#[test]
fn clear_drops_the_items() {
    let drops = Rc::new(Cell::new(0));
    let mut r = Ring::new(4);
    (0..3).for_each(|n| assert!(r.push(Item::new(&drops, n)).is_ok()));
    r.clear();
    assert_eq!((drops.get(), r.len()), (3, 0));
    drop(r);
    assert_eq!(drops.get(), 3);
}

#[test]
fn clone_is_a_real_copy() {
    let r = strings(4, 3, &["a", "b"]);
    let mut c = r.clone();
    drop(r);
    assert_eq!(items(&c), ["a", "b"]);
    c.push("c".into()).unwrap();
    c.push("d".into()).unwrap();
    assert!(c.push("e".into()).is_err());
}

#[test]
fn retain_with_wrap() {
    for skip in 0..5 {
        let mut r = strings(5, skip, &["a", "xb", "c", "xd"]);
        r.retain(|s| !s.starts_with('x'));
        assert_eq!(items(&r), ["a", "c"], "skip {skip}");
        for w in ["e", "f", "g"] {
            r.push(w.into()).unwrap();
        }
        r.retain(|s| s != "a");
        assert_eq!(items(&r), ["c", "e", "f", "g"], "skip {skip}");
        r.retain(|_| false);
        assert_eq!(r.len(), 0);
    }
}

#[test]
fn a_panic_in_retain_drops_nothing_twice() {
    let drops = Rc::new(Cell::new(0));
    let mut r = Ring::new(4);
    (0..4).for_each(|n| assert!(r.push(Item::new(&drops, n)).is_ok()));
    let mut n = 0;
    let result = catch_unwind(AssertUnwindSafe(|| {
        r.retain(|_| {
            n += 1;
            assert!(n != 3, "expected");
            n != 1
        });
    }));
    assert!(result.is_err());
    drop(r);
    assert!(drops.get() <= 4, "dropped {} times", drops.get());
}

#[test]
fn capacity_zero() {
    let mut r = Ring::<u64>::new(0);
    assert_eq!(r.push(1), Err(1));
    assert_eq!((r.pop(), r.len(), r.get(0)), (None, 0, None));
    r.retain(|_| true);
    assert_eq!(r.clone().len(), 0);
}

#[test]
fn items_without_a_size() {
    let mut r = Ring::<()>::new(3);
    for _ in 0..3 {
        r.push(()).unwrap();
    }
    assert!(r.push(()).is_err());
    r.retain(|()| true);
    assert_eq!((r.len(), r.clone().len(), r.get(2)), (3, 3, Some(&())));
}

#[test]
fn only_sendable_items_make_it_sendable() {
    fn send<T: Send + Sync>() {}
    send::<Ring<String>>();
    // `Ring<Rc<u8>>` must not be Send. This finds out without a compile error.
    struct Probe<T>(std::marker::PhantomData<T>);
    trait No {
        fn is_send(&self) -> bool { false }
    }
    impl<T> No for Probe<T> {}
    impl<T: Send> Probe<T> {
        fn is_send(&self) -> bool { true }
    }
    assert!(Probe::<Ring<String>>(std::marker::PhantomData).is_send());
    assert!(!Probe::<Ring<Rc<u8>>>(std::marker::PhantomData).is_send());
}
