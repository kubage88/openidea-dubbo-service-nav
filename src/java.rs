use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Provider,
    Consumer,
}

const APACHE: &str = "org.apache.dubbo.config.annotation";
const ALIBABA: &str = "com.alibaba.dubbo.config.annotation";

fn role(package: &str, name: &str) -> Option<Role> {
    match (package, name) {
        (APACHE, "DubboService") | (APACHE | ALIBABA, "Service") => Some(Role::Provider),
        (APACHE, "DubboReference") | (APACHE | ALIBABA, "Reference") => Some(Role::Consumer),
        _ => None,
    }
}

/// `imports` contains qualified names without `import` and `;`. Caller checks lexical shadowing.
pub fn annotation(name: &str, imports: &[&str], shadowed: bool) -> Option<Role> {
    if let Some((package, simple)) = name.rsplit_once('.') {
        return role(package, simple);
    }
    if shadowed {
        return None;
    }
    let mut explicit = BTreeSet::new();
    let mut wildcards = BTreeSet::new();
    for import in imports {
        let Some((package, simple)) = import.rsplit_once('.') else {
            continue;
        };
        if simple == name {
            explicit.insert(package);
        }
        // Only discard packages known not to define this annotation. Unknown
        // packages may contain a user-defined type with the same simple name.
        if simple == "*"
            && match package {
                "java.lang"
                | "java.util"
                | "java.io"
                | "java.math"
                | "java.time"
                | "java.util.concurrent" => false,
                "org.springframework.stereotype" => name == "Service",
                APACHE | ALIBABA => role(package, name).is_some(),
                _ => true,
            }
        {
            wildcards.insert(package);
        }
    }
    let packages = if explicit.is_empty() {
        wildcards
    } else {
        explicit
    };
    if packages.len() != 1 {
        return None;
    }
    role(packages.first()?, name)
}

/// Whether an unresolved simple annotation name may still refer to one of the
/// supported Dubbo annotations under `imports`. A single explicit non-Dubbo
/// import shadows wildcard imports without making the annotation ambiguous.
pub(crate) fn unresolved_dubbo_annotation(
    name: &str,
    imports: &[&str],
    local_annotation: bool,
) -> bool {
    if local_annotation {
        return false;
    }
    let mut explicit_dubbo = false;
    let mut explicit_other = false;
    let mut dubbo_wildcard = false;
    for import in imports {
        let Some((package, simple)) = import.rsplit_once('.') else {
            continue;
        };
        if simple == name {
            if role(package, name).is_some() {
                explicit_dubbo = true;
            } else {
                explicit_other = true;
            }
        } else if simple == "*" && role(package, name).is_some() {
            dubbo_wildcard = true;
        }
    }
    explicit_dubbo || (!explicit_other && dubbo_wildcard)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Interfaces<'a> {
    Known(&'a str),
    Choose(Vec<&'a str>),
    Unknown,
}

/// Explicit attributes must distinguish a missing value from an unresolved expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Explicit<'a> {
    Absent,
    Unresolved,
    Resolved(&'a str),
}

pub(crate) fn qualified(name: &str) -> bool {
    name.contains('.') && name.split('.').all(identifier)
}

pub(crate) fn identifier(part: &str) -> bool {
    const RESERVED: &str = "abstract assert boolean break byte case catch char class const continue default do double else enum extends final finally float for goto if implements import instanceof int interface long native new package private protected public return short static strictfp super switch synchronized this throw throws transient try void volatile while true false null _";
    if RESERVED.split_ascii_whitespace().any(|word| word == part) {
        return false;
    }
    let mut chars = part.chars();
    chars
        .next()
        .is_some_and(|c| c == '_' || c == '$' || c.is_alphabetic())
        && chars.all(|c| c == '_' || c == '$' || c.is_alphanumeric())
}

pub fn interfaces<'a>(
    class: Explicit<'a>,
    name: Explicit<'a>,
    direct: &[&'a str],
    verified_default: bool,
) -> Interfaces<'a> {
    use Explicit::*;
    if [class, name]
        .iter()
        .any(|attr| matches!(attr, Resolved(fqn) if !qualified(fqn)))
    {
        return Interfaces::Unknown;
    }
    match (class, name) {
        (Unresolved, _) | (_, Unresolved) => Interfaces::Unknown,
        (Resolved(a), Resolved(b)) if a != b => Interfaces::Choose(vec![a, b]),
        (Resolved(a), _) | (_, Resolved(a)) => Interfaces::Known(a),
        (Absent, Absent) => {
            if direct.iter().any(|s| !qualified(s)) {
                return Interfaces::Unknown;
            }
            let types: BTreeSet<_> = direct
                .iter()
                .copied()
                .filter(|s| !matches!(*s, "java.io.Serializable" | "java.lang.Cloneable"))
                .collect();
            match types.len() {
                0 => Interfaces::Unknown,
                1 if verified_default => Interfaces::Known(types.first().unwrap()),
                _ => Interfaces::Choose(types.into_iter().collect()),
            }
        }
    }
}
