//! Runs `api`, `scan` and `init` on small throwaway projects.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

struct Project(PathBuf);

impl Project {
    /// A project without a library file. The space in the path is there on purpose.
    fn new(dependencies: &str) -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("rustsure api {} {n}", std::process::id()));
        let p = Project(dir);
        let start =
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nexclude = [\"shapes\", \"core\", \"extra\"]\n";
        p.write(
            "Cargo.toml",
            &format!("{start}\n[dependencies]\n{dependencies}"),
        );
        p.write("src/lib.rs", "pub fn half(n: u32) -> u32 {\n    n / 2\n}\n");
        p
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_rustsure"))
            .args(args)
            .current_dir(&self.0)
            .env("CARGO_NET_OFFLINE", "true")
            // A test must not install a toolchain.
            .env("RUSTUP_AUTO_INSTALL", "0")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.code().unwrap(), text)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // rustsure: ok the system cleans its temp folder if this fails
        let _ = std::fs::remove_dir_all(Path::new(&self.0));
    }
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "`{part}` is missing in:\n{text}");
    }
}

/// `geo` is the crate `shapes` under another name, and takes a part from `shapes-core`.
fn with_shapes() -> Project {
    let p = Project::new(
        "geo = { package = \"shapes\", path = \"shapes\" }\nextra = { path = \"extra\", optional = true }\n",
    );
    let package = |name: &str, more: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.2.0\"\nedition = \"2021\"\n{more}")
    };
    p.write("extra/src/lib.rs", "pub fn extra() {}\n");
    p.write("extra/Cargo.toml", &package("extra", ""));
    let more = "[features]\nsave = []\n[dependencies]\nshapes-core = { path = \"../core\" }\n";
    p.write("shapes/Cargo.toml", &package("shapes", more));
    p.write(
        "shapes/src/lib.rs",
        "\
mod circle;
mod helper;
pub use circle::*;
pub use shapes_core::{Side as Edge};
#[cfg(feature = \"save\")]
pub fn save(path: &str) {}
#[cfg(test)]
pub fn only_in_tests() {}
#[macro_export]
#[doc(alias = \"a\")]
macro_rules! area { ($shape:expr) => { $shape.area() }; }
macro_rules! shape { ($name:ident) => { pub fn $name(size: f64) -> Circle { todo!() } }; }
shape!(small);
",
    );
    p.write(
        "shapes/src/circle.rs",
        "\
pub struct Circle { pub r: f64, id: u8 }
pub type Round = Circle;
impl Round {
    /// Its area.
    pub fn area(
        &self,
    ) -> f64 { 0.0 }
    fn secret(&self) {}
}
impl Drop for Circle { fn drop(&mut self) {} }
",
    );
    p.write("shapes/src/helper.rs", "pub fn helper() {}\n");
    p.write("core/Cargo.toml", &package("shapes-core", ""));
    p.write(
        "core/src/lib.rs",
        "pub enum Side { Left, Right { at: u8 } }\n",
    );
    p
}

#[test]
fn api_shows_how_the_project_can_write_it() {
    let p = with_shapes();
    let api = |name: &str| p.run(&["api", "geo", name]).1;
    has(
        &api("Circle"),
        &[
            "shapes 0.2.0",
            "src/circle.rs:1  pub struct Circle   // shapes::Circle",
            "public fields: pub r: f64\n",
            "src/circle.rs:5  pub fn area(&self) -> f64   // in impl Round",
        ],
    );
    has(&api("Circle::area"), &["pub fn area(&self) -> f64"]);
    // From another crate, and under another name.
    has(
        &api("Edge"),
        &[
            "core/src/lib.rs:1  pub enum Side   // shapes::Edge",
            "variants: Left, Right { at: u8 }",
        ],
    );
    has(&api("area!"), &["area!($shape:expr)   // shapes::area"]);
    has(
        &api("small"),
        &[
            "shape!(small)   // a macro writes this item",
            "pub fn $name(size: f64) -> Circle",
        ],
    );
}

/// Many crates have one main type with their own name: `url::Url`, `bytes::Bytes`.
#[test]
fn api_tells_a_type_from_the_crate_with_its_name() {
    let p = Project::new("extra = { path = \"extra\" }\n");
    let package = "[package]\nname = \"extra\"\nversion = \"0.2.0\"\nedition = \"2021\"\n";
    p.write("extra/Cargo.toml", package);
    p.write(
        "extra/src/lib.rs",
        "\
pub struct Another;
impl Another { pub fn open() -> Another { Another } }
pub struct Extra;
impl Extra { pub fn open() -> Extra { Extra } }
",
    );
    let (_, text) = p.run(&["api", "extra", "Extra::open"]);
    has(&text, &["pub fn open() -> Extra "]);
    assert!(!text.contains("-> Another"), "{text}");
    // With the name of the crate in front it is the same question.
    let (_, text) = p.run(&["api", "extra", "extra::Extra::open"]);
    has(&text, &["pub fn open() -> Extra "]);
    assert!(!text.contains("-> Another"), "{text}");
}

