//! Conditions such as `#[cfg(feature = "rt")]`, and whether they hold in a project.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub enum Cfg {
    Feature(String),
    /// `unix`, `target_os = "linux"`, `tokio_unstable` and so on.
    Flag(String),
    All(Vec<Cfg>),
    Any(Vec<Cfg>),
    Not(Box<Cfg>),
    /// The items stand in `cfg_rt! { ... }`; the condition is in that macro.
    Macro(String),
}

/// What is known about the crate that a condition stands in.
#[derive(Debug, Default)]
pub struct Known {
    pub features: BTreeSet<String>,
    /// The condition that a macro like `cfg_rt!` puts on its items.
    pub gates: BTreeMap<String, Cfg>,
}

/// Set only while the crate itself is tested or documented.
const NEVER: &[&str] = &[
    "test",
    "doctest",
    "doc",
    "docsrs",
    "miri",
    "loom",
    "fuzzing",
    "kani",
    "bootstrap",
];

impl Cfg {
    pub fn not(self) -> Cfg {
        Cfg::Not(Box::new(self))
    }

    /// None: it depends on something this tool does not know.
    fn holds(&self, known: &Known, all_features: bool, this_system: bool) -> Option<bool> {
        let holds = |c: &Cfg| c.holds(known, all_features, this_system);
        match self {
            // Features like `__private` are not for users.
            Cfg::Feature(name) => {
                Some(known.features.contains(name) || all_features && !name.starts_with('_'))
            }
            Cfg::Flag(flag) if NEVER.contains(&flag.as_str()) => Some(false),
            // In a macro like hyper's `cfg_feature!` the call says it, see `call`.
            Cfg::Flag(flag) if flag.starts_with('$') => Some(true),
            Cfg::Flag(flag) if this_system => system(flag),
            Cfg::Flag(_) => None,
            Cfg::Not(inner) => match holds(inner) {
                // `not(tokio_unstable)`: nobody sets such a flag without knowing it.
                None if this_system => Some(true),
                known => known.map(|yes| !yes),
            },
            Cfg::Macro(name) => known.gates.get(name).map_or(Some(true), holds),
            Cfg::All(list) => every(list.iter().map(holds)),
            Cfg::Any(list) => every(list.iter().map(|c| holds(c).map(|yes| !yes))).map(|no| !no),
        }
    }

    /// The features that are switched off and would help, as "`a` and `b`".
    fn missing(&self, known: &Known) -> String {
        let join = |list: &[Cfg], word: &str| {
            let names = list.iter().map(|c| c.missing(known));
            let names: BTreeSet<String> = names.filter(|n| !n.is_empty()).collect();
            let alone = names.len() < 2;
            let names = names
                .into_iter()
                .map(|name| match name.contains(" or ") && !alone {
                    true => format!("({name})"),
                    false => name,
                });
            names.collect::<Vec<_>>().join(word)
        };
        match self {
            _ if self.holds(known, false, true) == Some(true) => String::new(),
            Cfg::Feature(name) => format!("`{name}`"),
            Cfg::Macro(name) => known
                .gates
                .get(name)
                .map_or(String::new(), |g| g.missing(known)),
            Cfg::All(list) => join(list, " and "),
            Cfg::Any(list) => join(list, " or "),
            Cfg::Flag(_) | Cfg::Not(_) => String::new(),
        }
    }

    fn text(&self, known: &Known) -> String {
        let list = |list: &[Cfg]| {
            let texts: Vec<String> = list.iter().map(|c| c.text(known)).collect();
            texts.join(", ")
        };
        match self {
            Cfg::Feature(name) => format!("feature = \"{name}\""),
            Cfg::Flag(flag) => flag.clone(),
            Cfg::All(one) if one.len() == 1 => list(one),
            Cfg::All(all) => format!("all({})", list(all)),
            Cfg::Any(any) => format!("any({})", list(any)),
            Cfg::Not(inner) => format!("not({})", inner.text(known)),
            Cfg::Macro(name) => known
                .gates
                .get(name)
                .map_or(String::new(), |g| g.text(known)),
        }
    }
}

/// Can this item be used in the project?
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    On,
    /// Not without the change that the text names.
    Off(String),
    /// Never: test code, or the other half of an `#[cfg(not(..))]` pair.
    Gone,
}

