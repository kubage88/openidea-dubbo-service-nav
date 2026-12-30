use crate::index::{BuildError, Index, PartialReason, State};
use crate::java::{Explicit::*, Interfaces, Role::*, annotation, interfaces};
use crate::navigation::{Attribute::*, Confidence::*, Decision::*, *};

const APACHE: &str = "org.apache.dubbo.config.annotation";
const ALIBABA: &str = "com.alibaba.dubbo.config.annotation";
const SPRING: &str = "org.springframework.stereotype";

#[test]
fn six_supported_annotations_in_all_three_import_forms() {
    for (pkg, name, role) in [
        (APACHE, "DubboService", Provider),
        (APACHE, "DubboReference", Consumer),
        (APACHE, "Service", Provider),
        (APACHE, "Reference", Consumer),
        (ALIBABA, "Service", Provider),
        (ALIBABA, "Reference", Consumer),
    ] {
        let full = format!("{pkg}.{name}");
        assert_eq!(annotation(&full, &[], false), Some(role));
        assert_eq!(annotation(name, &[&full], false), Some(role));
        assert_eq!(annotation(name, &[&format!("{pkg}.*")], false), Some(role));
    }
}

#[test]
fn malformed_import_does_not_hide_later_dubbo_imports() {
    assert_eq!(
        annotation(
            "DubboService",
            &["Broken", &format!("{APACHE}.DubboService")],
            false
        ),
        Some(Provider)
    );
    assert_eq!(
        annotation("Reference", &["Broken", &format!("{APACHE}.*")], false),
        Some(Consumer)
    );
}

#[test]
fn explicit_import_beats_wildcard_in_both_directions() {
    assert_eq!(
        annotation(
            "Service",
            &[&format!("{SPRING}.*"), &format!("{APACHE}.Service")],
            false
        ),
        Some(Provider)
    );
    assert_eq!(
        annotation(
            "Service",
            &[&format!("{APACHE}.*"), &format!("{SPRING}.Service")],
            false
        ),
        None
    );
}

#[test]
fn ambiguity_shadowing_and_unsupported_names_are_rejected() {
    let wildcard = format!("{APACHE}.*");
    assert_eq!(
        annotation("Service", &[&wildcard, &format!("{SPRING}.*")], false),
        None
    );
    assert_eq!(annotation("DubboService", &[&wildcard], true), None);
    assert_eq!(annotation("DubboReference", &[], false), None);
    assert_eq!(annotation("com.example.Service", &[&wildcard], false), None);
    assert_eq!(
        annotation("DubboService", &[&format!("{ALIBABA}.*")], false),
        None
    );
}

#[test]
fn explicit_interface_and_conflicts() {
    let names = ["api.A", "api.B"];
    for (class, name) in [
        (Resolved("api.B"), Absent),
        (Absent, Resolved("api.B")),
        (Resolved("api.B"), Resolved("api.B")),
    ] {
        assert_eq!(
            interfaces(class, name, &names, true),
            Interfaces::Known("api.B")
        );
    }
    assert_eq!(
        interfaces(Resolved("api.A"), Resolved("api.B"), &names, true),
        Interfaces::Choose(names.to_vec())
    );
}

#[test]
fn only_resolved_jdk_markers_are_filtered() {
    assert_eq!(
        interfaces(
            Absent,
            Absent,
            &["java.io.Serializable", "java.lang.Cloneable"],
            true
        ),
        Interfaces::Unknown
    );
    assert_eq!(
        interfaces(
            Absent,
            Absent,
            &["api.Serializable", "java.lang.Cloneable"],
            true
        ),
        Interfaces::Known("api.Serializable")
    );
    assert_eq!(
        interfaces(Absent, Absent, &["api.A", "api.B", "api.A"], true),
        Interfaces::Choose(vec!["api.A", "api.B"])
    );
    assert_eq!(
        interfaces(Absent, Absent, &["api.A"], false),
        Interfaces::Choose(vec!["api.A"])
    );
}

#[test]
fn known_unrelated_wildcards_do_not_hide_dubbo() {
    let dubbo = format!("{APACHE}.*");
    assert_eq!(
        annotation(
            "DubboService",
            &["java.util.*", &dubbo, "org.springframework.stereotype.*"],
            false
        ),
        Some(Provider)
    );
    assert_eq!(
        annotation("Reference", &["java.io.*", &dubbo], false),
        Some(Consumer)
    );
    assert_eq!(annotation("Reference", &["unknown.*", &dubbo], false), None);
}

