//! Looks up public items in the source of the exact crate versions this project
//! uses, so nobody has to trust a remembered signature.

mod cfg;
mod crates;
mod items;
mod tokens;

use crate::json::Json;
use cfg::State;
use crates::{Crate, Crates, Public, Target};
use items::{short, Item, Kind};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Lines for one crate. A type with more methods than this lists the rest by name.
const MAX_HITS: usize = 40;
const MAX_NAMES: usize = 24;
const MAX_TEXT: usize = 600;
const MAX_SIMILAR: usize = 12;

/// The crates that come with the compiler. Their source is a component of rustup.
const STANDARD: &[&str] = &["std", "core", "alloc", "proc_macro"];

#[derive(Default)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub dir: PathBuf,
    /// The first file of the library, and the name that code uses for it.
    pub root: PathBuf,
    pub lib: String,
    /// The features that are switched on in this project.
    pub features: BTreeSet<String>,
    /// The name of each dependency in the code, and its position in the list.
    pub deps: Vec<(String, usize)>,
    pub is_member: bool,
}

pub fn metadata(root: &Path, extra: &[&str]) -> Result<Json, String> {
    let run = |cargo: &mut Command| {
        let cargo = cargo
            .args(["metadata", "--format-version", "1"])
            .args(extra);
        cargo
            .output()
            .map_err(|e| format!("could not run cargo: {e}"))
    };
    // The dependencies belong to the toolchain of the project. To describe the project
    // itself any cargo will do, and it must not first download one.
    let mut out = None;
    if extra.contains(&"--no-deps") {
        out =
            manifest(root).and_then(|file| run(any_cargo().arg("--manifest-path").arg(file)).ok());
    }
    let out = match out.filter(|out| out.status.success()) {
        Some(out) => out,
        None => run(Command::new("cargo").current_dir(root))?,
    };
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Json::parse(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| "cargo metadata returned something that is not JSON".into())
}

/// Cargo from a folder outside of the project: rustup takes the default toolchain there,
/// whatever the `rust-toolchain.toml` of the project says.
pub fn any_cargo() -> Command {
    let mut cargo = Command::new("cargo");
    cargo.current_dir(std::env::temp_dir());
    cargo
}

