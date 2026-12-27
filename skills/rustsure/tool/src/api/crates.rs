//! Follows the modules and the `pub use` lines of a crate, also into other crates,
//! to find under which path an item can really be used.

use super::cfg::{self, Cfg, Known, State};
use super::items::{self, Item, Kind};
use super::Package;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub struct Module {
    parent: usize,
    name: String,
    public: bool,
    hidden: bool,
    pub cfg: Vec<Cfg>,
    pub items: Vec<Item>,
    /// The positions of the items with a name. A star stands for `use a::*`.
    names: HashMap<String, Vec<usize>>,
    /// Can the module be used, and each of its items?
    state: State,
    states: Vec<State>,
    children: Vec<usize>,
    /// Where the files of its child modules are, and where its own file is.
    children_dir: PathBuf,
    own_dir: PathBuf,
}

pub struct Crate {
    pub modules: Vec<Module>,
    /// Each `impl` with the module it stands in.
    pub impls: Vec<(usize, Item)>,
    pub known: Known,
    /// Modules for other systems. A crate like `libc` has hundreds of them.
    pub not_read: Vec<String>,
    /// For each macro, where it is defined.
    macros: BTreeMap<String, (usize, usize)>,
    prefix: String,
}

impl Crate {
    /// `prefix` goes in front of the file names.
    fn load(package: &Package, prefix: &str) -> Crate {
        let own_dir = package.root.parent().unwrap_or(Path::new("."));
        let root = Module {
            parent: 0,
            name: package.lib.clone(),
            public: true,
            hidden: false,
            cfg: Vec::new(),
            items: Vec::new(),
            names: HashMap::new(),
            state: State::On,
            states: Vec::new(),
            children: Vec::new(),
            children_dir: own_dir.into(),
            own_dir: own_dir.into(),
        };
        let mut new = Crate {
            modules: vec![root],
            impls: Vec::new(),
            known: Known {
                features: package.features.clone(),
                gates: BTreeMap::new(),
            },
            not_read: Vec::new(),
            macros: BTreeMap::new(),
            prefix: prefix.into(),
        };
        new.read(0, &package.root, &package.dir);
        new.write_out(&package.dir);
        new.export_macros();
        for module in &mut new.modules {
            module.state = cfg::state(&module.cfg, &new.known);
            let states = module.items.iter().map(|item| match item.cfg.is_empty() {
                true => module.state.clone(),
                false => cfg::state(&[module.cfg.as_slice(), &item.cfg].concat(), &new.known),
            });
            module.states = states.collect();
            for (i, item) in module.items.iter().enumerate() {
                if !matches!(item.kind, Kind::Call | Kind::Mod) {
                    module.names.entry(item.name.clone()).or_default().push(i);
                }
            }
        }
        new
    }

    fn read(&mut self, module: usize, file: &Path, dir: &Path) {
        let Ok(bytes) = std::fs::read(file) else {
            return;
        };
        let shown = file.strip_prefix(dir).unwrap_or(file).display();
        let shown = format!("{}{shown}", self.prefix);
        let source = String::from_utf8_lossy(&bytes);
        self.add(module, items::read(&source, &shown.replace('\\', "/")), dir);
    }

    fn add(&mut self, module: usize, list: Vec<Item>, dir: &Path) {
        for mut item in list {
            match item.kind {
                Kind::Mod => self.add_module(module, item, dir),
                Kind::Impl => self.impls.push((module, item)),
                _ => {
                    if item.kind == Kind::Macro {
                        if let Some(gate) = item.gate.take() {
                            self.known.gates.insert(item.name.clone(), gate);
                        }
                        let place = (module, self.modules[module].items.len());
                        self.macros.insert(item.name.clone(), place);
                    }
                    self.modules[module].items.push(item);
                }
            }
        }
    }

