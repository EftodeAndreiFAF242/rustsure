use std::collections::HashMap;

pub fn trend(delta: f64) -> i64 {
    let down = delta.floor();
    (if delta - down >= 0.5 { down + 1.0 } else { down }) as i64
}

pub fn export_order(ids: &[i64]) -> Vec<i64> {
    let mut v = ids.to_vec();
    v.sort_by_cached_key(|n| n.to_string());
    v
}

pub fn preview(text: &str, max: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() <= max {
        return text.to_owned();
    }
    String::from_utf16_lossy(&units[..max - 1]) + "…"
}

pub fn slot(name: &str, slots: u32) -> u32 {
    let h = name.encode_utf16().fold(0_i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)));
    h.unsigned_abs() % slots
}

pub fn totals(events: &[(&str, i64)]) -> Vec<(String, i64)> {
    let mut place: HashMap<&str, usize> = HashMap::new();
    let mut sums: Vec<(String, i64)> = Vec::new();
    for (team, points) in events {
        let at = *place.entry(team).or_insert_with(|| {
            sums.push((team.to_string(), 0));
            sums.len() - 1
        });
        sums[at].1 += points;
    }
    let index = |k: &str| k.parse::<u32>().ok().filter(|n| *n < u32::MAX && n.to_string() == k);
    sums.sort_by_key(|(k, _)| index(k).map_or((1, 0), |n| (0, n)));
    sums
}

pub fn page(raw: Option<&str>) -> i64 {
    let s = raw.unwrap_or("").trim_start();
    let (sign, digits) = match s.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, s.strip_prefix('+').unwrap_or(s)),
    };
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    match digits[..end].parse::<i64>() {
        Ok(n) if n != 0 => sign * n,
        _ => 1,
    }
}

pub fn display_name(nick: Option<&str>, name: &str) -> String {
    nick.filter(|n| !n.is_empty()).unwrap_or(name).to_owned()
}