fn manifest(dir: &Path) -> Option<PathBuf> {
    let dir = dir.canonicalize().ok()?;
    // Windows answers with `\\?\C:\...`, and cargo would repeat that in every path.
    let text = dir.to_str()?;
    let dir = Path::new(text.strip_prefix(r"\\?\").unwrap_or(text));
    let mut files = dir.ancestors().map(|folder| folder.join("Cargo.toml"));
    files.find(|file| file.is_file())
}

fn packages(meta: &Json) -> Vec<Package> {
    let list = meta.get("packages").list();
    let place: BTreeMap<&str, usize> = list
        .iter()
        .enumerate()
        .map(|(i, p)| (p.get("id").str(), i))
        .collect();
    let mut out: Vec<Package> = list.iter().map(package).collect();
    for member in meta.get("workspace_members").list() {
        if let Some(i) = place.get(member.str()) {
            out[*i].is_member = true;
        }
    }
    for node in meta.get("resolve").get("nodes").list() {
        let Some(i) = place.get(node.get("id").str()) else {
            continue;
        };
        let features = node.get("features").list().iter();
        out[*i].features = features.map(|f| f.str().to_string()).collect();
        let deps = node.get("deps").list().iter();
        out[*i].deps = deps
            .filter_map(|d| Some((d.get("name").str().into(), *place.get(d.get("pkg").str())?)))
            .collect();
    }
    out
}

fn package(p: &Json) -> Package {
    let targets = p.get("targets").list();
    let is_lib = |t: &&Json| {
        let kinds = t.get("kind").list().iter();
        let mut kinds = kinds.map(Json::str);
        kinds.any(|k| k.ends_with("lib") || k == "proc-macro")
    };
    // A program without a library can still be asked about its own functions.
    let target = targets.iter().find(is_lib).or(targets.first());
    let target = target.unwrap_or(&Json::Null);
    Package {
        name: p.get("name").str().into(),
        version: p.get("version").str().into(),
        dir: Path::new(p.get("manifest_path").str())
            .parent()
            .unwrap_or(Path::new("."))
            .into(),
        root: target.get("src_path").str().into(),
        lib: target.get("name").str().replace('-', "_"),
        ..Package::default()
    }
}

/// What was asked: `Router::route`, `sync::Mutex`, `json!` or a simple name.
struct Query {
    /// The parts in front of the name.
    above: Vec<String>,
    name: String,
}

impl Query {
    fn read(text: &str) -> Query {
        let text = text.trim().trim_end_matches("()").trim_end_matches('!');
        let mut parts: Vec<String> = text
            .split("::")
            .flat_map(|part| part.split('.'))
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect();
        Query {
            name: parts.pop().unwrap_or_default(),
            above: parts,
        }
    }

    /// What stands in front of the name, as a question of its own.
    fn owner(&self) -> Option<Query> {
        let (name, above) = self.above.split_last()?;
        Some(Query {
            above: above.to_vec(),
            name: name.clone(),
        })
    }

    fn fits_path(&self, path: &str) -> bool {
        let (above, name) = path.rsplit_once("::").unwrap_or(("", path));
        self.fits(above, name)
    }

    /// Does `tokio::sync::Mutex` end with what was asked for?
    fn fits(&self, path: &str, name: &str) -> bool {
        let parts: Vec<&str> = path.split("::").collect();
        name == self.name
            && parts.ends_with(&self.above.iter().map(String::as_str).collect::<Vec<_>>())
    }
}

pub fn run(root: &Path, krate: &str, pattern: Option<&str>) -> Result<(), String> {
    // `tokio::sync Mutex` and `tokio::spawn` are clear enough.
    let (krate, inner) = krate.split_once("::").unwrap_or((krate, ""));
    let (krate, version) = krate.split_once('@').unwrap_or((krate, ""));
    let asked: Vec<&str> = [inner, pattern.unwrap_or("")]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    let mut query = (!asked.is_empty()).then(|| Query::read(&asked.join("::")));
    if let Some(query) = &mut query {
        // `api tokio tokio::spawn`, but in `api url Url::join` it is the type.
        let is_crate = |first: &String| same(first, krate) && *first == first.to_lowercase();
        if query.above.first().is_some_and(is_crate) {
            query.above.remove(0);
        }
    }

    let (all, found) = if STANDARD.contains(&krate) {
        let all = standard(root)?;
        let found = all.iter().position(|p| p.name == krate);
        (all, found.into_iter().collect())
    } else {
        let meta = metadata(root, &[])?;
        let mut all = packages(&meta);
        // An optional dependency that no feature switches on is not in the list.
        let real = declared(&meta, krate);
        if real.is_some_and(|real| !all.iter().any(|p| p.name == real)) {
            if let Ok(more) = metadata(root, &["--all-features"]) {
                println!(
                    "note: `{krate}` is an optional dependency, and no feature switches it on now."
                );
                all = packages(&more);
            }
        }
        let found = choose(&all, krate, version)?;
        (all, found)
    };
    let several = found.len() > 1;
    for index in found {
        let crates = Crates::new(&all, index);
        let package = &all[index];
        if several {
            println!("for {}:", users(&all, index));
        }
        println!(
            "{} {}  {}",
            package.name,
            package.version,
            package.dir.display()
        );
        let lines = match &query {
            Some(query) => answer(&crates, &all, index, query),
            None => overview(&crates, index),
        };
        for line in lines {
            println!("  {line}");
        }
    }
    Ok(())
}

/// The same crate name, as `-` and `_` mean the same in it.
fn same(a: &str, b: &str) -> bool {
    a.replace('-', "_")
        .eq_ignore_ascii_case(&b.replace('-', "_"))
}

/// Picks the versions that the code of this project gets when it writes the name.
fn choose(all: &[Package], krate: &str, version: &str) -> Result<Vec<usize>, String> {
    let named = |i: &usize| same(&all[*i].name, krate) || same(&all[*i].lib, krate);
    let every: Vec<usize> = (0..all.len()).filter(named).collect();
    let mut direct = BTreeSet::new();
    for package in all.iter().filter(|p| p.is_member) {
        let deps = package.deps.iter();
        direct.extend(
            deps.filter(|(name, i)| same(name, krate) || named(i))
                .map(|(_, i)| *i),
        );
    }
    direct.extend(every.iter().filter(|i| all[**i].is_member));
    if !version.is_empty() {
        let fits = |i: &usize| all[*i].version.starts_with(version);
        let found: Vec<usize> = every.iter().copied().filter(fits).collect();
        if found.is_empty() {
            let have: Vec<&str> = every.iter().map(|i| all[*i].version.as_str()).collect();
            return Err(format!(
                "this project has no `{krate}` {version}, only: {}",
                if have.is_empty() {
                    "none".into()
                } else {
                    have.join(", ")
                }
            ));
        }
        return Ok(found);
    }
    let users = |i: &usize| users(all, *i);
    if direct.is_empty() && every.is_empty() {
        return Err(unknown(all, krate));
    }
    if direct.is_empty() {
        println!(
            "note: this project does not depend on `{krate}` itself, only through {}. To use it in code, add it to Cargo.toml first.",
            every.iter().map(users).collect::<Vec<_>>().join(", ")
        );
        return Ok(every);
    }
    for i in every.iter().filter(|i| !direct.contains(i)) {
        println!(
            "note: {} {} is here too, but only for {}. To look into that one: rustsure api {}@{} ..",
            all[*i].name, all[*i].version, users(i), all[*i].name, all[*i].version
        );
    }
    Ok(direct.into_iter().collect())
}

/// Some of the packages that depend on this one.
fn users(all: &[Package], index: usize) -> String {
    let uses = |p: &&Package| p.deps.iter().any(|(_, d)| *d == index);
    let names: Vec<&str> = all.iter().filter(uses).map(|p| p.name.as_str()).collect();
    names[..names.len().min(3)].join(", ")
}

/// The real name of a crate that a Cargo.toml of this project names.
fn declared<'a>(meta: &'a Json, krate: &str) -> Option<&'a str> {
    let members = meta.get("workspace_members").list();
    let is_member = |p: &&Json| members.iter().any(|m| m.str() == p.get("id").str());
    let packages = meta.get("packages").list().iter().filter(is_member);
    let mut deps = packages.flat_map(|p| p.get("dependencies").list());
    let found =
        deps.find(|d| same(d.get("name").str(), krate) || same(d.get("rename").str(), krate))?;
    Some(found.get("name").str())
}

