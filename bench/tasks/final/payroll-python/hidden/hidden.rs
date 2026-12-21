use payroll::*;

#[test]
fn weeks_before_the_start() {
    assert_eq!([(20, 6), (6, 6), (5, 6), (-1, 6), (-2, 5)].map(|(d, s)| week_index(d, s)), [2, 0, -1, -1, -1]);
}

#[test]
fn averages() {
    let cases: [(&[i64], f64); 5] = [(&[8, 7], 7.5), (&[1, 2, 2, 2], 1.8), (&[1, 0, 0, 0], 0.2), (&[3, 0, 0, 0], 0.8), (&[-1, 0, 0, 0], -0.2)];
    for (hours, expected) in cases {
        assert_eq!(average(hours), Some(expected), "{hours:?}");
    }
    assert_eq!(average(&[]), None);
}

#[test]
fn average_rounds_the_exact_value() {
    let mut hours = [0; 20];
    hours[0] = 15; // 0.75
    assert_eq!(average(&hours), Some(0.8));
    hours[0] = 13; // 0.65, which is stored as a little more
    assert_eq!(average(&hours), Some(0.7));
    hours[0] = 3; // 0.15, which is stored as a little less
    assert_eq!(average(&hours), Some(0.1));
}

#[test]
fn initials_of_names() {
    assert_eq!(["ada  lovelace", " émile zola", "ßeta x", ""].map(initials), ["AL", "ÉZ", "SSX", ""]);
}

#[test]
fn masks() {
    assert_eq!(["12345678", "123", "", "ÄÖ345678"].map(mask), ["****5678", "123", "", "****5678"]);
}

#[test]
fn chunks_of_characters() {
    assert_eq!(chunks("ABCDEFG", 3), ["ABC", "DEF", "G"]);
    assert_eq!(chunks("žluť", 2), ["žl", "uť"]);
    assert!(chunks("", 2).is_empty());
}

#[test]
fn departments_keep_their_order() {
    let got = by_department(&[("ops", "a"), ("dev", "b"), ("ops", "c"), ("art", "d")]);
    let names: Vec<(&str, String)> = got.iter().map(|(d, n)| (d.as_str(), n.join(""))).collect();
    assert_eq!(names, [("ops", "ac".to_string()), ("dev", "b".into()), ("art", "d".into())]);
}

#[test]
fn equal_scores_keep_their_order() {
    assert_eq!(ranking(&[("a", 1), ("b", 3), ("c", 3), ("d", 2), ("e", 3)]), ["b", "c", "e", "d", "a"]);
}

#[test]
fn shares() {
    let cases = [((1, 3), "33.3%"), ((1, 1), "100.0%"), ((1, 16), "6.2%"), ((5, 0), "n/a"), ((-1, 8), "-12.5%"), ((25, 2), "1250.0%")];
    for ((part, total), expected) in cases {
        assert_eq!(share(part, total), expected);
    }
}

#[test]
fn yes_words() {
    assert_eq!([" YES\n", "True", "1", "yep", ""].map(yes), [true, true, true, false, false]);
}