#[test]
fn explicit_unresolved_is_never_treated_as_absent() {
    for invalid in [
        Unresolved,
        Resolved(""),
        Resolved("Simple"),
        Resolved("api..Bad"),
        Resolved("${service}"),
    ] {
        assert_eq!(
            interfaces(invalid, Absent, &["api.A"], true),
            Interfaces::Unknown
        );
        assert_eq!(
            interfaces(Resolved("api.B"), invalid, &[], true),
            Interfaces::Unknown
        );
    }
    assert_eq!(
        interfaces(Absent, Absent, &["Unresolved"], true),
        Interfaces::Unknown
    );
}

const P: Service = Service {
    role: Provider,
    fqn: "api.User",
    inferred: false,
    group: Verified("g"),
    version: Verified("1"),
};
const C: Service = Service {
    role: Consumer,
    ..P
};
const VALID: Checks = Checks {
    fresh: true,
    complete: true,
    source_valid: true,
    target_valid: true,
    request_current: true,
};
const MAYBE: Confidence = Candidate(Reasons::VERSION);

#[test]
fn matches_in_both_directions_only() {
    assert_eq!(relation(C, P), Some(Exact));
    assert_eq!(relation(P, C), Some(Exact));
    assert_eq!(relation(P, P), None);
    assert_eq!(relation(C, C), None);
}

#[test]
fn distinct_packages_and_literal_mismatches_do_not_match() {
    for target in [
        Service {
            fqn: "other.User",
            ..P
        },
        Service {
            version: Verified("2"),
            group: Unknown,
            ..P
        },
        Service {
            group: Verified("other"),
            version: Unknown,
            ..P
        },
    ] {
        assert_eq!(relation(C, target), None);
        assert_eq!(relation(target, C), None);
    }
}

#[test]
fn unresolved_attributes_and_inference_require_confirmation() {
    for target in [
        Service {
            inferred: true,
            ..P
        },
        Service {
            version: Verified("${version}"),
            ..P
        },
        Service {
            group: Verified("*"),
            ..P
        },
        Service {
            version: Unknown,
            ..P
        },
        Service {
            group: Unknown,
            ..P
        },
    ] {
        for hit in [relation(C, target), relation(target, C)] {
            assert!(matches!(hit,Some(Candidate(reason)) if reason.labels().next().is_some()));
            assert!(matches!(
                decide(State::Ready, VALID, [("provider", hit.unwrap())]),
                Pick(_)
            ));
        }
    }
}

#[test]
fn exhaustive_auto_open_gate() {
    for state in [
        State::Uninitialized,
        State::Building,
        State::Rebuilding,
        State::Ready,
        State::Partial,
        State::Stale,
        State::Cancelled,
        State::Failed,
    ] {
        for mask in 0..32 {
            let checks = Checks {
                fresh: mask & 1 != 0,
                complete: mask & 2 != 0,
                source_valid: mask & 4 != 0,
                target_valid: mask & 8 != 0,
                request_current: mask & 16 != 0,
            };
            for level in [Exact, MAYBE] {
                let result = decide(state, checks, [("a", level)]);
                assert_eq!(
                    matches!(result, Open("a")),
                    state == State::Ready && mask == 31 && level == Exact,
                    "{state:?} {checks:?} {level:?}"
                );
            }
        }
    }
}

#[test]
fn candidate_reasons_survive_matching_and_deduplication() {
    let uncertain = Service {
        inferred: true,
        group: Unknown,
        version: Unknown,
        ..P
    };
    let Some(Candidate(reasons)) = relation(C, uncertain) else {
        panic!()
    };
    assert_eq!(
        reasons.labels().collect::<Vec<_>>(),
        ["接口由推断得到", "分组未确定", "版本未确定"]
    );
    let hits = [
        ("a", Candidate(Reasons::INTERFACE)),
        ("a", Candidate(Reasons::GROUP)),
        ("a", MAYBE),
    ];
    for rows in [hits, [hits[2], hits[1], hits[0]]] {
        assert_eq!(
            decide(State::Ready, VALID, rows),
            Pick(vec![("a", Candidate(reasons))])
        );
    }
}