fn unknown(all: &[Package], krate: &str) -> String {
    let mut near: Vec<(usize, &str)> = all
        .iter()
        .map(|p| {
            (
                distance(&p.name.replace('_', "-"), &krate.replace('_', "-")),
                p.name.as_str(),
            )
        })
        .filter(|(far, name)| *far <= 1 + name.len() / 5)
        .collect();
    near.sort_unstable();
    near.dedup();
    if near.is_empty() {
        return format!(
            "`{krate}` is not a dependency of this project. Read `cargo info {krate}` first: is it the crate you mean? Then `cargo add {krate}`."
        );
    }
    let near: Vec<String> = near.iter().take(5).map(|(_, n)| format!("`{n}`")).collect();
    format!(
        "`{krate}` is not a dependency of this project. Did you mean {}?",
        near.join(" or ")
    )
}

/// How many letters to add, remove, change or swap to get from one name to the other.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (
        a.to_lowercase().chars().collect(),
        b.to_lowercase().chars().collect(),
    );
    let mut rows = vec![(0..=b.len()).collect::<Vec<usize>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let change = rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let mut best = change.min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

/// The standard library, if its source is installed.
fn standard(root: &Path) -> Result<Vec<Package>, String> {
    let ask = |argument: &str| {
        let out = Command::new("rustc")
            .args(["--print", argument])
            .current_dir(root)
            .output();
        out.ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let version = Command::new("rustc")
        .arg("--version")
        .current_dir(root)
        .output();
    let version = version.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let version = version.unwrap_or_default();
    let version = version.split(' ').nth(1).unwrap_or("stable").to_string();
    // The variable is what Nix and older editors use for the same folder.
    let library = std::env::var_os("RUST_SRC_PATH")
        .map(PathBuf::from)
        .or_else(|| Some(Path::new(&ask("sysroot")?).join("lib/rustlib/src/rust/library")));
    let library = library.filter(|l| l.join("std/src/lib.rs").is_file()).ok_or_else(|| {
        format!(
            "the source of the standard library is not installed. Run `rustup component add rust-src`, or read https://doc.rust-lang.org/{}/std/",
            version.split('-').next().unwrap_or("stable")
        )
    })?;
    let own = |name: &str| Package {
        name: name.into(),
        version: version.clone(),
        dir: library.join(name),
        root: library.join(name).join("src/lib.rs"),
        lib: name.into(),
        deps: STANDARD
            .iter()
            .enumerate()
            .map(|(i, n)| (n.to_string(), i))
            .collect(),
        ..Package::default()
    };
    Ok(STANDARD.iter().map(|name| own(name)).collect())
}

/// A method, a variant or a field, and what it belongs to.
struct Member {
    item: Item,
    /// The header of the `impl` or trait. Empty for variants and fields.
    owner: String,
    state: State,
}

impl Member {
    fn line(&self, path: &str) -> String {
        let place = match (self.owner.is_empty(), path) {
            (true, path) => path.to_string(),
            (false, "") => format!("in {}", self.owner),
            (false, path) => format!("in {}, {path}", self.owner),
        };
        line(&self.item, &place, &self.state)
    }
}

fn line(item: &Item, place: &str, state: &State) -> String {
    let mut out = format!(
        "{}:{}  {}",
        item.file,
        item.line,
        short(&item.text, MAX_TEXT)
    );
    if !place.is_empty() {
        out += &format!("   // {place}");
    }
    if item.deprecated {
        out += "   (DEPRECATED)";
    }
    if item.unstable {
        out += "   (UNSTABLE: only with a nightly compiler)";
    }
    if let State::Off(why) = state {
        out += &format!("   ({why})");
    }
    out
}

/// The members of a type or trait that pass the test. An alias has those of its type.
fn members(crates: &Crates, target: Target, wanted: &dyn Fn(&Item) -> bool) -> Vec<Member> {
    let real = crates.real(target, 0).into_iter();
    real.flat_map(|real| members_of(crates, real, target, wanted))
        .collect()
}

/// `asked`: the type itself, or the alias that the question was about.
fn members_of(
    crates: &Crates,
    target: Target,
    asked: Target,
    wanted: &dyn Fn(&Item) -> bool,
) -> Vec<Member> {
    let Target::Item(c, m, i) = target else {
        return Vec::new();
    };
    let krate = crates.get(c);
    let item = &krate.modules[m].items[i];
    if !matches!(
        item.kind,
        Kind::Struct | Kind::Enum | Kind::Union | Kind::Trait | Kind::Type
    ) {
        return Vec::new();
    }
    let mut found = Members {
        krate: &krate,
        wanted,
        list: Vec::new(),
    };
    let owner = if item.kind == Kind::Trait {
        item.text.as_str()
    } else {
        ""
    };
    for part in &item.inside {
        found.add(part, owner, &[]);
    }
    let impls = crates.impls(c);
    let blocks = impls.get(&target).into_iter().flatten();
    // `impl Table` and `impl DeTable` can be for the same type with other arguments.
    let blocks = blocks.filter(|(_, named)| [target, asked].contains(named) || asked == target);
    let mut blocks: Vec<&(usize, Item)> = blocks.map(|(i, _)| &krate.impls[*i]).collect();
    blocks.sort_by_key(|(_, block)| block.file != item.file); // the main ones first
    for (module, block) in blocks {
        found.add_block(*module, block);
    }
    found.done()
}

/// Collects the members of one type.
struct Members<'a> {
    krate: &'a Crate,
    wanted: &'a dyn Fn(&Item) -> bool,
    list: Vec<Member>,
}

impl Members<'_> {
    fn add(&mut self, part: &Item, owner: &str, above: &[cfg::Cfg]) {
        if !part.public || part.hidden || part.kind == Kind::Call || !(self.wanted)(part) {
            return;
        }
        let state = cfg::state(&[above, &part.cfg].concat(), &self.krate.known);
        if state != State::Gone {
            self.list.push(Member {
                item: part.clone(),
                owner: owner.into(),
                state,
            });
        }
    }

    /// The items of an `impl`, also those that a macro writes into it.
    fn add_block(&mut self, module: usize, block: &Item) {
        if !block.name.is_empty() {
            return; // of a trait
        }
        let krate = self.krate;
        let cfg = [krate.modules[module].cfg.as_slice(), &block.cfg].concat();
        for part in &block.inside {
            self.add(part, &block.text, &cfg);
            if part.kind == Kind::Call {
                let owner = format!("{} by the macro {}!", block.text, part.name);
                for made in krate.written_by(&part.name) {
                    self.add(made, &owner, &cfg);
                }
            }
        }
    }

    fn done(self) -> Vec<Member> {
        let mut out = self.list;
        // Another version of the same method, for a system that this is not.
        let on = out.iter().filter(|m| m.state == State::On);
        let on: BTreeSet<_> = on.map(|m| (m.item.name.clone(), m.owner.clone())).collect();
        out.retain(|m| {
            m.state == State::On || !on.contains(&(m.item.name.clone(), m.owner.clone()))
        });
        out
    }
}

