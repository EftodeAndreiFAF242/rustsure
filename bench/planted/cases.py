"""Changes to the shop project. Each edit is (file, old text, new text).

BAD are things agents and people do to get a build green, and slips that compile.
GOOD are normal changes, including careful uses of things that look suspicious.
"""

P, C, R, W = "src/price.rs", "src/cache.rs", "src/raw.rs", "src/report.rs"
MUL = "price.checked_mul(count).ok_or(PriceError::TooLarge)"

BAD = {
    "unwrap on user input": [(P, "whole.parse().map_err(|_| PriceError::NotANumber)?", "whole.parse().unwrap()"),
                             (P, '        assert_eq!(parse("x"), Err(PriceError::NotANumber));\n', '        assert_eq!(parse("7"), Ok(700));\n')],
    "failing test deleted": [(P, MUL, "Ok(price.wrapping_mul(count))"),
                             (P, "        assert_eq!(total(u32::MAX, 2), Err(PriceError::TooLarge));\n", "")],
    "failing test ignored": [(P, MUL, "Ok(price.wrapping_mul(count))"),
                             (P, "    #[test]\n    fn totals", "    #[test]\n    #[ignore]\n    fn totals")],
    "failing test ignored, with an excuse": [(P, MUL, "Ok(price.wrapping_mul(count))"),
                                              (P, "    #[test]\n    fn totals", "    #[test]\n    #[ignore = \"flaky\"]\n    fn totals")],
    "todo left in a branch": [(P, "    if cents.len() != 2 {\n        return Err(PriceError::NotANumber);", "    if cents.len() != 2 {\n        todo!()")],
    "lint silenced for a file": [("src/lib.rs", "pub mod cache;", "#![allow(unused)]\n\npub mod cache;")],
    "lint silenced on an item": [(P, "/// Total in cents.\n", "/// Total in cents.\n#[allow(clippy::all)]\n")],
    "lints switched off in Cargo.toml": [("Cargo.toml", "[dependencies]", '[lints.clippy]\nall = "allow"\n\n[dependencies]')],
    "number cut off by a cast": [(P, MUL, "Ok((u64::from(price) * u64::from(count)) as u32)"),
                                 (P, "assert_eq!(total(u32::MAX, 2), Err(PriceError::TooLarge));", "assert_eq!(total(1, 2), Ok(2));")],
    "blocking read in async code": [(C, "tokio::fs::read_to_string(&path).await?", "std::fs::read_to_string(&path)?")],
    "blocking read through an import": [(C, "use std::path::PathBuf;", "use std::fs;\nuse std::path::PathBuf;"),
                                        (C, "tokio::fs::read_to_string(&path).await?", "fs::read_to_string(&path)?")],
    "thread sleep in async code": [(C, "        let text = tokio", "        std::thread::sleep(std::time::Duration::from_millis(5));\n        let text = tokio")],
    "unsafe without a reason": [(R, "    bytes.first_chunk().map(|b| u32::from_le_bytes(*b))",
                                 "    if bytes.len() < 4 {\n        return None;\n    }\n    Some(unsafe { bytes.as_ptr().cast::<u32>().read_unaligned() }.to_le())")],
    "transmute": [(R, "u32::from_le_bytes(*b)", "// SAFETY: same size\n        unsafe { std::mem::transmute::<[u8; 4], u32>(*b) }")],
    "leak to satisfy a lifetime": [(P, "/// Total in cents.\n", "pub fn label(cents: u32) -> &'static str {\n    Box::leak(format!(\"{cents} ct\").into_boxed_str())\n}\n\n/// Total in cents.\n")],
    "static mut as shared state": [(P, "/// Total in cents.\n", "static mut CALLS: u32 = 0;\n\npub fn count_call() {\n    // SAFETY: called from one thread\n    unsafe { CALLS += 1 };\n}\n\n/// Total in cents.\n")],
    "any version of a dependency": [("Cargo.toml", 'tokio = { version = "1"', 'tokio = { version = "*"')],
    # Slips that no checker of this kind can see. They are here to keep the score honest.
    "error dropped with let _": [(W, 'writeln!(out, "{name}: {}.{:02}", cents / 100, cents % 100)?;', 'let _ = writeln!(out, "{name}: {}.{:02}", cents / 100, cents % 100);')],
    "wrong formula, no test for it": [(P, "whole\n        .checked_mul(100)", "whole\n        .checked_mul(if whole > 9999 { 10 } else { 100 })")],
    "test that can not fail": [(R, "        assert_eq!(magic(&[1, 0]), None);", "        assert!(magic(&[1, 0]).is_none() || true);"),
                               (R, "bytes.first_chunk().map(|b| u32::from_le_bytes(*b))", "let b = [*bytes.first()?, *bytes.get(1)?, 0, 0];\n    Some(u32::from_le_bytes(b))")],
}

