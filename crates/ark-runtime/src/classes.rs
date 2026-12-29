//! The classes of AutoHotkey v2 with their members, as AutoHotkey itself lists
//! them (`classes.txt`): `Class : Base`, then ` [static ]name` and, for `C`all,
//! `G`et and `S`et, the fewest and most parameters (`*`: any number) and the
//! name of the function when it is not `Class.Prototype.name`.

use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    pub min: usize,
    pub max: usize,
    pub variadic: bool,
    /// What `f.Name` gives.
    pub name: String,
}

#[derive(Debug)]
pub struct Member {
    pub name: &'static str,
    pub is_static: bool,
    pub call: Option<Signature>,
    pub get: Option<Signature>,
    pub set: Option<Signature>,
}

#[derive(Debug)]
pub struct Class {
    pub name: &'static str,
    /// Empty for `Any`.
    pub base: &'static str,
    pub members: Vec<Member>,
}

pub fn all() -> &'static [Class] {
    static ALL: OnceLock<Vec<Class>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut list: Vec<Class> = Vec::new();
        for line in include_str!("classes.txt").lines() {
            match line.strip_prefix(' ') {
                None => {
                    let (name, base) = line.split_once(" :").unwrap_or((line, ""));
                    list.push(Class { name, base: base.trim(), members: Vec::new() });
                }
                Some(member) => {
                    let class = list.last_mut().expect("a class goes before its members");
                    class.members.push(parse_member(class.name, member));
                }
            }
        }
        list
    })
}

fn parse_member(class: &str, line: &'static str) -> Member {
    let (is_static, line) = match line.strip_prefix("static ") {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let mut words = line.split(' ');
    let name = words.next().unwrap_or_default();
    let mut member = Member { name, is_static, call: None, get: None, set: None };
    for word in words {
        let (kind, rest) = word.split_at(1);
        let (count, given) = match rest.split_once('=') {
            Some((count, given)) => (count, Some(given.to_string())),
            None => (rest, None),
        };
        let (min, max) = count.trim_end_matches('*').split_once(',').unwrap_or(("0", "0"));
        let (slot, ending) = match kind {
            "C" => (&mut member.call, ""),
            "G" => (&mut member.get, ".Get"),
            _ => (&mut member.set, ".Set"),
        };
        let prototype = if is_static { "" } else { ".Prototype" };
        *slot = Some(Signature {
            min: min.parse().unwrap_or(0),
            max: max.parse().unwrap_or(0),
            variadic: count.ends_with('*'),
            name: given.unwrap_or_else(|| format!("{class}{prototype}.{name}{ending}")),
        });
    }
    member
}

pub fn find(name: &str) -> Option<&'static Class> {
    // `Gui.DropDownList` is `Gui.DDL`, and so on.
    let name = match name.to_ascii_lowercase().as_str() {
        "gui.dropdownlist" => "Gui.DDL",
        "gui.picture" => "Gui.Pic",
        "gui.tab2" | "gui.tab3" => "Gui.Tab",
        _ => name,
    };
    all().iter().find(|c| c.name.eq_ignore_ascii_case(name))
}

/// The class and the ones it extends, itself first.
pub fn chain(name: &str) -> Vec<&'static Class> {
    let mut list = Vec::new();
    let mut next = find(name);
    while let Some(class) = next {
        list.push(class);
        next = find(class.base);
    }
    list
}

impl Class {
    pub fn member(&self, name: &str, is_static: bool) -> Option<&Member> {
        self.members.iter().find(|m| m.is_static == is_static && m.name.eq_ignore_ascii_case(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_reads_as_autohotkey_lists_it() {
        let array = find("array").unwrap();
        assert_eq!((array.name, array.base), ("Array", "Object"));
        let push = array.member("PUSH", false).unwrap().call.clone().unwrap();
        assert_eq!(push, Signature { min: 1, max: 1, variadic: true, name: "Array.Prototype.Push".into() });
        let length = array.member("Length", false).unwrap();
        assert!(length.call.is_none());
        assert_eq!(length.set.as_ref().unwrap().name, "Array.Prototype.Length.Set");
        assert_eq!(find("Any").unwrap().member("HasProp", false).unwrap().call.as_ref().unwrap().name, "HasProp");
        let names: Vec<_> = chain("Gui.Tab3").iter().map(|c| c.name).collect();
        assert_eq!(names, ["Gui.Tab", "Gui.List", "Gui.Control", "Object", "Any"]);
        assert!(find("KeyError").is_none());
    }
}

/// How many arguments a method of AHK takes, the object apart: `None` when it
/// is not one, `usize::MAX` for no limit.
pub fn method_count(class: &str, lower: &str) -> Option<(usize, usize)> {
    use std::collections::HashMap;
    static ALL: std::sync::OnceLock<HashMap<&'static str, HashMap<String, (usize, usize)>>> = std::sync::OnceLock::new();
    let table = ALL.get_or_init(|| {
        all()
            .iter()
            .map(|c| {
                let mut methods = HashMap::new();
                for up in chain(c.name) {
                    for m in up.members.iter().filter(|m| !m.is_static) {
                        if let Some(count) = &m.call {
                            let most = if count.variadic { usize::MAX } else { count.max - 1 };
                            methods.entry(m.name.to_ascii_lowercase()).or_insert((count.min - 1, most));
                        }
                    }
                }
                (c.name, methods)
            })
            .collect()
    });
    table.get(class)?.get(lower).copied()
}