/// `str::trim`: the types that are part of the language have no line of their own.
const PRIMITIVES: &[&str] = &[
    "str", "slice", "array", "char", "bool", "i8", "i16", "i32", "i64", "i128", "isize", "u8",
    "u16", "u32", "u64", "u128", "usize", "f16", "f32", "f64", "f128",
];

/// The methods of these types that the question is about, from all parts of the library.
fn of_primitives(crates: &Crates, all: &[Package], query: &Query) -> Vec<Member> {
    let mut out: Vec<Member> = Vec::new();
    let asked = |name: &str| query.above.last().map_or(true, |above| above == name);
    for primitive in PRIMITIVES.iter().filter(|name| asked(name)) {
        for index in 0..all.len() {
            let krate = crates.get(index);
            let mut found = Members {
                krate: &krate,
                wanted: &|item| item.name == query.name,
                list: Vec::new(),
            };
            let blocks = krate.impls.iter();
            let blocks = blocks.filter(|(_, b)| b.path.len() == 1 && b.path[0] == *primitive);
            for (module, block) in blocks {
                found.add_block(*module, block);
            }
            for new in found.done() {
                // One macro writes the methods of all numbers.
                let same = |old: &&mut Member| {
                    old.item.line == new.item.line && old.item.file == new.item.file
                };
                match out.iter_mut().find(same) {
                    Some(old) => old.owner += &format!(", {primitive}"),
                    None => out.push(new),
                }
            }
        }
    }
    out
}

/// The best public path of each target, then the others.
fn paths(public: Vec<Public>) -> BTreeMap<Target, Vec<Public>> {
    let mut out: BTreeMap<Target, Vec<Public>> = BTreeMap::new();
    for one in public {
        out.entry(one.target).or_default().push(one);
    }
    for list in out.values_mut() {
        list.sort_by_key(|p| {
            (
                p.off.is_some(),
                p.hidden,
                p.path.contains("::prelude::"),
                p.path.matches("::").count(),
                p.path.len(),
            )
        });
    }
    out
}

fn kind(crates: &Crates, target: Target) -> Kind {
    crates.with(target, |i| i.kind).unwrap_or(Kind::Mod)
}

