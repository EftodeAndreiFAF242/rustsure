use std::collections::HashSet;

pub fn rating(stars: &[f64]) -> f64 {
    let x = stars.iter().sum::<f64>() / stars.len() as f64 * 10.0;
    let down = x.floor();
    let rounded = if x - down >= 0.5 { down + 1.0 } else { down };
    if rounded.is_nan() { 0.0 } else { rounded / 10.0 }
}

pub fn column(name: &str, width: usize) -> String {
    let mut units: Vec<u16> = name.encode_utf16().collect();
    units.resize(width, u16::from(b'.'));
    String::from_utf16_lossy(&units)
}

pub fn tags(raw: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut v: Vec<String> = raw.split(',').map(str::trim).filter(|t| !t.is_empty() && seen.insert(*t)).map(Into::into).collect();
    v.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    v
}

pub fn price(raw: &str) -> Option<f64> {
    let s = raw.replacen(',', ".", 1);
    let s = s.trim();
    match s {
        "" => return Some(0.0),
        "Infinity" | "+Infinity" => return Some(f64::INFINITY),
        "-Infinity" => return Some(f64::NEG_INFINITY),
        _ => {}
    }
    if let Some(hex) = s.strip_prefix("0x").or(s.strip_prefix("0X")) {
        return u64::from_str_radix(hex, 16).ok().map(|n| n as f64);
    }
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E')).then(|| s.parse().ok())?
}

pub fn link(path: &str, params: &[(&str, Option<&str>)]) -> String {
    let query: Vec<String> = params
        .iter()
        .filter_map(|(k, v)| Some((k, v.filter(|v| !v.is_empty())?)))
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect();
    if query.is_empty() { path.into() } else { format!("{path}?{}", query.join("&")) }
}

fn encode(text: &str) -> String {
    text.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { out.push(char::from(b)) } else { out += &format!("%{b:02X}") }
        out
    })
}

pub fn stock_label(count: Option<i64>) -> String {
    match count {
        None => "unknown".into(),
        Some(n) if n > 99 => "99+".into(),
        Some(n) => n.to_string(),
    }
}

pub fn version_parts(version: &str) -> Vec<i64> {
    version
        .split('.')
        .map(|p| {
            let p = p.trim_start();
            let (sign, p) = p.strip_prefix('-').map_or((1, p.strip_prefix('+').unwrap_or(p)), |r| (-1, r));
            let end = p.find(|c: char| !c.is_ascii_digit()).unwrap_or(p.len());
            sign * p[..end].parse::<i64>().unwrap_or(0)
        })
        .collect()
}