pub fn state(list: &[Cfg], known: &Known) -> State {
    let all = Cfg::All(list.to_vec());
    if list.is_empty() || all.holds(known, false, true) == Some(true) {
        return State::On;
    }
    if all.holds(known, true, false) == Some(false) {
        return State::Gone;
    }
    if all.holds(known, true, true) == Some(true) {
        let missing = all.missing(known);
        return State::Off(format!("needs the feature {missing}, off in this project"));
    }
    let open = list
        .iter()
        .filter(|c| c.holds(known, true, true) != Some(true));
    let texts: Vec<String> = open.map(|c| c.text(known)).collect();
    State::Off(format!("only with cfg({})", texts.join(", ")))
}

/// Is it out of reach on this system, because of something like `target_os`? For a
/// plain `unix` or `windows` the answer is no: these are worth a note.
pub fn for_another_system(list: &[Cfg], known: &Known) -> bool {
    fn names_target(c: &Cfg) -> bool {
        match c {
            Cfg::Flag(flag) => flag.starts_with("target_") && !flag.starts_with("target_family"),
            Cfg::Not(inner) => names_target(inner),
            Cfg::All(list) | Cfg::Any(list) => list.iter().any(names_target),
            _ => false,
        }
    }
    let all = Cfg::All(list.to_vec());
    names_target(&all) && all.holds(known, true, true) == Some(false)
}

/// Do all of them hold? One "no" decides, also next to a "perhaps".
fn every(list: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut all = Some(true);
    for one in list {
        match one {
            Some(false) => return Some(false),
            None => all = None,
            Some(true) => {}
        }
    }
    all
}

/// Flags of the operating system, for the computer this runs on.
fn system(flag: &str) -> Option<bool> {
    let (key, value) = flag.split_once('=').unwrap_or((flag, ""));
    let value = value.trim().trim_matches('"');
    let family = std::env::consts::FAMILY;
    match key.trim() {
        "unix" | "windows" => Some(family == flag),
        "target_family" => Some(family == value),
        "target_os" => Some(std::env::consts::OS == value),
        "target_arch" => Some(std::env::consts::ARCH == value),
        "target_env" if cfg!(target_env = "msvc") => Some(value == "msvc"),
        "target_env" if cfg!(target_env = "gnu") => Some(value == "gnu"),
        "target_env" if cfg!(target_env = "musl") => Some(value == "musl"),
        "target_pointer_width" => Some(value == usize::BITS.to_string()),
        "target_has_atomic" => Some(true),
        "debug_assertions" => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feature(name: &str) -> Cfg {
        Cfg::Feature(name.into())
    }

    fn known(features: &[&str]) -> Known {
        let gate = ("cfg_rt".to_string(), feature("rt"));
        Known {
            features: features.iter().map(|f| f.to_string()).collect(),
            gates: BTreeMap::from([gate]),
        }
    }

    #[test]
    fn says_which_feature_is_missing() {
        let rt = [Cfg::Macro("cfg_rt".into())];
        assert_eq!(state(&rt, &known(&["rt"])), State::On);
        let off = State::Off("needs the feature `rt`, off in this project".into());
        assert_eq!(state(&rt, &known(&[])), off);
    }

    #[test]
    fn hides_what_can_never_be_used() {
        let flag = |name: &str| Cfg::Flag(name.into());
        assert_eq!(state(&[flag("test")], &known(&[])), State::Gone);
        assert_eq!(state(&[flag("loom").not()], &known(&[])), State::On);
        // With `std` on, the other half is out of reach.
        assert_eq!(
            state(&[feature("std").not()], &known(&["std"])),
            State::Gone
        );
        assert_eq!(state(&[feature("std").not()], &known(&[])), State::On);
    }

    #[test]
    fn names_a_condition_it_cannot_judge() {
        let any = Cfg::Any(vec![
            Cfg::Flag("tokio_unstable".into()),
            Cfg::Flag("x".into()),
        ]);
        let text = "only with cfg(any(tokio_unstable, x))".to_string();
        assert_eq!(state(&[any], &known(&[])), State::Off(text));
    }
}