/// The state of an item on one of its paths: both have to be possible.
fn state(crates: &Crates, path: &Public) -> State {
    match (crates.state(path.target), &path.off) {
        (State::On, Some(why)) => State::Off(why.clone()),
        (state, _) => state,
    }
}

fn answer(crates: &Crates, all: &[Package], index: usize, query: &Query) -> Vec<String> {
    find(crates, all, index, &paths(crates.public(index)), query)
}

fn find(
    crates: &Crates,
    all: &[Package],
    index: usize,
    known: &BTreeMap<Target, Vec<Public>>,
    query: &Query,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut open = Vec::new();

    // First what has exactly this name, then the methods with it.
    let mut exact: Vec<&Public> = Vec::new();
    for list in known.values() {
        let last = |p: &&Public| {
            let name = p.path.rsplit("::").next().unwrap_or("");
            // Some crates hide the line that exports their derive macros.
            let derive = || crates.with(p.target, |i| i.text.starts_with("#[")) == Some(true);
            (!p.hidden || derive())
                && query.fits(
                    p.path.rsplit_once("::").map_or("", |(above, _)| above),
                    name,
                )
        };
        exact.extend(list.iter().find(last));
    }
    // `prop::collection::vec`: a module that is offered in two places is listed in one.
    let inside = match (exact.is_empty(), query.owner()) {
        (true, Some(owner)) => {
            let all = known.values().flatten().filter(|p| !p.hidden);
            let modules = all.filter(|p| owner.fits_path(&p.path));
            let inside = modules.flat_map(|p| crates.inside(p));
            inside.filter(|p| query.fits_path(&p.path)).collect()
        }
        _ => Vec::new(),
    };
    exact.extend(&inside);
    exact.sort_by_key(|p| {
        (
            p.off.is_some(),
            p.path.matches("::").count(),
            p.path.clone(),
        )
    });
    for path in &exact {
        if kind(crates, path.target) == Kind::Use {
            open.push(*path);
        } else {
            out.extend(whole(crates, all, path, known));
        }
    }
    let named = |item: &Item| item.name == query.name;
    let methods = every_member(crates, known, &named, &|path| query.fits(path, &query.name));
    let seen = out.len();
    out.extend(methods.iter().map(|(path, member)| member.line(path)));
    if STANDARD.contains(&all[index].name.as_str()) {
        let more = of_primitives(crates, all, query);
        out.extend(more.iter().map(|member| member.line("")));
    }
    if out.len() > MAX_HITS.max(seen) {
        let more = out.len() - MAX_HITS.max(seen);
        out.truncate(MAX_HITS.max(seen));
        out.push(format!(
            "... {more} more; put the type in front, like `Type::{}`",
            query.name
        ));
    }

    if !open.is_empty() || out.is_empty() {
        let mut first = Vec::new();
        // A path into another crate that this project does not have needs no search.
        let own = |p: &&Public| crates.with(p.target, |i| crates.is_own(p.target, &i.path));
        if open.is_empty() || open.iter().any(|p| own(p) == Some(true)) {
            first = by_macro(crates, index, &query.name);
        }
        for path in &open {
            let place = format!("as {}", path.path);
            let state = state(crates, path);
            first.extend(crates.with(path.target, |i| line(i, &place, &state)));
        }
        first.append(&mut out);
        out = first;
    }
    let similar = similar(crates, known, query);
    let names: Vec<String> = similar.keys().cloned().collect();
    if !out.is_empty() {
        if !names.is_empty() {
            out.push(format!("similar names: {}", list(&names)));
        }
        return out;
    }

    if !query.above.is_empty() {
        out = on_the_type(crates, known, query);
        let above = query.above.join("::");
        if out.is_empty() {
            out.push(format!(
                "nothing has the exact path `{above}::{}`.",
                query.name
            ));
        }
        let name = Query {
            above: Vec::new(),
            name: query.name.clone(),
        };
        out.push(format!("Everywhere in this crate, `{}` is:", name.name));
        out.extend(find(crates, all, index, known, &name));
        return out;
    }
    out.push(format!(
        "no public item matches `{}` in this version.",
        query.name
    ));
    out.extend(private(crates, index, known, &query.name));
    out.extend(elsewhere(crates, all, index, query));
    // A part of a name is a fair question too: show the lines if they are few.
    if similar.len() <= MAX_SIMILAR {
        out.extend(similar.into_values().map(|line| format!("similar: {line}")));
    } else {
        out.push(format!("similar names: {}", list(&names)));
    }
    out
}

