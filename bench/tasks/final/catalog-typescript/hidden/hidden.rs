use catalog::*;

#[test]
fn ratings() {
    assert_eq!(rating(&[5.0, 4.0]), 4.5);
    assert_eq!(rating(&[4.0, 4.0, 5.0]), 4.3);
    assert_eq!(rating(&[0.25]), 0.3);
}

#[test]
fn rating_of_nothing_and_below_zero() {
    assert_eq!(rating(&[]), 0.0);
    assert_eq!(rating(&[-0.25]), -0.2);
}

#[test]
fn columns() {
    assert_eq!(column("tea", 6), "tea...");
    assert_eq!(column("green tea", 5), "green");
    assert_eq!(column("", 2), "..");
}

#[test]
fn column_width_of_symbols() {
    assert_eq!(column("čaj 🍵", 8), "čaj 🍵..");
    assert_eq!(column("🍵🍵", 4), "🍵🍵");
}

#[test]
fn tag_lists() {
    assert_eq!(tags(" b, a,,B ,a, é,z"), ["B", "a", "b", "z", "é"]);
    assert!(tags("").is_empty());
}

#[test]
fn prices() {
    for (raw, expected) in [("12,50", Some(12.5)), ("  7 ", Some(7.0)), ("1,2,3", None), ("x", None), ("-0,5", Some(-0.5)), (".5", Some(0.5)), ("5.", Some(5.0)), ("+3", Some(3.0)), ("12 50", None)] {
        assert_eq!(price(raw), expected, "{raw:?}");
    }
}

#[test]
fn prices_only_javascript_accepts_or_refuses() {
    assert_eq!(price(""), Some(0.0));
    assert_eq!(price("  "), Some(0.0));
    for word in ["nan", "NaN", "inf", "infinity"] {
        assert_eq!(price(word), None, "{word}");
    }
}

#[test]
fn links() {
    let params = [("q", Some("tea & čaj")), ("page", None), ("sort", Some("")), ("a b", Some("(1)!*'~"))];
    assert_eq!(link("/s", &params), "/s?q=tea%20%26%20%C4%8Daj&a%20b=(1)!*'~");
    assert_eq!(link("/s", &[("x", None)]), "/s");
}

#[test]
fn labels_and_versions() {
    assert_eq!([None, Some(0), Some(99), Some(100), Some(-1)].map(stock_label), ["unknown", "0", "99", "99+", "-1"]);
    assert_eq!(version_parts("1.2.3"), [1, 2, 3]);
    assert_eq!(version_parts("1.x"), [1, 0]);
    assert_eq!(version_parts(""), [0]);
    assert_eq!(version_parts("2.0-beta.7"), [2, 0, 7]);
    assert_eq!(version_parts(" 3.4rc1"), [3, 4]);
}