    fn add_module(&mut self, parent: usize, mut item: Item, dir: &Path) {
        let above = &self.modules[parent];
        let children_dir = above.children_dir.join(&item.name);
        let mut new = Module {
            parent,
            name: item.name.clone(),
            public: item.public,
            hidden: item.hidden,
            cfg: [above.cfg.clone(), item.cfg.clone()].concat(),
            items: Vec::new(),
            names: HashMap::new(),
            state: State::On,
            states: Vec::new(),
            children: Vec::new(),
            own_dir: above.own_dir.clone(),
            children_dir,
        };
        if cfg::state(&new.cfg, &self.known) == State::Gone {
            return;
        }
        if cfg::for_another_system(&new.cfg, &self.known) {
            self.not_read.push(new.name);
            return;
        }
        let mut file = None;
        if item.elsewhere {
            let named = item.files.iter().map(|f| above.own_dir.join(f));
            let usual = [
                above.children_dir.join(format!("{}.rs", item.name)),
                new.children_dir.join("mod.rs"),
            ];
            file = named.chain(usual).find(|f| f.is_file());
            if let Some(file) = &file {
                new.own_dir = file.parent().unwrap_or(dir).into();
                if !item.files.is_empty() {
                    new.children_dir = new.own_dir.clone();
                }
            }
        }
        let me = self.modules.len();
        self.modules.push(new);
        self.modules[parent].children.push(me);
        let inside = std::mem::take(&mut item.inside);
        // The line that declares it is an item too, so that it can be shown.
        self.modules[me].items.push(item);
        match file {
            Some(file) => self.read(me, &file, dir),
            None => self.add(me, inside, dir),
        }
    }

    /// Some crates put everything into one macro and call it, like serde with
    /// `crate_root!()`. Without arguments the result is simply the body.
    fn write_out(&mut self, dir: &Path) {
        for _ in 0..3 {
            let mut calls = Vec::new();
            for (m, module) in self.modules.iter_mut().enumerate() {
                for item in &mut module.items {
                    if item.kind == Kind::Call && std::mem::take(&mut item.plain) {
                        calls.push((m, item.name.clone()));
                    }
                }
            }
            for (module, name) in calls {
                let found = self
                    .macros
                    .get(&name)
                    .map(|(m, i)| &self.modules[*m].items[*i]);
                if let Some(body) = found.filter(|i| i.plain).map(|i| i.inside.clone()) {
                    self.add(module, body, dir);
                }
            }
        }
    }

    /// `doc! { macro_rules! select { .. } }`: the outer macro makes the inner one public.
    fn export_macros(&mut self) {
        let all = self.modules.iter().flat_map(|m| &m.items);
        let exporting = all.filter(|i| i.kind == Kind::Macro && i.exports);
        let exporting: Vec<Cfg> = exporting.map(|i| Cfg::Macro(i.name.clone())).collect();
        for item in self.modules.iter_mut().flat_map(|m| &mut m.items) {
            let inside = item.cfg.iter().any(|c| exporting.contains(c));
            item.public |= item.kind == Kind::Macro && inside;
        }
    }

    /// What a macro of this crate writes where it is called.
    pub fn written_by(&self, name: &str) -> &[Item] {
        let place = self.macros.get(name);
        place.map_or(&[], |(m, i)| &self.modules[*m].items[*i].inside)
    }

    /// The state of something that is not in the list of a module: an `impl`, a variant.
    fn state(&self, module: usize, item: &Item) -> State {
        let all = [self.modules[module].cfg.as_slice(), &item.cfg].concat();
        cfg::state(&all, &self.known)
    }
}

/// Something that a name can stand for. The numbers are positions in the lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Target {
    /// Crate and module.
    Module(usize, usize),
    /// Crate, module and item. A `use` that leads nowhere stands for itself.
    Item(usize, usize, usize),
    /// A variant of an enum.
    Part(usize, usize, usize, usize),
}

/// One public path of a target.
#[derive(Debug, Clone)]
pub struct Public {
    pub path: String,
    pub target: Target,
    /// Why it cannot be used in this project, if so.
    pub off: Option<String>,
    pub hidden: bool,
}

pub struct Crates<'a> {
    packages: &'a [Package],
    /// The crate that the question is about.
    home: usize,
    loaded: RefCell<HashMap<usize, Rc<Crate>>>,
    methods: RefCell<HashMap<usize, Rc<Impls>>>,
}

/// For each type the positions of its `impl` blocks, and the name that the block uses:
/// the type itself or an alias of it.
pub type Impls = HashMap<Target, Vec<(usize, Target)>>;

/// Names that were looked up on the way, with what they are. Two modules can import
/// all of each other: a name that is still being looked up counts as not found.
type Offers = HashMap<(usize, usize), Rc<Vec<Public>>>;
type Busy = HashMap<(usize, usize, String), Vec<Target>>;