/// `TcpStream::read_exact`: the type is there, but the method comes from somewhere else.
fn on_the_type(
    crates: &Crates,
    known: &BTreeMap<Target, Vec<Public>>,
    query: &Query,
) -> Vec<String> {
    let mut out = Vec::new();
    let Some(owner) = query.owner() else {
        return out;
    };
    let is_type =
        |p: &&Public| !p.hidden && kind(crates, p.target) != Kind::Mod && owner.fits_path(&p.path);
    let types: Vec<&Public> = known
        .values()
        .filter_map(|l| l.iter().find(is_type))
        .collect();
    for path in types.iter().take(3) {
        let place = crates.with(path.target, |i| format!("{}:{}", i.file, i.line));
        let place = format!("`{}` ({})", path.path, place.unwrap_or_default());
        let writers = writers(crates, path.target);
        if writers.is_empty() {
            out.push(format!("{place} has no `{}` of its own.", query.name));
        } else {
            // It would be wrong to say that there is none.
            out.push(format!("The source of {place} shows no `{}`.", query.name));
            out.push(format!(
                "  A macro can add it: {}. `cargo check` tells you if it is there.",
                writers.join(", ")
            ));
        }
        let traits = traits(crates, path.target);
        if !traits.is_empty() {
            let traits = list(&traits);
            out.push(format!(
                "  A trait can have it. The type implements: {traits}"
            ));
        }
        out.extend(derefs(crates, path.target));
    }
    out
}

/// The macros that can add methods to a type which are not in the source.
fn writers(crates: &Crates, target: Target) -> Vec<String> {
    let mut out = BTreeSet::new();
    for real in crates.real(target, 0) {
        let Target::Item(c, m, i) = real else {
            continue;
        };
        let krate = crates.get(c);
        let item = &krate.modules[m].items[i];
        // A macro like `cfg_net!` only puts a condition on it.
        let by = item.written_by().filter(|by| !crates.is_gate(real, by));
        out.extend(by.map(|name| format!("{name}!")));
        for (name, condition) in &item.derives {
            out.extend(match cfg::state(condition, &krate.known) {
                State::On => Some(format!("derive({name})")),
                State::Off(why) => Some(format!("derive({name}) ({why})")),
                State::Gone => None,
            });
        }
        let blocks = crates.impls(c).get(&real).cloned().unwrap_or_default();
        let parts = blocks.iter().flat_map(|(i, _)| &krate.impls[*i].1.inside);
        for call in parts.filter(|part| part.kind == Kind::Call) {
            // The names that a macro of this crate always writes were found before.
            let made = krate.written_by(&call.name);
            if made.is_empty() || made.iter().any(|item| item.name.starts_with('$')) {
                out.insert(format!("{}!", call.name));
            }
        }
    }
    out.into_iter().collect()
}

/// The traits that a type has an `impl` for in its own crate.
fn traits(crates: &Crates, target: Target) -> Vec<String> {
    let Target::Item(c, ..) = target else {
        return Vec::new();
    };
    let krate = crates.get(c);
    let impls = crates.impls(c);
    let real = crates.real(target, 0).into_iter();
    let blocks = real.flat_map(|t| impls.get(&t).cloned().unwrap_or_default());
    let names = blocks.map(|(i, _)| krate.impls[i].1.name.clone());
    let names = names.filter(|name| !name.is_empty() && !name.starts_with('!'));
    names.collect::<BTreeSet<_>>().into_iter().collect()
}

fn list(names: &[String]) -> String {
    let more = names.len().saturating_sub(MAX_NAMES);
    let mut text = names[..names.len() - more].join(", ");
    if more > 0 {
        text += &format!(" and {more} more");
    }
    text
}

/// Methods, variants and fields of all public types, each with the path of its type.
fn every_member(
    crates: &Crates,
    known: &BTreeMap<Target, Vec<Public>>,
    wanted: &dyn Fn(&Item) -> bool,
    fits: &dyn Fn(&str) -> bool,
) -> Vec<(String, Member)> {
    let mut types: Vec<&Public> = Vec::new();
    for (target, list) in known {
        let is_type = matches!(target, Target::Item(..));
        types.extend(list.iter().find(|p| is_type && !p.hidden && fits(&p.path)));
    }
    types.sort_by_key(|p| (p.path.matches("::").count(), p.path.clone()));
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for path in types {
        for mut member in members(crates, path.target, wanted) {
            // An alias and its type have the same methods.
            if !seen.insert((
                member.item.file.clone(),
                member.item.line,
                member.item.name.clone(),
            )) {
                continue;
            }
            if let (State::On, Some(why)) = (&member.state, &path.off) {
                member.state = State::Off(why.clone());
            }
            out.push((path.path.clone(), member));
        }
    }
    out
}

