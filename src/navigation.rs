use crate::{
    index::State,
    java::{Role, qualified},
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Attribute<'a> {
    Verified(&'a str),
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub struct Service<'a> {
    pub role: Role,
    pub fqn: &'a str,
    pub inferred: bool,
    pub group: Attribute<'a>,
    pub version: Attribute<'a>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reasons(u8);

impl Reasons {
    pub const INTERFACE: Self = Self(1);
    pub const GROUP: Self = Self(2);
    pub const VERSION: Self = Self(4);

    pub fn labels(self) -> impl Iterator<Item = &'static str> {
        [
            (Self::INTERFACE, "接口由推断得到"),
            (Self::GROUP, "分组未确定"),
            (Self::VERSION, "版本未确定"),
        ]
        .into_iter()
        .filter_map(move |(flag, label)| (self.0 & flag.0 != 0).then_some(label))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Confidence {
    Exact,
    Candidate(Reasons),
}

impl Confidence {
    pub(crate) fn combine(self, other: Self) -> Self {
        match (self, other) {
            (Self::Exact, c) | (c, Self::Exact) => c,
            (Self::Candidate(a), Self::Candidate(b)) => Self::Candidate(Reasons(a.0 | b.0)),
        }
    }
}

pub fn relation(source: Service, target: Service) -> Option<Confidence> {
    if source.role == target.role || source.fqn != target.fqn || !qualified(source.fqn) {
        return None;
    }
    let mut confidence = if source.inferred || target.inferred {
        Confidence::Candidate(Reasons::INTERFACE)
    } else {
        Confidence::Exact
    };
    for (a, b, reason) in [
        (source.group, target.group, Reasons::GROUP),
        (source.version, target.version, Reasons::VERSION),
    ] {
        match (a, b) {
            (Attribute::Verified(x), Attribute::Verified(y))
                if ![x, y]
                    .iter()
                    .any(|s| s.contains("${") || s.contains("#{") || s.contains(['*', ','])) =>
            {
                if x != y {
                    return None;
                }
            }
            _ => confidence = confidence.combine(Confidence::Candidate(reason)),
        }
    }
    Some(confidence)
}

/// Flags are set only after host-side revalidation. Missing evidence fails closed.
#[derive(Default, Clone, Copy, Debug)]
pub struct Checks {
    pub fresh: bool,
    pub complete: bool,
    pub source_valid: bool,
    pub target_valid: bool,
    pub request_current: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Decision<'a> {
    Stop,
    Refresh,
    Missing,
    Incomplete,
    Open(&'a str),
    Pick(Vec<(&'a str, Confidence)>),
    /// Explicit selection is required, with a visible incomplete-search warning.
    PickIncomplete(Vec<(&'a str, Confidence)>),
}

/// IDs identify distinct declarations within a project. Pass all results before pagination.
pub fn decide<'a>(
    state: State,
    checks: Checks,
    hits: impl IntoIterator<Item = (&'a str, Confidence)>,
) -> Decision<'a> {
    if !checks.request_current
        || !checks.source_valid
        || matches!(state, State::Cancelled | State::Failed)
    {
        return Decision::Stop;
    }
    if !checks.fresh || !matches!(state, State::Ready | State::Partial) {
        return Decision::Refresh;
    }
    let complete = state == State::Ready && checks.complete;
    let mut unique = BTreeMap::new();
    for (id, confidence) in hits {
        if id.trim().is_empty() || id.contains('\0') {
            return Decision::Incomplete;
        }
        unique
            .entry(id)
            .and_modify(|old: &mut Confidence| *old = old.combine(confidence))
            .or_insert(confidence);
    }
    let mut rows: Vec<_> = unique.into_iter().collect();
    rows.sort_by_key(|(_, c)| *c != Confidence::Exact);
    match rows.as_slice() {
        [] if complete => Decision::Missing,
        [] => Decision::Incomplete,
        _ if !complete => Decision::PickIncomplete(rows),
        [(id, Confidence::Exact)] if complete => {
            if checks.target_valid {
                Decision::Open(id)
            } else {
                Decision::Refresh
            }
        }
        _ => Decision::Pick(rows),
    }
}