/// `derive_more`, `bitflags` and others write methods that no line of the source shows.
#[test]
fn api_does_not_deny_a_method_that_a_macro_can_write() {
    let p = Project::new("extra = { path = \"extra\" }\n");
    let package = "[package]\nname = \"extra\"\nversion = \"0.2.0\"\nedition = \"2021\"\n";
    p.write(
        "extra/Cargo.toml",
        &format!("{package}[features]\nask = []\n"),
    );
    p.write(
        "extra/src/lib.rs",
        "\
#[derive(Debug, Clone)]
#[cfg_attr(feature = \"ask\", derive(more::IsVariant))]
pub enum Key { Enter }
#[derive(Debug)]
pub struct Row;
impl Row { other::getters!(); }
#[derive(Debug, Clone)]
pub struct Plain;
",
    );
    let api = |name: &str| p.run(&["api", "extra", name]).1;
    let key = api("Key::is_enter");
    has(
        &key,
        &[
            "The source of `extra::Key` (src/lib.rs:3) shows no `is_enter`.",
            "A macro can add it: derive(IsVariant) (needs the feature `ask`, off in this project)",
        ],
    );
    assert!(!key.contains("of its own"), "{key}");
    has(&api("Row::name"), &["A macro can add it: getters!"]);
    // Here nothing is hidden, so the answer is clear.
    let plain = api("Plain::name");
    has(
        &plain,
        &["`extra::Plain` (src/lib.rs:8) has no `name` of its own."],
    );
    assert!(!plain.contains("A macro"), "{plain}");
}

#[test]
fn api_never_offers_what_cannot_be_used() {
    let p = with_shapes();
    let api = |name: &str| p.run(&["api", "geo", name]).1;
    has(
        &api("save"),
        &["(needs the feature `save`, off in this project)"],
    );
    has(
        &api("helper"),
        &["no public item", "it is not public or hidden from the docs"],
    );
    has(&api("secret"), &["no public item"]);
    has(&api("only_in_tests"), &["no public item"]);
    has(
        &api("Circle::perimeter"),
        &[
            "`shapes::Circle` (src/circle.rs:1) has no `perimeter` of its own",
            "The type implements: Drop",
        ],
    );
}

#[test]
fn api_does_not_send_anybody_to_a_wrong_crate() {
    let p = with_shapes();
    let (code, text) = p.run(&["api", "shpaes", "Circle"]);
    has(&text, &["Did you mean `shapes`?"]);
    assert!(code == 3 && !text.contains("cargo add"), "{text}");
    // Only a crate that this project uses itself can be named in its code.
    has(
        &p.run(&["api", "shapes_core", "Side"]).1,
        &["note: this project does not depend on", "pub enum Side"],
    );
    has(
        &p.run(&["api", "extra", "extra"]).1,
        &["`extra` is an optional dependency", "pub fn extra()"],
    );
    let (_, text) = p.run(&["api", "std", "Vec"]);
    assert!(!text.contains("cargo add"), "{text}");
}

#[test]
fn scan_does_not_need_the_toolchain_of_the_project() {
    let p = Project::new("");
    p.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.2.3\"\n");
    let (code, text) = p.run(&["scan"]);
    assert!(
        code == 0 && text.contains("demo 0.1.0  edition 2021"),
        "{text}"
    );
    has(&text, &["`u32::try_from(n)`"]);
    let (code, text) = p.run(&["init"]);
    assert!(code == 0 && p.0.join("AGENTS.md").is_file(), "{text}");
}

#[test]
fn scan_names_a_javascript_program_and_not_the_page_next_to_it() {
    let p = Project::new("");
    let is_port = || {
        p.run(&["scan"])
            .1
            .contains("if you port the JavaScript code")
    };
    p.write("eslint.config.mjs", "export default [];\n");
    p.write("node_modules/a/index.js", "module.exports = 1;\n");
    p.write("static/theme.js", "export const dark = true;\n");
    p.write("web/menu.js", "document.title = 'x';\n");
    p.write(
        "ui/package.json",
        "{ \"dependencies\": { \"react\": \"^19.0.0\" } }",
    );
    p.write("ui/src/price.js", "export const price = (n) => n * 2;\n");
    p.write("tests/data/case.ts", "export const a = 1;\n");
    p.write("tests/test_all.py", "assert True\n");
    let (_, text) = p.run(&["scan"]);
    assert!(!text.contains("if you port"), "{text}");
    p.write("legacy/price.mjs", "export const price = (n) => n * 2;\n");
    assert!(is_port());
}