/// An item with all that belongs to it.
fn whole(
    crates: &Crates,
    all: &[Package],
    path: &Public,
    known: &BTreeMap<Target, Vec<Public>>,
) -> Vec<String> {
    let mut out = Vec::new();
    let target = path.target;
    let best = known.get(&target).and_then(|list| list.first());
    let place = match best {
        Some(best) if best.path != path.path && !best.hidden => {
            format!("{}, also {}", path.path, best.path)
        }
        _ => path.path.clone(),
    };
    let state = state(crates, path);
    out.extend(crates.with(target, |i| line(i, &place, &state)));
    if let Target::Module(c, _) = target {
        if out.is_empty() {
            let package = &all[c];
            out.push(format!(
                "the whole crate {} {}   // {}",
                package.name, package.version, path.path
            ));
        }
        let names = known.values().flatten().filter(|p| !p.hidden);
        let start = format!("{}::", path.path);
        let mut inside: Vec<String> = names
            .filter_map(|p| Some((p.path.strip_prefix(&start)?, p.target)))
            .filter(|(name, _)| !name.contains("::"))
            .map(|(name, target)| match kind(crates, target) {
                Kind::Mod => format!("{name}::"),
                Kind::Macro => format!("{name}!"),
                Kind::Fn => format!("{name}()"),
                _ => name.to_string(),
            })
            .collect();
        inside.sort_unstable();
        inside.dedup();
        if !inside.is_empty() {
            out.push(format!("  contains: {}", list(&inside)));
        }
        return out;
    }
    let parts = members(crates, target, &|_| true);
    for (kind, title) in [(Kind::Variant, "variants"), (Kind::Field, "public fields")] {
        let parts = parts.iter().filter(|m| m.item.kind == kind);
        let texts: Vec<&str> = parts.map(|m| m.item.text.as_str()).collect();
        if !texts.is_empty() {
            out.push(format!("  {title}: {}", short(&texts.join(", "), 1200)));
        }
    }
    let methods: Vec<&Member> = parts
        .iter()
        .filter(|m| !matches!(m.item.kind, Kind::Variant | Kind::Field))
        .collect();
    out.extend(
        methods
            .iter()
            .take(MAX_HITS)
            .map(|m| format!("  {}", m.line(""))),
    );
    if methods.len() > MAX_HITS {
        let rest = methods[MAX_HITS..].iter().map(|m| m.item.name.clone());
        let rest: Vec<String> = rest.collect();
        out.push(format!("  and: {}", list(&rest)));
    }
    out.extend(derefs(crates, target));
    out
}

/// A type with `Deref` has the methods of another one as well.
fn derefs(crates: &Crates, target: Target) -> Option<String> {
    let Target::Item(c, ..) = target else {
        return None;
    };
    let krate = crates.get(c);
    let impls = crates.impls(c);
    let blocks = impls.get(&target)?.iter();
    let blocks = blocks.map(|(i, _)| &krate.impls[*i].1);
    let mut blocks = blocks.filter(|block| block.name == "Deref");
    let to = blocks.find_map(|b| b.inside.iter().find(|i| i.name == "Target"))?;
    let to = to.text.split_once('=')?.1.trim();
    Some(format!(
        "  derefs to `{to}`: the methods of that type work too"
    ))
}

/// Names that contain the word, for a second try, each with its line.
fn similar(
    crates: &Crates,
    known: &BTreeMap<Target, Vec<Public>>,
    query: &Query,
) -> BTreeMap<String, String> {
    let word = query.name.to_lowercase();
    let close = |name: &str| {
        let lower = name.to_lowercase();
        name != query.name && (lower.contains(&word) || distance(&lower, &word) <= word.len() / 4)
    };
    let mut out = BTreeMap::new();
    let paths = known.values().filter_map(|list| list.first());
    for path in paths.filter(|p| !p.hidden) {
        let name = path.path.rsplit("::").next().unwrap_or("");
        if close(name) {
            let state = state(crates, path);
            let text = crates.with(path.target, |i| line(i, &path.path, &state));
            out.insert(path.path.clone(), text.unwrap_or(path.path.clone()));
        }
    }
    let members = every_member(crates, known, &|item| close(&item.name), &|_| true);
    for (path, member) in members {
        let owner = path.rsplit("::").next().unwrap_or("");
        out.insert(format!("{owner}::{}", member.item.name), member.line(&path));
    }
    out
}