#[test]
fn ambiguous_service_names_and_invalid_ids_cannot_open() {
    for fqn in ["User", "api..User", " ${api}.User", "api.User[]"] {
        assert_eq!(relation(Service { fqn, ..C }, Service { fqn, ..P }), None);
    }
    for id in [" ", "\t", "api\0User"] {
        assert_eq!(decide(State::Ready, VALID, [(id, Exact)]), Incomplete);
    }
}

#[test]
fn class_literals_and_reserved_segments_cannot_be_interface_names() {
    for fqn in ["api.User.class", "api.null", "int.Service", "api._"] {
        assert_eq!(
            interfaces(Resolved(fqn), Absent, &[], true),
            Interfaces::Unknown
        );
        assert_eq!(relation(Service { fqn, ..C }, Service { fqn, ..P }), None);
    }
    let fqn = "api.Outer$Inner";
    assert_eq!(
        relation(Service { fqn, ..C }, Service { fqn, ..P }),
        Some(Exact)
    );
}

#[test]
fn group_lists_and_expressions_are_not_verified_literals() {
    for value in ["#{config.group}", "g,h"] {
        let group = Verified(value);
        assert_eq!(
            relation(Service { group, ..C }, Service { group, ..P }),
            Some(Candidate(Reasons::GROUP))
        );
    }
}

#[test]
fn empty_results_distinguish_partial_from_missing() {
    assert_eq!(decide(State::Ready, VALID, []), Missing);
    assert_eq!(decide(State::Partial, VALID, []), Incomplete);
    assert_eq!(
        decide(
            State::Ready,
            Checks {
                complete: false,
                ..VALID
            },
            []
        ),
        Incomplete
    );
    assert_eq!(decide(State::Ready, VALID, [("", Exact)]), Incomplete);
}

#[test]
fn deduplication_does_not_promote_uncertain_evidence() {
    assert_eq!(decide(State::Ready, VALID, [("a", Exact); 2]), Open("a"));
    for hits in [[("a", Exact), ("a", MAYBE)], [("a", MAYBE), ("a", Exact)]] {
        assert_eq!(decide(State::Ready, VALID, hits), Pick(vec![("a", MAYBE)]));
    }
}

#[test]
fn mixed_results_show_exact_first() {
    assert_eq!(
        decide(State::Ready, VALID, [("a", MAYBE), ("z", Exact)]),
        Pick(vec![("z", Exact), ("a", MAYBE)])
    );
}

#[test]
fn uniqueness_checked_before_pagination() {
    let ids: Vec<_> = (0..156).map(|i| format!("module/{i}.java")).collect();
    let result = decide(
        State::Ready,
        VALID,
        ids.iter().map(|id| (id.as_str(), Exact)),
    );
    assert!(matches!(result,Pick(rows) if rows.len()==156));
}

#[test]
fn hot_cache_invalidates_on_generation_change() {
    let mut index = Index::default();
    let (job, _) = index.start(3, false);
    index.finish(&job, 3, Ok("old"));
    assert_eq!(index.lookup(3), Some(&"old"));
    assert_eq!(index.lookup(4), None);
    assert_eq!(index.state(), State::Stale);
    assert_eq!(index.lookup(3), None);
}

#[test]
fn observed_generation_change_revokes_inflight_build() {
    let mut index = Index::default();
    let (job, _) = index.start(3, false);
    assert_eq!(index.lookup(4), None);
    index.finish(&job, 3, Ok(42));
    assert_eq!(index.state(), State::Stale);
    assert_eq!(index.lookup(3), None);
    let (next, _) = index.start(4, false);
    assert_eq!(index.lookup(4), None);
    index.finish(&next, 4, Ok(43));
    assert_eq!(index.lookup(4), Some(&43));
}

#[test]
fn terminated_jobs_do_not_request_automatic_refresh() {
    for state in [State::Cancelled, State::Failed] {
        assert_eq!(decide(state, VALID, [("old", Exact)]), Stop);
    }
}

#[test]
fn project_changed_during_build() {
    let mut index = Index::default();
    let (job, _) = index.start(3, false);
    index.finish(&job, 4, Ok("stale"));
    assert_eq!(index.state(), State::Stale);
    assert_eq!(index.lookup(4), None);
}

