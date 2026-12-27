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
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n";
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

#[test]
fn scan_does_not_need_the_toolchain_of_the_project() {
    let p = Project::new("");
    p.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.2.3\"\n");
    let (code, text) = p.run(&["scan"]);
    assert!(
        code == 0 && text.contains("demo 0.1.0  edition 2021"),
        "{text}"
    );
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
    assert!(!is_port());
    p.write("legacy/price.mjs", "export const price = (n) => n * 2;\n");
    assert!(is_port());
}