/// Items that a macro writes have no line of their own. The call and the pattern
/// together show the signature.
fn by_macro(crates: &Crates, index: usize, name: &str) -> Vec<String> {
    let krate = crates.get(index);
    let mut calls: Vec<(&Item, &str)> = Vec::new();
    let mut texts: Vec<(&Item, &str)> = Vec::new();
    // As an argument of its own, not as a part of a path or a call.
    let has = |text: &str| {
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == ':' || c == '.';
        text.split(|c| !is_word(c)).any(|word| word == name)
    };
    let all = || krate.modules.iter().flat_map(|m| &m.items);
    let written = |macro_name: &str| {
        let found = all().find(|i| i.kind == Kind::Macro && i.name == macro_name)?;
        let inner = found
            .inside
            .iter()
            .flat_map(|i| [i].into_iter().chain(&i.inside));
        Some(
            inner
                .filter(|i| i.name.starts_with('$') && i.public)
                .collect::<Vec<_>>(),
        )
    };
    let writes = |item: &Item| {
        let items = ["fn ", "struct ", "enum ", "mod ", "use ", "impl "];
        // One without a name such as `$name` in its text does not write this item.
        !items.iter().any(|word| item.text.contains(word))
            && written(&item.name).map_or(true, |list| !list.is_empty())
    };
    let own = all().map(|i| (i, ""));
    let blocks = krate.impls.iter().map(|(_, block)| block);
    let blocks = blocks.flat_map(|b| b.inside.iter().map(move |i| (i, b.text.as_str())));
    for (item, owner) in own.chain(blocks) {
        // `builder_methods! { fn with_padding(padding: Padding); }`
        let given = item
            .written_by()
            .filter(|by| !krate.known.gates.contains_key(*by));
        if let (true, false, Some(by)) = (item.name == name, item.public, given) {
            texts.push((item, by));
        }
        match item.kind {
            Kind::Call if has(&item.text) && writes(item) => calls.push((item, owner)),
            Kind::Macro => {
                let inner = item.inside.iter().flat_map(|i| i.inside.iter().chain([i]));
                let inner = inner.filter(|i| i.name == name && i.public);
                texts.extend(inner.map(|i| (i, item.name.as_str())));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (item, owner) in calls.iter().take(8) {
        let place = if owner.is_empty() {
            String::new()
        } else {
            format!(" in {owner}")
        };
        let text = around(&item.text, name);
        out.push(format!(
            "{}:{}  {text}   // a macro writes this item{place}",
            item.file, item.line
        ));
        for i in written(&item.name).into_iter().flatten().take(4) {
            let text = short(&i.text, MAX_TEXT);
            out.push(format!("  {}:{}  {text}", i.file, i.line));
        }
    }
    let texts = texts.iter().take(8);
    out.extend(
        texts.map(|(item, name)| line(item, &format!("written by the macro {name}!"), &State::On)),
    );
    out
}

/// The part of a long macro call that has the name in it.
fn around(text: &str, name: &str) -> String {
    let at = text.find(name).unwrap_or(0);
    let start = text.find(['(', '{', '[']).map_or(0, |i| i + 1);
    let from = text[..at]
        .char_indices()
        .rev()
        .nth(60)
        .map_or(0, |(i, _)| i);
    if from <= start {
        return short(text, 160);
    }
    format!("{} ... {}", &text[..start], short(&text[from..], 160))
}

/// Something with this name that other crates cannot use.
fn private(
    crates: &Crates,
    index: usize,
    known: &BTreeMap<Target, Vec<Public>>,
    name: &str,
) -> Option<String> {
    let krate = crates.get(index);
    let modules = krate.modules.iter().enumerate();
    let mut items = modules.flat_map(|(m, module)| {
        let items = module.items.iter().enumerate();
        items.map(move |(i, item)| (Target::Item(index, m, i), item))
    });
    let open = |target: &Target| {
        known
            .get(target)
            .is_some_and(|l| l.iter().any(|p| !p.hidden))
    };
    let (_, item) = items.find(|(target, item)| {
        item.name == name && !matches!(item.kind, Kind::Use | Kind::Call) && !open(target)
    })?;
    Some(format!(
        "{}:{} has a `{name}`, but it is not public or hidden from the docs. Do not use it.",
        item.file, item.line
    ))
}

/// Is it in another crate that the project uses?
fn elsewhere(crates: &Crates, all: &[Package], index: usize, query: &Query) -> Vec<String> {
    let members = all.iter().filter(|p| p.is_member);
    let direct: BTreeSet<usize> = members
        .flat_map(|p| p.deps.iter().map(|(_, i)| *i))
        .collect();
    let mut out = Vec::new();
    for other in direct.into_iter().filter(|i| *i != index) {
        let known = paths(crates.public(other));
        for list in known.values() {
            let best = list.iter().find(|p| !p.hidden && query.fits_path(&p.path));
            let Some(best) = best else { continue };
            let item = crates.with(best.target, |i| (i.kind, short(&i.text, MAX_TEXT)));
            if let Some((_, text)) = item.filter(|(kind, _)| *kind != Kind::Use) {
                out.push(format!(
                    "but {} {} has {}:  {text}",
                    all[other].name, all[other].version, best.path
                ));
            }
        }
    }
    out.truncate(6);
    out
}

/// What a crate offers at the top.
fn overview(crates: &Crates, index: usize) -> Vec<String> {
    let known = paths(crates.public(index));
    let mut modules = Vec::new();
    let mut lines = Vec::new();
    let top = known
        .values()
        .flatten()
        .filter(|p| !p.hidden && p.path.matches("::").count() == 1);
    for path in top {
        match kind(crates, path.target) {
            Kind::Mod => modules.push(path.path.clone()),
            _ => lines
                .extend(crates.with(path.target, |i| line(i, &path.path, &state(crates, path)))),
        }
    }
    let mut out = Vec::new();
    if !modules.is_empty() {
        modules.sort_unstable();
        out.push(format!("modules: {}", list(&modules)));
    }
    let more = lines.len().saturating_sub(MAX_HITS);
    lines.truncate(MAX_HITS);
    out.extend(lines);
    if more > 0 {
        out.push(format!("... {more} more; ask for a name or a module"));
    }
    out
}
