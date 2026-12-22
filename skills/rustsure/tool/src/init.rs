//! Writes the way of working into AGENTS.md. Agents put that file in front of the
//! model every time, while a small model often never opens a skill.

use std::path::Path;

const START: &str = "<!-- rustsure:start -->";
const END: &str = "<!-- rustsure:end -->";

pub fn run(root: &Path) -> Result<(), String> {
    let file = root.join("AGENTS.md");
    let old = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("could not read {}: {e}", file.display())),
    };
    let new = put(&old, &block(&how_to_call(root)))?;
    if new == old {
        println!("{} is up to date", file.display());
        return Ok(());
    }
    std::fs::write(&file, new).map_err(|e| format!("could not write {}: {e}", file.display()))?;
    println!("wrote the steps for Rust work into {}", file.display());
    Ok(())
}

/// Short steps in a fixed order: that is what small models follow best.
fn block(call: &str) -> String {
    format!(
        "{START}
## Rust: follow these steps in this order

1. Before you write code, run `{call} scan`. It prints the mistakes that are made most often in this kind of project. Avoid each of them.
2. Write the code. Write tests too: for empty, negative, very large and non-ASCII input, and for errors. When you port code, run the original and copy its real output into the tests.
3. Run `{call} check`. It formats nothing by itself, so run `cargo fmt` first. Fix everything it reports and run it again.
4. You are finished only when it prints `verdict: PASS`. Until then, do not say that you are done.

Not sure how a function of a crate is called? Run `{call} api <crate> <name>`.
{END}
"
    )
}

/// The shortest command that works for everybody who has the project.
pub fn how_to_call(root: &Path) -> String {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let inside = |path: &Path| {
        let (path, root) = (path.canonicalize().ok()?, root.canonicalize().ok()?);
        Some(
            path.strip_prefix(root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/"),
        )
    };
    let run = |path: String| {
        let path = if path.contains(' ') {
            format!("\"{path}\"")
        } else {
            path
        };
        format!("cargo run -q --release --manifest-path {path} --")
    };
    // `cargo install` puts programs into a folder named `bin`, `cargo run` does not.
    let installed = std::env::current_exe()
        .is_ok_and(|exe| exe.parent().is_some_and(|folder| folder.ends_with("bin")));
    match inside(&manifest) {
        Some(path) => run(path),
        None if installed => "rustsure".into(),
        None => run(manifest.to_string_lossy().replace('\\', "/")),
    }
}

/// Replaces the block from an earlier run, or adds it at the end.
fn put(old: &str, block: &str) -> Result<String, String> {
    let (start, end) = (old.find(START), old.find(END));
    match (start, end) {
        (Some(a), Some(b)) if a < b => {
            let rest = old[b + END.len()..].trim_start_matches(['\r', '\n']);
            let gap = if rest.is_empty() { "" } else { "\n" };
            Ok(format!("{}{block}{gap}{rest}", &old[..a]))
        }
        (None, None) if old.trim().is_empty() => Ok(block.into()),
        (None, None) => Ok(format!("{}\n\n{block}", old.trim_end())),
        _ => Err(format!(
            "AGENTS.md has only one of `{START}` and `{END}`; remove it and run init again"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_others_wrote() {
        let first = put("# Our rules\n\nBe kind.\n", &block("one")).unwrap();
        assert!(first.starts_with("# Our rules\n\nBe kind.\n\n<!-- rustsure:start"));
        let more = format!("{first}\n## Later\n");
        let second = put(&more, &block("two")).unwrap();
        assert!(second.starts_with("# Our rules") && second.ends_with("\n\n## Later\n"));
        assert!(second.contains("`two scan`") && !second.contains("`one scan`"));
        assert_eq!(put(&second, &block("two")).unwrap(), second);
    }

    #[test]
    fn a_broken_block_is_not_guessed() {
        assert!(put("<!-- rustsure:start -->\ntext", &block("x")).is_err());
    }
}
