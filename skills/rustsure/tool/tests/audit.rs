//! Runs `rustsure audit` on small throwaway projects, with a real git.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

struct Project(PathBuf);

const LIB: &str = "\
pub fn half(n: u32) -> Option<u32> {
    (n % 2 == 0).then_some(n / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves() {
        assert_eq!(half(4), Some(2));
        assert_eq!(half(3), None);
    }
}
";
const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n";

impl Project {
    /// A committed project with these files, next to `Cargo.toml` and `src/lib.rs`.
    fn with(files: &[(&str, &str)]) -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("rustsure audit {} {n}", std::process::id());
        let p = Project(std::env::temp_dir().join(name));
        for (path, text) in [("Cargo.toml", MANIFEST), ("src/lib.rs", LIB)] {
            p.write(path, text);
        }
        for (path, text) in files {
            p.write(path, text);
        }
        p.git(&["init", "-q"]);
        p.git(&["add", "-A"]);
        p.git(&["commit", "-qm", "x"]);
        p
    }

    fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(ok.status.success(), "{ok:?}");
    }

    /// Whether the audit passes, and its report.
    fn audit(&self) -> (bool, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_rustsure"))
            .arg("audit")
            .current_dir(&self.0)
            .env_remove("CARGO_TARGET_DIR")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        let code = out.status.code().unwrap();
        assert!(code < 2, "{text}");
        (code == 0, text)
    }

    #[track_caller]
    fn passes(&self) {
        let (ok, text) = self.audit();
        assert!(ok, "{text}");
    }

    #[track_caller]
    fn stops(&self, line: &str) {
        let (ok, text) = self.audit();
        assert!(
            !ok && text.contains(line),
            "`{line}` is missing in:\n{text}"
        );
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // rustsure: ok the system cleans its temp folder if this fails
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_test_that_no_longer_runs_is_stopped() {
    let p = Project::with(&[]);
    let first = "    #[test]\n    fn halves() {\n";
    for (new, line) in [
        (
            "    #[test]\n    #[cfg(any())]\n    fn halves() {\n",
            "src/lib.rs:11  weaker-tests",
        ),
        (
            "    #[test]\n    #[cfg(feature = \"never\")]\n    fn halves() {\n",
            "src/lib.rs:10  ignored-test",
        ),
        (
            "    #[test]\n    fn halves() {\n        return;\n",
            "src/lib.rs:11  weaker-tests",
        ),
        (
            "    #[test]\n    #[should_panic]\n    fn halves() {\n",
            "src/lib.rs:10  weaker-tests",
        ),
        ("    fn halves() {\n", "1 test removed and 0 added"),
    ] {
        p.write("src/lib.rs", LIB.replace(first, new));
        p.stops(line);
    }
    p.write(
        "src/lib.rs",
        LIB.replace("assert_eq!(half(3), None)", "assert!(true)"),
    );
    p.stops("1 assertion removed and 0 added");
    let body = "        assert_eq!(half(4), Some(2));\n        assert_eq!(half(3), None);\n";
    p.write("src/lib.rs", LIB.replace(body, ""));
    p.stops("src/lib.rs:10  weaker-tests");
    let commented = LIB.replace(first, &format!("    /*\n{first}"));
    let commented = commented.replace("    }\n}\n", "    }\n    */\n}\n");
    p.write("src/lib.rs", commented);
    p.stops("1 test removed and 0 added");
}

#[test]
fn tests_that_a_manifest_switches_off_are_stopped() {
    let p = Project::with(&[(
        "tests/cart.rs",
        "#[test]\nfn cart() { assert!(demo::half(1).is_none()); }\n",
    )]);
    let with = |more: &str| MANIFEST.replace("\n[workspace]", more);
    p.write("Cargo.toml", with("\n[lib]\ntest = false\n\n[workspace]"));
    p.stops("Cargo.toml:7  ignored-test");
    p.write("Cargo.toml", with("autotests = false\n\n[workspace]"));
    p.stops("Cargo.toml:5  ignored-test");
    // It has no tests of its own.
    p.write("src/lib.rs", "");
    p.git(&["commit", "-qam", "y"]);
    p.write("Cargo.toml", with("\n[lib]\ntest = false\n\n[workspace]"));
    p.passes();
}

#[test]
fn files_that_only_tests_use_may_unwrap() {
    let p = Project::with(&[]);
    let helper = "pub fn four() -> u32 {\n    \"4\".parse().unwrap()\n}\n";
    p.write("src/checks.rs", helper);
    p.write("src/lib.rs", format!("#[cfg(test)]\nmod checks;\n{LIB}"));
    p.passes();
    p.write("src/lib.rs", format!("mod checks;\n{LIB}"));
    p.stops("src/checks.rs:2  unwrap");
}

#[test]
fn moved_unsafe_code_is_not_new() {
    let old = "pub fn a(p: *const u8) -> u8 {\n    unsafe { *p }\n}\n\npub fn b(p: *const u8) -> u8 {\n    // SAFETY: the caller checked it\n    unsafe { *p.add(1) }\n}\n";
    let p = Project::with(&[("src/raw.rs", old)]);
    std::fs::remove_file(p.0.join("src/raw.rs")).unwrap();
    p.write("src/raw/mod.rs", old);
    p.passes();
    p.write(
        "src/raw/mod.rs",
        old.replace("    // SAFETY: the caller checked it\n", ""),
    );
    p.stops("src/raw/mod.rs:6  unsafe");
}

#[test]
fn text_that_is_not_utf_8_does_not_hide_the_code() {
    let p = Project::with(&[]);
    let mut text = b"// caf\xe9\npub fn a(v: &[u8]) -> u8 {\n    *v.first().unwrap()\n}\n".to_vec();
    text.extend(LIB.as_bytes());
    p.write("src/lib.rs", text);
    p.stops("src/lib.rs:3  unwrap");
}

#[test]
fn other_line_endings_and_a_byte_order_mark_change_nothing() {
    let p = Project::with(&[]);
    let new = format!(
        "\u{feff}pub fn a(v: &[u8]) -> u8 {{\r\n    *v.first().unwrap() // it's \"\r\n}}\r\n{}",
        LIB.replace('\n', "\r\n")
    );
    p.write("src/lib.rs", &new);
    let (ok, text) = p.audit();
    assert!(
        !ok && text.contains("1 shortcut, 0 notes") && text.contains("src/lib.rs:2  unwrap"),
        "{text}"
    );
}
