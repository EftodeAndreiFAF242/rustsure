use std::collections::HashMap;

pub fn split_minutes(minutes: i64, block: i64) -> (i64, i64) {
    let (q, r) = (minutes / block, minutes % block);
    if r != 0 && (r < 0) != (block < 0) { (q - 1, r + block) } else { (q, r) }
}

pub fn vat(amount: f64, rate: f64) -> f64 {
    let x = amount * rate / 100.0;
    format!("{x:.2}").parse().unwrap_or(x)
}

pub fn short_ref(reference: &str) -> String {
    let s = reference.trim_matches(['#', '-', ' ']);
    let skip = s.chars().count().saturating_sub(6);
    s.chars().skip(skip).collect::<String>().to_uppercase()
}

pub fn top_items(names: &[&str], n: usize) -> Vec<String> {
    let mut place = HashMap::new();
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for name in names {
        let at = *place.entry(name).or_insert_with(|| {
            counts.push((name, 0));
            counts.len() - 1
        });
        counts[at].1 += 1;
    }
    counts.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
    counts.into_iter().take(n).map(|(s, _)| s.to_owned()).collect()
}

pub fn priciest(items: &[(&str, f64)]) -> Option<String> {
    let mut best = items.first()?;
    for item in items {
        if item.1 > best.1 {
            best = item;
        }
    }
    Some(best.0.to_owned())
}

pub fn parse_qty(text: &str) -> Option<i64> {
    let t = text.trim();
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    if digits.starts_with('_') || digits.ends_with('_') || digits.contains("__") {
        return None;
    }
    t.replace('_', "").parse().ok()
}

pub fn money(x: f64) -> String {
    let s = format!("{x:.2}");
    let (sign, s) = s.strip_prefix('-').map_or(("", s.as_str()), |r| ("-", r));
    let (whole, cents) = s.split_once('.').unwrap_or((s, "00"));
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out + "." + cents
}

pub fn heading(name: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in name.chars() {
        if inside { out.extend(c.to_lowercase()) } else { out.extend(c.to_uppercase()) }
        inside = c.is_alphabetic();
    }
    out
}
