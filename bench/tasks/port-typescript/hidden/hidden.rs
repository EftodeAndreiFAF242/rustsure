use board::*;

#[test]
fn trend_rounds_halves_up() {
    assert_eq!((trend(2.5), trend(-2.5), trend(-2.51), trend(-0.4)), (3, -2, -3, 0));
}

#[test]
fn export_order_is_textual() {
    assert_eq!(export_order(&[10, 9, 1, 100, -5, 25]), [-5, 1, 10, 100, 25, 9]);
}

#[test]
fn preview_counts_like_js() {
    assert_eq!(preview("hello", 5), "hello");
    assert_eq!(preview("hello!", 5), "hell…");
    assert_eq!(preview("žluťoučký", 9), "žluťoučký");
    assert_eq!(preview("🦀🦀🦀", 6), "🦀🦀🦀");
    assert_eq!(preview("🦀🦀🦀", 5), "🦀🦀…");
    assert_eq!(preview("ab", 1), "…");
}

#[test]
fn slots_never_change() {
    assert_eq!(slot("Ana", 12), 8);
    assert_eq!(slot("a much longer player name", 12), 1);
    assert_eq!(slot("Žofie 🦀", 1000), 90);
    assert_eq!(slot("", 7), 0);
}

#[test]
fn slot_survives_the_smallest_int() {
    // The hash of this name is exactly -2147483648.
    assert_eq!(slot("polygenelubricants", 1000), 648);
}

#[test]
fn totals_in_object_order() {
    let events = [("red", 5), ("10", 1), ("blue", 2), ("2", 4), ("red", -1), ("007", 3)];
    let expected = [("2", 4), ("10", 1), ("red", 4), ("blue", 2), ("007", 3)];
    let expected: Vec<(String, i64)> = expected.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    assert_eq!(totals(&events), expected);
}

#[test]
fn pages() {
    let cases = [(None, 1), (Some(""), 1), (Some("7"), 7), (Some(" 12abc"), 12), (Some("0"), 1), (Some("abc"), 1), (Some("-3"), -3), (Some("2.9"), 2), (Some("+4"), 4)];
    for (raw, expected) in cases {
        assert_eq!(page(raw), expected, "{raw:?}");
    }
}

#[test]
fn empty_nick_falls_back() {
    assert_eq!(display_name(Some(""), "Ana"), "Ana");
    assert_eq!(display_name(None, "Ana"), "Ana");
    assert_eq!(display_name(Some(" "), "Ana"), " ");
}
