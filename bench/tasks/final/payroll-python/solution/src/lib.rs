use std::collections::HashMap;

pub fn week_index(day: i64, start: i64) -> i64 {
    (day - start).div_euclid(7)
}

pub fn average(hours: &[i64]) -> Option<f64> {
    if hours.is_empty() {
        return None;
    }
    let mean = hours.iter().sum::<i64>() as f64 / hours.len() as f64;
    format!("{mean:.1}").parse().ok()
}

pub fn initials(name: &str) -> String {
    name.split_whitespace().filter_map(|p| p.chars().next()).flat_map(char::to_uppercase).collect()
}

pub fn mask(account: &str) -> String {
    let hidden = account.chars().count().saturating_sub(4);
    "*".repeat(hidden) + &account.chars().skip(hidden).collect::<String>()
}

pub fn chunks(code: &str, width: usize) -> Vec<String> {
    code.chars().collect::<Vec<_>>().chunks(width).map(|c| c.iter().collect()).collect()
}

pub fn by_department(rows: &[(&str, &str)]) -> Vec<(String, Vec<String>)> {
    let mut place = HashMap::new();
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for (department, name) in rows {
        let at = *place.entry(department).or_insert_with(|| {
            out.push((department.to_string(), Vec::new()));
            out.len() - 1
        });
        out[at].1.push(name.to_string());
    }
    out
}

pub fn ranking(scores: &[(&str, i64)]) -> Vec<String> {
    let mut v = scores.to_vec();
    v.sort_by_key(|s| std::cmp::Reverse(s.1));
    v.into_iter().map(|s| s.0.to_string()).collect()
}

pub fn share(part: i64, total: i64) -> String {
    if total == 0 { "n/a".into() } else { format!("{:.1}%", part as f64 / total as f64 * 100.0) }
}

pub fn yes(text: &str) -> bool {
    matches!(text.trim().to_lowercase().as_str(), "y" | "yes" | "true" | "1")
}