impl<'a> Crates<'a> {
    pub fn new(packages: &'a [Package], home: usize) -> Crates<'a> {
        Crates {
            packages,
            home,
            loaded: RefCell::default(),
            methods: RefCell::default(),
        }
    }

    pub fn get(&self, index: usize) -> Rc<Crate> {
        if let Some(found) = self.loaded.borrow().get(&index) {
            return found.clone();
        }
        let package = &self.packages[index];
        let folder = package
            .dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let prefix = if index == self.home {
            String::new()
        } else {
            format!("{folder}/")
        };
        let new = Rc::new(Crate::load(package, &prefix));
        self.loaded.borrow_mut().insert(index, new.clone());
        new
    }

    /// Hands the item behind a target to a function. For a module, its own line.
    pub fn with<T>(&self, target: Target, look: impl FnOnce(&Item) -> T) -> Option<T> {
        let (c, m, i) = match target {
            Target::Module(c, m) => (c, m, 0),
            Target::Item(c, m, i) | Target::Part(c, m, i, _) => (c, m, i),
        };
        let krate = self.get(c);
        let item = krate.modules[m].items.get(i)?;
        match target {
            Target::Part(.., part) => item.inside.get(part).map(look),
            Target::Module(_, 0) => None, // the crate itself has no such line
            _ => Some(look(item)),
        }
    }

    pub fn state(&self, target: Target) -> State {
        let (c, m) = match target {
            Target::Module(c, m) | Target::Item(c, m, _) | Target::Part(c, m, ..) => (c, m),
        };
        let krate = self.get(c);
        match target {
            Target::Module(..) => krate.modules[m].state.clone(),
            Target::Item(.., i) => krate.modules[m].states[i].clone(),
            Target::Part(..) => self
                .with(target, |item| krate.state(m, item))
                .unwrap_or(State::On),
        }
    }

    fn is_public(&self, target: Target) -> bool {
        match target {
            Target::Module(c, m) => self.get(c).modules[m].public,
            _ => self.with(target, |i| i.public).unwrap_or(false),
        }
    }

    /// Does the path of this `use` stay inside of its crate?
    pub fn is_own(&self, target: Target, path: &[String]) -> bool {
        let Target::Item(c, m, _) = target else {
            return false;
        };
        let first = path.first().map_or("", String::as_str);
        let krate = self.get(c);
        let mut children = krate.modules[m].children.iter();
        matches!(first, "crate" | "self" | "super")
            || children.any(|child| krate.modules[*child].name == first)
    }

    fn external(&self, c: usize, name: &str) -> Vec<Target> {
        let deps = &self.packages[c].deps;
        let found = deps.iter().find(|(n, _)| n == name);
        found
            .map(|(_, p)| Target::Module(*p, 0))
            .into_iter()
            .collect()
    }

    /// What a path means in a module. One name can be a type and a macro at once.
    pub fn resolve(&self, c: usize, m: usize, path: &[String]) -> Vec<Target> {
        self.follow(c, m, path, &mut Busy::new())
    }

    fn follow(&self, c: usize, m: usize, path: &[String], busy: &mut Busy) -> Vec<Target> {
        let Some((first, mut rest)) = path.split_first() else {
            return vec![Target::Module(c, m)];
        };
        let mut found = match first.as_str() {
            "crate" => vec![Target::Module(c, 0)],
            "self" => vec![Target::Module(c, m)],
            "super" => vec![Target::Module(c, self.get(c).modules[m].parent)],
            "" => {
                let name = rest.first().map_or("", String::as_str);
                rest = rest.get(1..).unwrap_or(&[]);
                self.external(c, name)
            }
            name => {
                let mut found = self.lookup(c, m, name, c, busy);
                if found.is_empty() {
                    found = self.external(c, name);
                }
                if found.is_empty() && m != 0 {
                    found = self.lookup(c, 0, name, c, busy); // the 2015 edition
                }
                found
            }
        };
        for name in rest {
            let members = found.iter().map(|t| self.member(*t, name, c, busy));
            found = members.flatten().collect();
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    fn member(&self, target: Target, name: &str, from: usize, busy: &mut Busy) -> Vec<Target> {
        match target {
            Target::Module(c, m) if name == "super" => {
                vec![Target::Module(c, self.get(c).modules[m].parent)]
            }
            Target::Module(c, m) => self.lookup(c, m, name, from, busy),
            Target::Item(c, m, i) => {
                let variants = self.variants(c, m, i);
                let named = variants.into_iter().filter(|(n, _)| n == name);
                named.map(|(_, t)| t).collect()
            }
            Target::Part(..) => Vec::new(),
        }
    }

    fn variants(&self, c: usize, m: usize, i: usize) -> Vec<(String, Target)> {
        let krate = self.get(c);
        let item = &krate.modules[m].items[i];
        let parts = item.inside.iter().enumerate();
        let variants = parts.filter(|(_, p)| p.kind == Kind::Variant);
        variants
            .map(|(p, part)| (part.name.clone(), Target::Part(c, m, i, p)))
            .collect()
    }

    /// Finds a name in a module, for code in the crate `from`.
    fn lookup(&self, c: usize, m: usize, name: &str, from: usize, busy: &mut Busy) -> Vec<Target> {
        let key = (c, m, name.to_string());
        if let Some(found) = busy.get(&key) {
            return found.clone();
        }
        busy.insert(key.clone(), Vec::new());
        let krate = self.get(c);
        let module = &krate.modules[m];
        let mut found = Vec::new();
        for child in &module.children {
            let module = &krate.modules[*child];
            if module.name == name && (module.public || c == from) {
                found.push(Target::Module(c, *child));
            }
        }
        // `mod spawn; pub use spawn::spawn;`: the path starts with the module.
        busy.insert(key.clone(), found.clone());
        let usable = |name: &str| {
            let all = module.names.get(name).into_iter().flatten();
            let all = all.filter(|i| module.states[**i] != State::Gone);
            all.map(|i| (*i, &module.items[*i]))
                .filter(|(_, item)| item.public || c == from)
        };
        for (i, item) in usable(name) {
            match item.kind {
                Kind::Use => {
                    let targets = self.follow(c, m, &item.path, busy);
                    if targets.is_empty() {
                        found.push(Target::Item(c, m, i));
                    }
                    found.extend(targets);
                }
                Kind::ExternCrate => found.extend(self.external(c, &item.path[0])),
                _ => found.push(Target::Item(c, m, i)),
            }
        }
        if m == 0 {
            found.extend(self.exported_macro(c, name));
        }
        if found.is_empty() {
            for (_, star) in usable("*") {
                for target in self.follow(c, m, &star.path, busy) {
                    found.extend(self.member(target, name, c, busy));
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        busy.insert(key, found.clone());
        found
    }

    /// A macro with `#[macro_export]` is at the top of its crate, wherever it stands.
    fn exported_macro(&self, c: usize, name: &str) -> Option<Target> {
        let krate = self.get(c);
        let (m, i) = *krate.macros.get(name)?;
        krate.modules[m].items[i]
            .public
            .then_some(Target::Item(c, m, i))
    }

    /// Every public path of a crate, the short ones first.
    pub fn public(&self, c: usize) -> Vec<Public> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut offers = HashMap::new();
        let mut queue = VecDeque::from([Public {
            path: self.packages[c].lib.clone(),
            target: Target::Module(c, 0),
            off: None,
            hidden: false,
        }]);
        while let Some(at) = queue.pop_front() {
            let Target::Module(c, m) = at.target else {
                continue;
            };
            if !seen.insert((c, m)) {
                continue;
            }
            for one in self.exports(c, m, &mut offers).iter() {
                let one = Public {
                    path: format!("{}::{}", at.path, one.path),
                    target: one.target,
                    off: one.off.clone().or_else(|| at.off.clone()),
                    hidden: one.hidden || at.hidden,
                };
                if matches!(one.target, Target::Module(..)) {
                    queue.push_back(one.clone());
                }
                out.push(one);
            }
        }
        out
    }

    /// What a module offers, with the path that was used for the module.
    pub fn inside(&self, module: &Public) -> Vec<Public> {
        let Target::Module(c, m) = module.target else {
            return Vec::new();
        };
        let list = self.exports(c, m, &mut Offers::new());
        let list = list.iter().map(|one| Public {
            path: format!("{}::{}", module.path, one.path),
            off: one.off.clone().or_else(|| module.off.clone()),
            ..one.clone()
        });
        list.collect()
    }

    /// Does this macro only put a condition on the items in it?
    pub fn is_gate(&self, target: Target, name: &str) -> bool {
        match target {
            Target::Item(c, ..) => self.get(c).known.gates.contains_key(name),
            _ => false,
        }
    }

    /// The names that a module offers to others. `known` has the modules that were
    /// asked before; one that is still being asked offers nothing yet.
    fn exports(&self, c: usize, m: usize, known: &mut Offers) -> Rc<Vec<Public>> {
        if let Some(found) = known.get(&(c, m)) {
            return found.clone();
        }
        known.insert((c, m), Rc::default());
        let krate = self.get(c);
        let module = &krate.modules[m];
        let mut named = Vec::new();
        let mut from_stars = Vec::new();
        for (i, item) in module.items.iter().enumerate() {
            let own_line = item.kind == Kind::Mod;
            if !item.public || own_line || item.name == "_" || item.kind == Kind::Call {
                continue;
            }
            let off = match &module.states[i] {
                State::Gone => continue,
                State::Off(why) => Some(why.clone()),
                State::On => None,
            };
            let public = |name: &str, target| Public {
                path: name.into(),
                target,
                off: off.clone(),
                hidden: item.hidden,
            };
            match item.kind {
                Kind::Use | Kind::ExternCrate if item.name == "*" => {
                    for target in self.resolve(c, m, &item.path) {
                        match target {
                            Target::Module(c, m) => {
                                let list = self.exports(c, m, known);
                                from_stars.extend(list.iter().map(|one| Public {
                                    path: one.path.clone(),
                                    target: one.target,
                                    off: one.off.clone().or_else(|| off.clone()),
                                    hidden: one.hidden || item.hidden,
                                }));
                            }
                            Target::Item(c, m, i) => {
                                let variants = self.variants(c, m, i);
                                from_stars.extend(variants.iter().map(|(n, t)| public(n, *t)));
                            }
                            Target::Part(..) => {}
                        }
                    }
                }
                Kind::Use | Kind::ExternCrate => {
                    let mut targets = if item.kind == Kind::Use {
                        self.resolve(c, m, &item.path)
                    } else {
                        self.external(c, &item.path[0])
                    };
                    // `pub use` takes only what is public from things with one name.
                    targets.retain(|t| self.is_public(*t));
                    if targets.is_empty() {
                        targets.push(Target::Item(c, m, i));
                    }
                    named.extend(targets.into_iter().map(|t| public(&item.name, t)));
                }
                // An exported macro is at the top, see below.
                Kind::Macro
                    if !item.text.starts_with("pub ")
                        && !item.text.starts_with('#')
                        && krate.macros.contains_key(&item.name) => {}
                _ => named.push(public(&item.name, Target::Item(c, m, i))),
            }
        }
        for child in &module.children {
            let new = &krate.modules[*child];
            let off = match &new.state {
                State::Off(why) => Some(why.clone()),
                _ => None,
            };
            if new.public {
                named.push(Public {
                    path: new.name.clone(),
                    target: Target::Module(c, *child),
                    off,
                    hidden: new.hidden,
                });
            }
        }
        if m == 0 {
            for name in krate.macros.keys() {
                let Some(target) = self.exported_macro(c, name) else {
                    continue;
                };
                named.push(Public {
                    path: name.clone(),
                    target,
                    off: None,
                    hidden: self.with(target, |i| i.hidden).unwrap_or(false),
                });
            }
        }
        // A name of its own hides one that comes with a star.
        let is_macro = |p: &Public| self.with(p.target, |i| i.kind) == Some(Kind::Macro);
        let own: BTreeSet<_> = named
            .iter()
            .map(|n| (n.path.clone(), is_macro(n)))
            .collect();
        from_stars.retain(|n| !own.contains(&(n.path.clone(), is_macro(n))));
        named.extend(from_stars);
        let mut seen = HashSet::new();
        named.retain(|n| seen.insert((n.path.clone(), n.target)));
        let named = Rc::new(named);
        known.insert((c, m), named.clone());
        named
    }

    /// The type behind an alias: `impl Table` can stand for `impl Map<String, Value>`.
    pub fn real(&self, target: Target, depth: usize) -> Vec<Target> {
        let alias = |item: &Item| (item.kind == Kind::Type).then(|| item.path.clone());
        let (Target::Item(c, m, _), Some(Some(path))) = (target, self.with(target, alias)) else {
            return vec![target];
        };
        let found = self.resolve(c, m, &path);
        if found.is_empty() || depth > 5 {
            return vec![target]; // an alias for something of the standard library
        }
        found
            .into_iter()
            .flat_map(|t| self.real(t, depth + 1))
            .collect()
    }

    /// The `impl` blocks of a crate, sorted by the type they are for.
    pub fn impls(&self, c: usize) -> Rc<Impls> {
        if let Some(found) = self.methods.borrow().get(&c) {
            return found.clone();
        }
        let krate = self.get(c);
        let mut out = Impls::new();
        for (i, (m, item)) in krate.impls.iter().enumerate() {
            if item.path.is_empty() || krate.state(*m, item) == State::Gone {
                continue;
            }
            for named in self.resolve(c, *m, &item.path) {
                for target in self.real(named, 0) {
                    out.entry(target).or_default().push((i, named));
                }
            }
        }
        let out = Rc::new(out);
        self.methods.borrow_mut().insert(c, out.clone());
        out
    }
}
