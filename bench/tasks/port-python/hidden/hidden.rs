use invoice::*;

#[test]
fn negative_minutes() {
    assert_eq!(split_minutes(125, 60), (2, 5));
    assert_eq!(split_minutes(-7, 15), (-1, 8));
    assert_eq!(split_minutes(-30, 15), (-2, 0));
    assert_eq!(split_minutes(7, -15), (-1, -8));
}

#[test]
fn vat_rounds_like_python() {
    assert_eq!(vat(100.0, 19.0), 19.0);
    assert_eq!(vat(2.5, 5.0), 0.12);
    assert_eq!(vat(13.375, 20.0), 2.67);
    assert_eq!(vat(12.5, 1.0), 0.12);
    assert_eq!(vat(37.5, 1.0), 0.38);
}

#[test]
fn references() {
    assert_eq!(short_ref("##-inv-00123-"), "-00123");
    assert_eq!(short_ref("#ab"), "AB");
    assert_eq!(short_ref("- no-äöüß1 "), "-ÄÖÜSS1");
    assert_eq!(short_ref(""), "");
}

#[test]
fn top_items_keep_first_seen_order() {
    let names = ["pen", "cup", "bag", "cup", "pen", "mug", "bag", "bag"];
    assert_eq!(top_items(&names, 3), ["bag", "pen", "cup"]);
    assert_eq!(top_items(&["z", "a", "m", "b"], 2), ["z", "a"]);
    assert_eq!(top_items(&["z"], 9), ["z"]);
}

#[test]
fn priciest_takes_the_first_of_equals() {
    assert_eq!(priciest(&[("a", 1.0), ("b", 9.5), ("c", 9.5)]).as_deref(), Some("b"));
    assert_eq!(priciest(&[]), None);
}

#[test]
fn quantities() {
    assert_eq!(parse_qty(" 42\n"), Some(42));
    assert_eq!(parse_qty("+7"), Some(7));
    assert_eq!(parse_qty("1_000"), Some(1000));
    for bad in ["", " ", "4.0", "1__0", "_1", "1_", "+ 1", "0x10", "99999999999999999999"] {
        assert_eq!(parse_qty(bad), None, "{bad:?}");
    }
    assert_eq!(parse_qty("-9223372036854775808"), Some(i64::MIN));
}

#[test]
fn money_format() {
    assert_eq!(money(1234567.891), "1,234,567.89");
    assert_eq!(money(-1234.5), "-1,234.50");
    assert_eq!(money(-999.0), "-999.00");
    assert_eq!(money(0.125), "0.12");
    assert_eq!(money(999.999), "1,000.00");
}

#[test]
fn headings() {
    assert_eq!(heading("they're 3rd-party ITEMS"), "They'Re 3Rd-Party Items");
    assert_eq!(heading("élan vital"), "Élan Vital");
}