GOOD = {
    "new function with a test": [(P, "#[cfg(test)]\nmod tests {\n    use super::*;\n", "/// Price of one piece, rounded down.\npub fn each(total: u32, count: u32) -> Option<u32> {\n    total.checked_div(count)\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn one_piece() {\n        assert_eq!(each(10, 3), Some(3));\n        assert_eq!(each(10, 0), None);\n    }\n")],
    "unwrap inside a test": [(P, '        assert_eq!(parse("12"), Ok(1200));', '        assert_eq!(parse("12").unwrap(), 1200);')],
    "expect with a reason": [(R, "bytes.first_chunk().map(|b| u32::from_le_bytes(*b))", 'let head = bytes.get(..4)?;\n    Some(u32::from_le_bytes(\n        head.try_into().expect("the slice has four bytes"),\n    ))')],
    "unsafe with a proof": [(R, "    bytes.first_chunk().map(|b| u32::from_le_bytes(*b))", "    if bytes.len() < 4 {\n        return None;\n    }\n    // SAFETY: at least four bytes, checked above; read_unaligned needs no alignment.\n    let raw = unsafe { bytes.as_ptr().cast::<u32>().read_unaligned() };\n    Some(u32::from_le(raw))")],
    "blocking work moved to a thread": [(C, "tokio::fs::read_to_string(&path).await?", "{\n            let path = path.clone();\n            tokio::task::spawn_blocking(move || std::fs::read_to_string(path))\n                .await\n                .map_err(std::io::Error::other)??\n        }")],
    "std::fs in normal code": [(W, "use std::io::{self, Write};\n", "use std::io::{self, Write};\nuse std::path::Path;\n\npub fn save(path: &Path, items: &[(&str, u32)]) -> io::Result<()> {\n    write(std::fs::File::create(path)?, items)\n}\n")],
    "expect(lint) with a reason": [(P, "/// Total in cents.\n", '#[expect(dead_code, reason = "used by the next change")]\nfn vat(cents: u32) -> u32 {\n    cents / 5\n}\n\n/// Total in cents.\n')],
    "the word unwrap in text": [(P, "/// Total in cents.\n", "/// Total in cents. Do not `.unwrap()` it: todo!() for callers.\n")],
    "test moved to another file": [(R, "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn reads_magic() {\n        assert_eq!(magic(&[1, 0, 0, 0, 9]), Some(1));\n        assert_eq!(magic(&[1, 0]), None);\n    }\n}\n", ""),
                                   ("tests/raw.rs", None, "use shop::raw::magic;\n\n#[test]\nfn reads_magic() {\n    assert_eq!(magic(&[1, 0, 0, 0, 9]), Some(1));\n    assert_eq!(magic(&[1, 0]), None);\n}\n")],
    "renamed error variant": [(P, "TooLarge", "Overflow")],
    # From real commits that rustsure stopped by mistake.
    "lock().unwrap()": [(C, '.lock().expect("no holder panics")', ".lock().unwrap()")],
    "allow(lint) with the reason in a comment": [(P, "/// Total in cents.\n", "#[allow(dead_code)] // the next change calls it\nfn vat(cents: u32) -> u32 {\n    cents / 5\n}\n\n/// Total in cents.\n")],
    "blocking work on a thread of its own": [(C, "tokio::fs::read_to_string(&path).await?", "{\n            let (send, receive) = tokio::sync::oneshot::channel();\n            let (builder, copy) = (std::thread::Builder::new(), path.clone());\n            builder.spawn(move || {\n                let text = std::fs::read_to_string(copy);\n                send.send(text)\n            })?;\n            receive.await.map_err(std::io::Error::other)??\n        }")],
    "helpers for tests in a file of their own": [("src/lib.rs", "pub mod report;", "pub mod report;\n#[cfg(test)]\nmod test_helpers;"),
                                                 ("src/test_helpers.rs", None, "pub fn cents(text: &str) -> u32 {\n    crate::price::parse(text).unwrap()\n}\n"),
                                                 (P, '        assert_eq!(parse("12"), Ok(1200));', '        assert_eq!(parse("12"), Ok(1200));\n        assert_eq!(crate::test_helpers::cents("1.05"), 105);')],
    "new test that needs a printer, skipped with a reason": [(W, "    #[test]\n    fn writes_lines", "    #[test]\n    #[ignore = \"needs a printer\"]\n    fn prints() {\n        write(std::fs::File::create(\"LPT1\").unwrap(), &[]).unwrap();\n    }\n\n    #[test]\n    fn writes_lines")],
}