#[test]
fn merged_requests_and_superseded_callbacks() {
    let mut index = Index::default();
    let (old, new) = index.start(3, false);
    assert!(new);
    assert!(!index.start(3, false).1);
    let (current, new) = index.start(3, true);
    assert!(new);
    index.cancel(&old);
    index.finish(&old, 3, Ok("old"));
    assert_eq!(index.state(), State::Building);
    index.finish(&current, 3, Ok("current"));
    index.finish(&old, 3, Ok("old"));
    assert_eq!(index.lookup(3), Some(&"current"));
}

#[test]
fn callbacks_are_isolated_across_project_instances() {
    let mut a = Index::<i32>::default();
    let mut b = Index::default();
    let (foreign, _) = a.start(1, false);
    let (local, _) = b.start(1, false);
    b.finish(&foreign, 1, Ok(9));
    assert_eq!(b.lookup(1), None);
    b.finish(&local, 1, Ok(8));
    assert_eq!(b.lookup(1), Some(&8));
}

#[test]
fn cancellation_and_failure_never_expose_an_old_snapshot() {
    let mut index = Index::default();
    let (job, _) = index.start(1, false);
    index.finish(&job, 1, Ok(42));
    let (next, _) = index.start(1, true);
    assert_eq!(index.state(), State::Rebuilding);
    assert_eq!(index.lookup(1), None);
    index.cancel(&next);
    index.finish(&next, 1, Ok(0));
    assert_eq!(index.state(), State::Cancelled);
    assert_eq!(index.lookup(1), None);
    let (retry, _) = index.start(1, false);
    index.finish(&retry, 1, Err(BuildError::Failed));
    assert_eq!(index.state(), State::Failed);
    assert_eq!(index.lookup(1), None);
}

#[test]
fn truncated_snapshot_is_queryable_but_never_auto_opens() {
    let mut index = Index::default();
    let (job, _) = index.start(1, false);
    index.finish(
        &job,
        1,
        Err(BuildError::Incomplete(
            [("a", Exact)],
            vec![PartialReason::SearchLimit],
        )),
    );
    assert_eq!(index.partial_reasons(), &[PartialReason::SearchLimit]);
    let hits = *index.lookup(1).unwrap();
    assert_eq!(
        decide(index.state(), VALID, hits),
        PickIncomplete(hits.to_vec())
    );
}

#[test]
fn incomplete_query_warns_even_when_snapshot_is_ready() {
    let hits = [("a", Exact), ("b", MAYBE)];
    assert_eq!(
        decide(
            State::Ready,
            Checks {
                complete: false,
                ..VALID
            },
            hits
        ),
        PickIncomplete(hits.to_vec())
    );
}

#[test]
fn merged_stacked_annotations_only_infer_when_interfaces_differ() {
    use crate::plugin::merge_declarations;
    use crate::source::parse;
    let same_interface = parse(
        "package impl; import org.apache.dubbo.config.annotation.*;\n\
         @DubboService(interfaceClass=api.User.class, group=\"a\")\n\
         @DubboService(interfaceClass=api.User.class, group=\"b\")\n\
         class Impl {}",
    );
    let merged = merge_declarations(same_interface.anchors.iter());
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].interfaces, ["api.User"]);
    assert!(!merged[0].inferred);
    assert_eq!(merged[0].group, None);

    let different_interface = parse(
        "package impl; import org.apache.dubbo.config.annotation.*;\n\
         @DubboService(interfaceClass=api.User.class)\n\
         @DubboService(interfaceClass=api.Other.class)\n\
         class Impl {}",
    );
    let merged = merge_declarations(different_interface.anchors.iter());
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].interfaces, ["api.User", "api.Other"]);
    assert!(merged[0].inferred);
}

#[test]
fn partial_reasons_are_scoped_to_the_current_snapshot() {
    let mut index = Index::default();
    let (job, _) = index.start(1, false);
    index.finish(&job, 1, Err(BuildError::Incomplete(1, vec![])));
    assert_eq!(index.partial_reasons(), &[PartialReason::Unknown]);
    let (next, _) = index.start(2, false);
    assert!(index.partial_reasons().is_empty());
    index.finish(&next, 2, Ok(2));
    index.finish(
        &job,
        1,
        Err(BuildError::Incomplete(1, vec![PartialReason::Timeout])),
    );
    assert!(index.partial_reasons().is_empty());
    assert_eq!(index.lookup(2), Some(&2));
}
