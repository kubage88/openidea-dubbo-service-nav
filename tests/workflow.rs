use openidea_dubbo_service_nav::{Navigator, java::Role, source::parse};
use openidea_plugin::{
    Location, Plugin, TextMatch, TextSearch,
    language_features::{Document, LanguageFeatures},
    mock::MockHost,
};

const P: &str = r#"package backend;
import org.apache.dubbo.config.annotation.*;
import api.User;
@DubboService(interfaceClass=User.class, group="blue", version="1",
 methods={@Method(name="hello", timeout=123)})
public class Impl implements User<String> {}"#;
const C: &str = r#"package web;
import api.User;
class Controller {
@org.apache.dubbo.config.annotation.DubboReference(group="blue",version="1")
private User<String> user;
}"#;
const SERVER: &str = "provider/Impl.java";
const CLIENT: &str = "consumer/Controller.java";

fn host(files: &[(&str, &str)], limited: bool) -> MockHost {
    let h = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    h.set_project_root(Some("/project"));
    let mut matches = Vec::new();
    for (path, src) in files {
        h.add_file(path, src);
        matches.push(TextMatch {
            location: Location {
                path: format!("/project/{path}"),
                range: Default::default(),
            },
            line: String::new(),
        });
    }
    h.on_search(move |query, _| {
        assert!(query.regex);
        Ok(TextSearch {
            matches: matches.clone(),
            limit_hit: limited,
        })
    });
    h
}
fn focus(h: &MockHost, path: &str, src: &str, line: u32) {
    h.open_editor(
        &format!("/project/{path}"),
        "java",
        src,
        &[(line, 0, line, 0)],
    );
}

#[test]
fn generic_service_without_explicit_interface_has_no_business_key() {
    for name in [
        "org.apache.dubbo.rpc.service.GenericService",
        "com.alibaba.dubbo.rpc.service.GenericService",
    ] {
        let src = C
            .replace("import api.User;", &format!("import {name};"))
            .replace("User<String>", "GenericService");
        let out = parse(&src);
        assert!(out.incomplete && out.anchors[0].interfaces.is_empty());
        let explicit = parse(&src.replace("group=", "interfaceName=\"api.User\", group="));
        assert_eq!(explicit.anchors[0].interfaces, ["api.User"]);
    }
}

#[test]
fn conflicting_declaration_and_explicit_interface_cannot_auto_open() {
    for src in [
        P.replace("User.class", "api.Other.class"),
        C.replace("group=", "interfaceName=\"api.Other\",group="),
    ] {
        let out = parse(&src);
        assert!(out.anchors[0].inferred || out.incomplete);
    }
}

#[test]
fn nested_interface_does_not_shadow_top_level_service() {
    let out = parse("package api; class Outer { interface User {} } interface User {}");
    assert_eq!(out.anchors.len(), 2);
    assert_eq!(out.anchors[0].interfaces, ["api.Outer.User"]);
    assert_eq!(out.anchors[1].interfaces, ["api.User"]);
}

#[test]
fn imported_nested_explicit_interface_class_is_not_inferred() {
    let src = "package impl; import api.Outer; import org.apache.dubbo.config.annotation.*;\n\
               @DubboService(interfaceClass=Outer.User.class) class Impl implements Outer.User {}";
    let out = parse(src);
    assert!(!out.incomplete);
    assert_eq!(out.anchors[0].interfaces, ["api.Outer.User"]);
    assert!(!out.anchors[0].inferred);
}

#[test]
fn annotation_arrays_in_type_header_do_not_break_member_parsing() {
    let src = r#"package impl;
import org.apache.dubbo.config.annotation.*;
@DubboService(interfaceClass=api.User.class, group="blue", version="1")
public class Impl<@A({1, 2}) T> implements api.User {
    @DubboReference(group="blue", version="1") private api.User user;
    interface Nested {}
}"#;
    let out = parse(src);
    assert!(!out.incomplete);
    let provider = out
        .anchors
        .iter()
        .find(|a| a.role == Some(Role::Provider))
        .unwrap();
    assert_eq!(provider.interfaces, ["api.User"]);
    assert!(!provider.inferred);
    let consumer = out
        .anchors
        .iter()
        .find(|a| a.role == Some(Role::Consumer))
        .unwrap();
    assert_eq!(consumer.interfaces, ["api.User"]);
    assert!(!consumer.inferred);
    assert!(
        out.anchors
            .iter()
            .any(|a| a.role.is_none() && a.interfaces == ["impl.Impl.Nested"])
    );
}

#[test]
fn provider_declaration_range_covers_class_body() {
    let src = "package impl;\n\
               import org.apache.dubbo.config.annotation.*;\n\
               @DubboService(interfaceClass=api.User.class, group=\"blue\", version=\"1\")\n\
               class Impl implements api.User {\n\
               \x20 void query() {}\n\
               }\n";
    let out = parse(src);
    assert!(!out.incomplete);
    let provider = out
        .anchors
        .iter()
        .find(|a| a.role == Some(Role::Provider))
        .unwrap();
    assert_eq!(provider.end.line, 5);
    assert_eq!(provider.end.character, 0);
    let h = host(&[(SERVER, src), (CLIENT, C)], false);
    focus(&h, SERVER, src, 4);
    assert_eq!(
        Navigator::default()
            .run_command("find-consumers", &h.invocation(), None)
            .unwrap(),
        None
    );
    assert_eq!(h.opened_locations()[0].0, CLIENT);
}

#[test]
fn interface_declaration_range_includes_modifiers_and_annotations() {
    let out = parse("package api;\n@Deprecated public interface User {\n void query();\n}");
    assert_eq!(out.anchors.len(), 1);
    assert_eq!(out.anchors[0].start.line, 1);
    assert_eq!(out.anchors[0].start.character, 0);
    assert!(!out.anchors[0].inferred);
    let h = host(&[(SERVER, P)], false);
    focus(
        &h,
        "api/User.java",
        "package api;\n@Deprecated public interface User {\n void query();\n}",
        1,
    );
    h.answer_next_prompt(Some(&["0"]));
    Navigator::default()
        .run_command("find-providers", &h.invocation(), None)
        .unwrap();
    assert_eq!(h.opened_locations()[0].0, SERVER);
}

#[test]
fn interface_type_header_annotation_array_does_not_hide_body_anchor() {
    let src = "package api;\n\
               @Deprecated public interface User<@A({1, 2}) T> {\n\
               \x20 void query();\n\
               }";
    let out = parse(src);
    assert!(!out.incomplete);
    assert_eq!(out.anchors.len(), 1);
    assert_eq!(out.anchors[0].interfaces, ["api.User"]);
    assert_eq!(out.anchors[0].end.line, 3);
    assert_eq!(out.anchors[0].end.character, 0);
    let h = host(&[(SERVER, P)], false);
    focus(&h, "api/User.java", src, 2);
    h.answer_next_prompt(Some(&["0"]));
    Navigator::default()
        .run_command("find-providers", &h.invocation(), None)
        .unwrap();
    assert_eq!(h.opened_locations()[0].0, SERVER);
}

#[test]
fn type_use_annotations_in_provider_header_are_skipped() {
    let src = "package impl;\n\
               import org.apache.dubbo.config.annotation.*;\n\
               @DubboService(interfaceClass=api.User.class)\n\
               class Impl extends @A({1, 2}) api.Base implements @B api.User<P> {}";
    let out = parse(src);
    assert!(!out.incomplete);
    let provider = out
        .anchors
        .iter()
        .find(|a| a.role == Some(Role::Provider))
        .unwrap();
    assert_eq!(provider.interfaces, ["api.User"]);
    assert!(!provider.inferred);
}

#[test]
fn unresolved_annotation_requires_matching_dubbo_import_evidence() {
    let unrelated_import = parse(
        "package web;\n\
         import org.apache.dubbo.config.annotation.DubboReference;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         import com.foo.dubbo.config.annotation.Service;\n\
         @Service class X {}",
    );
    assert!(!unrelated_import.incomplete);
    assert!(unrelated_import.anchors.is_empty());

    let ambiguous = parse(
        "package web;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         import com.example.*;\n\
         @Service class X {}",
    );
    assert!(ambiguous.incomplete);
    assert!(ambiguous.anchors.is_empty());
}

#[test]
fn local_shadowing_type_is_not_an_unresolved_dubbo_annotation() {
    let out = parse(
        "package web;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         @interface Reference {}\n\
         @Reference class X { @DubboReference api.User field; }",
    );
    assert!(!out.incomplete);
    assert_eq!(out.anchors.len(), 1);
    assert_eq!(out.anchors[0].name, "field");
    assert_eq!(out.anchors[0].interfaces, ["api.User"]);
}

#[test]
fn nested_non_annotation_shadow_keeps_unresolved_evidence() {
    let nested = parse(
        "package web;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         @Service class X { static class Service {} }",
    );
    assert!(nested.incomplete);
    assert!(nested.anchors.is_empty());
    let explicit = parse(
        "package web;\n\
         import org.apache.dubbo.config.annotation.Reference;\n\
         class Outer { static class Reference {} }\n\
         class X { @Reference api.User field; }",
    );
    assert!(explicit.incomplete);
    assert!(explicit.anchors.is_empty());
}

#[test]
fn lambda_parameter_annotations_are_not_service_anchors() {
    let src = "package web;\n\
               import api.User;\n\
               import org.apache.dubbo.config.annotation.*;\n\
               class X {\n\
               java.util.function.Function<User, String> mapper = (@DubboReference User u) -> \"\";\n\
               @DubboReference(interfaceClass=User.class) User field;\n\
               }";
    let out = parse(src);
    assert!(!out.incomplete);
    assert_eq!(out.anchors.len(), 1);
    assert_eq!(out.anchors[0].name, "field");
    assert_eq!(out.anchors[0].interfaces, ["api.User"]);
}

#[test]
fn static_imports_do_not_shadow_dubbo_types() {
    let provider = parse(
        "package impl;\n\
         import static com.example.Const.Service;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         @Service(interfaceClass=api.User.class) class Impl implements api.User {}",
    );
    assert!(!provider.incomplete);
    assert_eq!(provider.anchors.len(), 1);
    assert_eq!(provider.anchors[0].role, Some(Role::Provider));
    assert_eq!(provider.anchors[0].interfaces, ["api.User"]);

    let consumer = parse(
        "package web;\n\
         import static java.util.concurrent.TimeUnit.*;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         class X { @DubboReference User user; }",
    );
    assert!(!consumer.incomplete);
    assert_eq!(consumer.anchors.len(), 1);
    assert_eq!(consumer.anchors[0].interfaces, ["web.User"]);
}

#[test]
fn single_static_type_import_blocks_same_package_fallback() {
    let out = parse(
        "package web;\n\
         import static lib.Container.User;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         class X { @DubboReference User user; }",
    );
    assert!(out.incomplete);
    assert_eq!(out.anchors.len(), 1);
    assert!(out.anchors[0].interfaces.is_empty());
}

#[test]
fn explicit_provider_interface_is_not_inferred_from_package_or_superclass() {
    for src in [
        "package api; import org.apache.dubbo.config.annotation.*; interface User {}\n\
         @DubboService(interfaceClass=User.class) class Impl implements User {}",
        "package impl; import api.User; import org.apache.dubbo.config.annotation.*; class Base {}\n\
         @DubboService(interfaceClass=User.class) class Impl extends Base implements User {}",
        "package impl; import org.apache.dubbo.config.annotation.*; class Base {}\n\
         @DubboService(interfaceClass=api.User.class) class Impl extends Base {}",
        "package impl; import org.apache.dubbo.config.annotation.*;\n\
         @DubboService(interfaceName=\"api.User\") class Impl {}",
        "package impl; import org.apache.dubbo.config.annotation.*;\n\
         @DubboService(interfaceClass=api.User.class) class Impl \
         implements java.io.Serializable, java.lang.Cloneable {}",
    ] {
        let out = parse(src);
        assert!(!out.incomplete);
        let provider = out
            .anchors
            .iter()
            .find(|a| a.role == Some(Role::Provider))
            .unwrap();
        assert_eq!(provider.interfaces, ["api.User"]);
        assert!(!provider.inferred);
    }
}

#[test]
fn local_variable_annotations_are_not_service_anchors() {
    let src = "package web; import org.apache.dubbo.config.annotation.*;\n\
               class X { void m() { @DubboReference api.User user; } }";
    let out = parse(src);
    assert!(out.anchors.is_empty());
    assert!(!out.incomplete);
}

#[test]
fn fields_in_local_and_anonymous_classes_are_service_anchors() {
    let src = "package web; import org.apache.dubbo.config.annotation.*;\n\
               class X {\n\
               void m() {\n\
               @DubboReference api.User local;\n\
               class Local { @DubboReference api.User field; }\n\
               Runnable r = new Runnable() {\n\
               @DubboReference(interfaceClass=api.User.class) api.User field;\n\
               public void run() { @DubboReference api.User inner; }\n\
               };\n\
               }\n\
               Runnable r = new java.util.concurrent.Callable<api.User>() {\n\
               @DubboReference(group=\"blue\", version=\"1\") api.User field;\n\
               public api.User call() { return null; }\n\
               };\n\
               }";
    let out = parse(src);
    assert!(!out.incomplete);
    assert_eq!(out.anchors.len(), 3);
    assert!(
        out.anchors
            .iter()
            .all(|a| a.role == Some(Role::Consumer) && a.interfaces == ["api.User"])
    );
}

#[test]
fn annotated_anonymous_class_constructor_still_has_member_anchors() {
    let src = "package web; import org.apache.dubbo.config.annotation.*;\n\
               class X {\n\
               Runnable r = new @A({1, 2}) api.Run() { @DubboReference api.User field; };\n\
               Object o = new api.Outer.@B api.Inner() { @DubboReference api.User other; };\n\
               }";
    let out = parse(src);
    assert!(!out.incomplete);
    assert_eq!(out.anchors.len(), 2);
    assert!(
        out.anchors
            .iter()
            .all(|a| a.role == Some(Role::Consumer) && a.interfaces == ["api.User"])
    );
}

#[test]
fn imported_enclosing_type_resolves_nested_reference() {
    let out = parse(
        "package web; import api.Outer; import org.apache.dubbo.config.annotation.*;\n\
         class X { @DubboReference Outer.User user; }",
    );
    assert!(!out.incomplete);
    assert_eq!(out.anchors[0].interfaces, ["api.Outer.User"]);
}

#[test]
fn unimported_nested_reference_is_not_aliased_across_packages() {
    for package in ["a", "b"] {
        let src = format!(
            "package {package}; import org.apache.dubbo.config.annotation.*;\n\
             class X {{ @DubboReference Outer.User user; }}"
        );
        let out = parse(&src);
        assert!(out.incomplete);
        assert!(out.anchors[0].interfaces.is_empty());
    }
}

#[test]
fn nested_provider_type_is_not_aliased_to_package_namesake() {
    let nested = parse(
        "package a; import org.apache.dubbo.config.annotation.*;\n\
         class Outer { interface User {} \
         @DubboService(interfaceClass=User.class) static class Impl implements User {} }",
    );
    assert!(nested.incomplete);
    let provider = nested
        .anchors
        .iter()
        .find(|a| a.role == Some(Role::Provider))
        .unwrap();
    assert!(provider.interfaces.is_empty());
    let top = parse(
        "package a; import org.apache.dubbo.config.annotation.*;\n\
         interface User {} @DubboService class Impl implements User {}",
    );
    assert!(!top.incomplete);
    let provider = top.anchors.iter().find(|a| a.role.is_some()).unwrap();
    assert_eq!(provider.interfaces, ["a.User"]);
}

#[test]
fn sealed_provider_class_is_recognized() {
    for modifiers in ["public sealed", "public non-sealed"] {
        let src = format!(
            "package impl; import org.apache.dubbo.config.annotation.*;\n\
             @DubboService {modifiers} class Impl implements api.User permits Impl.Sub {{}}"
        );
        let out = parse(&src);
        assert!(!out.incomplete);
        assert_eq!(out.anchors[0].role, Some(Role::Provider));
        assert_eq!(out.anchors[0].interfaces, ["api.User"]);
    }
}

#[test]
fn unknown_annotation_suffix_wildcard_still_blocks_same_package_fallback() {
    let out = parse(
        "package web;\n\
         import org.apache.dubbo.config.annotation.DubboReference;\n\
         import com.example.dubbo.config.annotation.*;\n\
         class X { @DubboReference User user; }",
    );
    assert!(out.incomplete);
    assert_eq!(out.anchors.len(), 1);
    assert!(out.anchors[0].interfaces.is_empty());
}

#[test]
fn same_file_top_level_type_wins_over_wildcard_import() {
    let out = parse(
        "package api;\n\
         import java.util.*;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         interface User {}\n\
         @DubboService(interfaceClass=User.class) class Impl implements User {}",
    );
    assert!(!out.incomplete);
    let provider = out
        .anchors
        .iter()
        .find(|a| a.role == Some(Role::Provider))
        .unwrap();
    assert_eq!(provider.interfaces, ["api.User"]);
    let qualified = parse(
        "package api;\n\
         import java.util.*;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         class Outer { interface User {} }\n\
         @DubboService(interfaceClass=Outer.User.class) class Impl {}",
    );
    assert!(!qualified.incomplete);
    let provider = qualified
        .anchors
        .iter()
        .find(|a| a.role == Some(Role::Provider))
        .unwrap();
    assert_eq!(provider.interfaces, ["api.Outer.User"]);
}

#[test]
fn wildcard_import_does_not_bind_jdk_name_to_same_package() {
    let src = "package web; import java.util.*; import org.apache.dubbo.config.annotation.*;\n\
               class X { @DubboReference List<User> users; }";
    let out = parse(src);
    assert!(out.incomplete);
    assert!(out.anchors[0].interfaces.is_empty());
}

#[test]
fn default_annotation_interface_attributes_are_absent() {
    let provider = parse(
        "package impl; import org.apache.dubbo.config.annotation.*;\n\
         @DubboService(interfaceClass=void.class, interfaceName=\"\") \
         class Impl implements api.User {}",
    );
    assert!(!provider.incomplete);
    assert_eq!(provider.anchors[0].interfaces, ["api.User"]);
    let consumer = parse(
        "package web; import org.apache.dubbo.config.annotation.*;\n\
         class X { @DubboReference(interfaceClass=void.class, interfaceName=\"\") api.User user; }",
    );
    assert!(!consumer.incomplete);
    assert_eq!(consumer.anchors[0].interfaces, ["api.User"]);
    assert!(!consumer.anchors[0].inferred);
}

#[test]
fn escaped_newline_in_string_is_incomplete_source() {
    let src = "package web; class X { String s=\"a\\\n\"; }\n\
               @org.apache.dubbo.config.annotation.DubboReference api.User u;";
    let out = parse(src);
    assert!(out.incomplete);
    assert!(out.anchors.is_empty());
}

#[test]
fn stacked_service_annotations_preserve_uncertain_match() {
    let src = P.replace(
        "@DubboService(",
        "@DubboService(interfaceClass=User.class, group=\"${g}\", version=\"1\")\n@DubboService(",
    );
    let h = host(&[(SERVER, &src), (CLIENT, C)], false);
    focus(&h, CLIENT, C, 4);
    h.answer_next_prompt(None);
    assert!(
        Navigator::default()
            .run_command("navigate", &h.invocation(), None)
            .unwrap()
            .is_none()
    );
    assert!(h.opened_locations().is_empty());
}

#[test]
fn stacked_conflicting_target_requires_confirmation() {
    let provider = "package backend;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         import api.User;\n\
         @DubboService(interfaceClass=User.class, group=\"blue\", version=\"1\")\n\
         @DubboService(interfaceClass=User.class, group=\"red\", version=\"1\")\n\
         public class Impl implements User {}"
        .to_string();
    let consumer = C.replace("blue", "red");
    let h = host(
        &[("provider/Impl.java", &provider), (CLIENT, &consumer)],
        false,
    );
    focus(&h, CLIENT, &consumer, 4);
    h.answer_next_prompt(None);
    assert!(
        Navigator::default()
            .run_command("navigate", &h.invocation(), None)
            .unwrap()
            .is_none()
    );
    assert!(h.opened_locations().is_empty());
}

#[test]
fn stacked_identical_annotations_deduplicate_to_one_declaration() {
    let src = P.replace(
        "@DubboService(",
        "@DubboService(interfaceClass=User.class, group=\"blue\", version=\"1\")\n@DubboService(",
    );
    let h = host(&[(SERVER, &src), (CLIENT, C)], false);
    focus(&h, CLIENT, C, 4);
    assert_eq!(
        Navigator::default()
            .run_command("navigate", &h.invocation(), None)
            .unwrap(),
        None
    );
    assert_eq!(h.opened_locations()[0].0, SERVER);
}

#[test]
fn malformed_declarations_cannot_be_navigation_targets() {
    for decl in [
        "api.User class;",
        "api.User 123;",
        "void set(api.User user) {}",
        "void setup(api.User user) {}",
        "void setUser(api.User null) {}",
    ] {
        let out = parse(&format!(
            "class A {{ @org.apache.dubbo.config.annotation.DubboReference {decl} }}"
        ));
        assert!(out.incomplete && out.anchors.is_empty(), "{decl}");
    }
    assert!(
        parse(&P.replace("class Impl", "class 0"))
            .anchors
            .is_empty()
    );
}

#[test]
fn source_to_anchor_and_utf16() {
    let p = parse(P);
    assert!(!p.incomplete);
    let a = &p.anchors[0];
    assert_eq!(a.interfaces, ["api.User"]);
    assert_eq!(a.name, "Impl");
    assert_eq!(a.at.line, 5);
    assert_eq!(a.group.as_deref(), Some("blue"));
    let c = parse(&C.replace("private User", "/*😀*/ private User"));
    assert_eq!(c.anchors[0].at.character, 28);
}

#[test]
fn ignore_non_code_and_spring() {
    let src = r#"import org.springframework.stereotype.Service;
    import org.apache.dubbo.config.annotation.*;
    @Service class X {
    /* @DubboReference api.User user; */
    String x="@DubboReference api.User user;";
    String t="""
    @DubboService class Wrong implements Foo {}
    """;
    // @DubboReference api.User user;
    }"#;
    assert!(parse(src).anchors.is_empty());
}

#[test]
fn legacy_setter_generic_and_parameter() {
    for pkg in ["com.alibaba", "org.apache"] {
        let src = format!(
            r#"import {pkg}.dubbo.config.annotation.*;
        class X {{
          @Reference void setUser(final api.User u) {{}}
          @Reference(interfaceName="api.User") GenericService ref;
          X(@Reference api.User user) {{}}
        }}"#
        );
        let out = parse(&src);
        assert_eq!(out.anchors.len(), 3);
        assert!(
            out.anchors
                .iter()
                .all(|a| a.role == Some(Role::Consumer) && a.interfaces == ["api.User"])
        );
        assert!(out.anchors[2].inferred);
    }
}

#[test]
fn default_and_native_setter_modifiers_are_supported() {
    let src = "package web; import org.apache.dubbo.config.annotation.*;\n\
               interface X { @Reference default void setUser(api.User u) {} }\n\
               class Y { @Reference native void setURL(api.User u); }";
    let out = parse(src);
    assert!(!out.incomplete);
    let consumers: Vec<_> = out
        .anchors
        .iter()
        .filter(|a| a.role == Some(Role::Consumer))
        .collect();
    assert_eq!(consumers.len(), 2);
    assert!(consumers.iter().all(|a| a.interfaces == ["api.User"]));
}

#[test]
fn partial_source_never_panics() {
    for src in [P, C] {
        for i in 0..src.len() {
            parse(&src[..i]);
        }
    }
    assert!(parse("@DubboService(\"").incomplete);
}

#[test]
fn commands_navigate_both_directions() {
    let h = host(&[(SERVER, P), (CLIENT, C)], false);
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    assert_eq!(
        nav.run_command("find-providers", &h.invocation(), None)
            .unwrap(),
        None
    );
    focus(&h, SERVER, P, 5);
    assert_eq!(
        nav.run_command("find-consumers", &h.invocation(), None)
            .unwrap(),
        None
    );
    assert_eq!(
        h.opened_locations(),
        [(SERVER.into(), 5, 13), (CLIENT.into(), 4, 21)]
    );
}

#[test]
fn field_declaration_range_covers_initializer_and_extra_fields() {
    let declared_src = "package web; import org.apache.dubbo.config.annotation.*;\n\
         class X { @DubboReference api.User user = new api.UserImpl(); }";
    let declared = parse(declared_src);
    assert!(!declared.incomplete);
    assert_eq!(declared.anchors[0].end.line, 1);
    assert_eq!(
        declared.anchors[0].end.character,
        declared_src.lines().nth(1).unwrap().find(';').unwrap() as u32
    );

    let multiple_src = "package web; import org.apache.dubbo.config.annotation.*;\n\
         class X { @DubboReference api.User a, b; }";
    let multiple = parse(multiple_src);
    assert!(!multiple.incomplete);
    assert_eq!(multiple.anchors.len(), 1);
    assert!(multiple.anchors[0].inferred);
    assert_eq!(multiple.anchors[0].end.line, 1);
    assert_eq!(
        multiple.anchors[0].end.character,
        multiple_src.lines().nth(1).unwrap().find(';').unwrap() as u32
    );
}

#[test]
fn cursor_on_extra_field_navigates() {
    let src = C.replace(
        "private User<String> user;",
        "private User<String> user, other;",
    );
    let h = host(&[(SERVER, P), (CLIENT, &src)], false);
    let line = src.lines().nth(4).unwrap();
    let col = line.find("other").unwrap() as u32;
    h.open_editor(
        &format!("/project/{CLIENT}"),
        "java",
        &src,
        &[(4, col, 4, col)],
    );
    h.answer_next_prompt(Some(&["0"]));
    Navigator::default()
        .run_command("navigate", &h.invocation(), None)
        .unwrap();
    assert_eq!(h.opened_locations()[0].0, SERVER);
}

#[test]
fn cursor_outside_declaration_on_same_line_is_ignored() {
    let src = C.replace(
        "private User<String> user;",
        "private User<String> user; int other;",
    );
    let h = host(&[(SERVER, P), (CLIENT, &src)], false);
    let line = src.lines().nth(4).unwrap();
    let col = line.find("other").unwrap() as u32;
    h.open_editor(
        &format!("/project/{CLIENT}"),
        "java",
        &src,
        &[(4, col, 4, col)],
    );
    let message = Navigator::default()
        .run_command("navigate", &h.invocation(), None)
        .unwrap()
        .unwrap();
    assert!(message.contains("当前位置没有"));
    assert!(h.opened_locations().is_empty());
}

#[test]
fn gutter_is_local_and_stale_arguments_are_rejected() {
    let h = host(&[(SERVER, P), (CLIENT, C)], false);
    let mut nav = Navigator::default();
    let doc = Document {
        path: format!("/project/{CLIENT}"),
        language: "java".into(),
        version: 1,
        text: C.into(),
    };
    let buttons = nav.gutter_actions(&doc);
    assert_eq!(buttons.len(), 1);
    let b = &buttons[0];
    assert_eq!(b.line, 3);
    let argument = b.argument.as_deref().unwrap();
    assert!(argument.contains(&format!("1:{CLIENT}:")));
    assert!(!argument.contains("/project"));
    assert!(argument.contains("user@4.21:consumer:"));
    focus(&h, CLIENT, &C.replace("blue", "red"), 0);
    assert!(
        nav.run_command(&b.command, &h.invocation(), b.argument.as_deref())
            .is_err()
    );
    assert!(h.opened_locations().is_empty());
    focus(&h, CLIENT, C, 0);
    nav.run_command(&b.command, &h.invocation(), b.argument.as_deref())
        .unwrap();
    assert_eq!(h.opened_locations().len(), 1);
}

#[test]
fn gutter_argument_requires_matching_path_identity_and_role() {
    let h = host(&[(SERVER, P), (CLIENT, C)], false);
    let mut nav = Navigator::default();
    let doc = Document {
        path: format!("/project/{CLIENT}"),
        language: "java".into(),
        version: 1,
        text: C.into(),
    };
    let buttons = nav.gutter_actions(&doc);
    let argument = buttons[0].argument.as_deref().unwrap();
    focus(&h, CLIENT, C, 0);
    for tampered in [
        argument.replace(CLIENT, "other/Controller.java"),
        argument.replace("user@", "other@"),
        argument.replace(":consumer:", ":provider:"),
    ] {
        assert!(
            nav.run_command("navigate", &h.invocation(), Some(&tampered))
                .is_err()
        );
    }
    assert!(h.opened_locations().is_empty());
    let outside = Document {
        path: "/project-neighbor/Controller.java".into(),
        language: "java".into(),
        version: 1,
        text: C.into(),
    };
    assert!(nav.gutter_actions(&outside).is_empty());
}

#[test]
fn user_cancels_partial_or_candidate() {
    for (src, limited) in [(C.to_owned(), true), (C.replace("blue", "${group}"), false)] {
        let h = host(&[(SERVER, P), (CLIENT, &src)], limited);
        focus(&h, CLIENT, &src, 4);
        h.answer_next_prompt(None);
        assert!(
            Navigator::default()
                .run_command("navigate", &h.invocation(), None)
                .unwrap()
                .is_none()
        );
        assert!(h.opened_locations().is_empty(), "limited={limited}");
    }
}

#[test]
fn multiple_interfaces_require_two_choices() {
    let src = P
        .replace("interfaceClass=User.class,", "")
        .replace("User<String>", "User<String>, api.Z");
    let h = host(&[(SERVER, &src), (CLIENT, C)], false);
    focus(&h, SERVER, &src, 3);
    for _ in 0..2 {
        h.answer_next_prompt(Some(&["0"]));
    }
    Navigator::default()
        .run_command("navigate", &h.invocation(), None)
        .unwrap();
    assert_eq!(h.opened_locations()[0].0, CLIENT);
}

#[test]
fn generation_change_removes_old_match() {
    let h = host(&[(SERVER, P), (CLIENT, C)], false);
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    h.add_file(SERVER, &P.replace("blue", "red"));
    h.bump_project_generation("/project");
    let msg = nav
        .run_command("navigate", &h.invocation(), None)
        .unwrap()
        .unwrap();
    assert!(msg.contains("不匹配"));
    assert!(h.opened_locations().is_empty());
}

#[test]
fn missing_target_reports_warning_notification() {
    let consumer = C.replace("blue", "red");
    let h = host(&[(SERVER, P), (CLIENT, &consumer)], false);
    focus(&h, CLIENT, &consumer, 4);
    let msg = Navigator::default()
        .run_command("navigate", &h.invocation(), None)
        .unwrap()
        .unwrap();
    assert!(msg.contains("不匹配"));
    let notifications = h.notifications();
    assert_eq!(notifications.len(), 1);
    assert_eq!(
        notifications[0].level,
        openidea_plugin::NotificationLevel::Warning
    );
    assert!(notifications[0].body.contains("不匹配"));
}

#[test]
fn scan_yields_and_merges_requests() {
    let paths: Vec<_> = (0..31).map(|i| format!("m{i}/Impl.java")).collect();
    let files: Vec<_> = paths.iter().map(|s| (s.as_str(), P)).collect();
    let h = host(&files, false);
    focus(&h, CLIENT, C, 4);
    let mut nav = Navigator::default();
    for _ in 0..2 {
        assert!(
            nav.run_command("navigate", &h.invocation(), None)
                .unwrap()
                .unwrap()
                .contains("分批")
        );
    }
    assert_eq!(h.timers().len(), 1);
    let key = h.timers().keys().next().unwrap().clone();
    nav.handle_events(&[h.fire_timer(&key).unwrap()], &h.invocation());
    assert!(h.timers().is_empty());
    assert!(h.opened_locations().is_empty());
    h.answer_next_prompt(Some(&["0"]));
    nav.run_command("navigate", &h.invocation(), None).unwrap();
    assert_eq!(h.opened_locations().len(), 1);
}

#[test]
fn partial_index_completion_warns_instead_of_reporting_success() {
    let paths: Vec<_> = (0..31).map(|i| format!("m{i}/Impl.java")).collect();
    let files: Vec<_> = paths.iter().map(|s| (s.as_str(), P)).collect();
    let h = host(&files, true);
    let mut nav = Navigator::default();
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    let key = h.timers().keys().next().unwrap().clone();
    nav.handle_events(&[h.fire_timer(&key).unwrap()], &h.invocation());
    let notifications = h.notifications();
    assert_eq!(notifications.len(), 2);
    assert_eq!(
        notifications[0].level,
        openidea_plugin::NotificationLevel::Info
    );
    assert!(notifications[0].body.contains("重建"));
    let finished = notifications.last().unwrap();
    assert_eq!(finished.level, openidea_plugin::NotificationLevel::Warning);
    assert!(finished.body.contains("不完整"));
}

#[test]
fn changed_source_without_generation_revokes_snapshot() {
    let h = host(&[(SERVER, P), (CLIENT, C)], false);
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    h.add_file(SERVER, &P.replace("blue", "red"));
    let result = nav
        .run_command("navigate", &h.invocation(), None)
        .unwrap()
        .unwrap();
    assert!(result.contains("失效"));
    assert!(
        nav.run_command("navigate", &h.invocation(), None)
            .unwrap()
            .unwrap()
            .contains("不匹配")
    );
    assert!(h.opened_locations().is_empty());
}

#[test]
fn stale_partial_target_is_evicted_without_manual_reindex() {
    let h = host(&[(SERVER, P), (CLIENT, C)], true);
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    h.add_file(SERVER, &format!("\n{P}"));
    assert!(
        nav.run_command("navigate", &h.invocation(), None)
            .unwrap()
            .unwrap()
            .contains("变化")
    );
    h.answer_next_prompt(Some(&["0"]));
    nav.run_command("navigate", &h.invocation(), None).unwrap();
    assert_eq!(h.opened_locations()[0].1, 6);
}

#[test]
fn large_cached_search_detects_removed_paths() {
    let paths: Vec<_> = (0..31).map(|i| format!("m{i}/Impl.java")).collect();
    let files: Vec<_> = paths.iter().map(|s| (s.as_str(), P)).collect();
    let h = host(&files, false);
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    let key = h.timers().keys().next().unwrap().clone();
    nav.handle_events(&[h.fire_timer(&key).unwrap()], &h.invocation());
    h.on_search(|_, _| Ok(TextSearch::default()));
    assert!(
        nav.run_command("navigate", &h.invocation(), None)
            .unwrap()
            .unwrap()
            .contains("失效")
    );
}

#[test]
fn replaced_and_closed_jobs_release_timers() {
    let paths: Vec<_> = (0..31).map(|i| format!("m{i}/Impl.java")).collect();
    let files: Vec<_> = paths.iter().map(|s| (s.as_str(), P)).collect();
    let h = host(&files, false);
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    let original = h.timers();
    h.cancel_tasks();
    nav.run_command("navigate", &h.invocation(), None).unwrap();
    assert_ne!(h.timers(), original);
    assert_eq!(h.timers().len(), 1);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    assert_eq!(h.timers().len(), 1);
    nav.handle_events(
        &[openidea_plugin::Event::ProjectClosed("/project".into())],
        &h.invocation(),
    );
    assert!(h.timers().is_empty());
}

#[test]
fn switching_projects_reclaims_abandoned_timer_without_events() {
    let paths: Vec<_> = (0..31).map(|i| format!("m{i}/Impl.java")).collect();
    let files: Vec<_> = paths.iter().map(|s| (s.as_str(), P)).collect();
    let h = host(&files, false);
    let mut nav = Navigator::default();
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    assert_eq!(h.timers().len(), 1);
    h.set_project_root(Some("/other"));
    h.on_search(|_, _| Ok(TextSearch::default()));
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    assert!(h.timers().is_empty());
}

#[test]
fn cancels_between_batches() {
    let paths: Vec<_> = (0..65).map(|i| format!("m{i}/Impl.java")).collect();
    let files: Vec<_> = paths.iter().map(|s| (s.as_str(), P)).collect();
    let h = host(&files, false);
    let mut nav = Navigator::default();
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    h.cancel_tasks();
    let key = h.timers().keys().next().unwrap().clone();
    nav.handle_events(&[h.fire_timer(&key).unwrap()], &h.invocation());
    assert!(h.timers().is_empty());
    assert!(h.opened_locations().is_empty());
}

#[test]
fn second_page_opens_requested_module() {
    let paths: Vec<_> = (0..102).map(|i| format!("m{i:03}/Impl.java")).collect();
    let files: Vec<_> = paths.iter().map(|s| (s.as_str(), P)).collect();
    let h = host(&files, false);
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    for _ in 0..3 {
        let key = h.timers().keys().next().unwrap().clone();
        nav.handle_events(&[h.fire_timer(&key).unwrap()], &h.invocation());
    }
    h.answer_next_prompt(Some(&["next"]));
    h.answer_next_prompt(Some(&["101"]));
    nav.run_command("navigate", &h.invocation(), None).unwrap();
    assert_eq!(h.opened_locations()[0].0, paths[101]);
}

#[test]
fn interface_method_navigates_with_confirmation() {
    let h = host(&[(SERVER, P), (CLIENT, C)], false);
    let mut nav = Navigator::default();
    focus(
        &h,
        "api/User.java",
        "package api; public interface User {\n void query();\n}",
        1,
    );
    h.answer_next_prompt(Some(&["0"]));
    nav.run_command("find-providers", &h.invocation(), None)
        .unwrap();
    assert_eq!(h.opened_locations()[0].0, SERVER);
}

#[test]
fn gutter_groups_same_line_and_excludes_interface() {
    let _h = host(&[], false);
    let doc=Document{path:"/project/X.java".into(),language:"java".into(),version:1,text:"package api; import org.apache.dubbo.config.annotation.*; interface A {}\nclass X { @DubboReference api.A a; @DubboReference api.B b; }".into()};
    let buttons = Navigator::default().gutter_actions(&doc);
    assert_eq!(buttons.len(), 1);
    assert_eq!(buttons[0].line, 1);
    assert!(buttons[0].tooltip.contains("选择"));
}

#[test]
fn fields_in_enum_constant_bodies_are_service_anchors() {
    let src = "package web; import org.apache.dubbo.config.annotation.*;\n\
               enum Kind {\n\
               A { @DubboReference api.User field; void m() { @DubboReference api.User local; } },\n\
               B(1) { @DubboReference(interfaceClass=api.User.class) api.User field; };\n\
               Kind() {}\n\
               Kind(int x) {}\n\
               @DubboReference api.User member;\n\
               }";
    let out = parse(src);
    assert!(!out.incomplete);
    assert_eq!(out.anchors.len(), 3);
    assert!(
        out.anchors
            .iter()
            .all(|a| a.role == Some(Role::Consumer) && a.interfaces == ["api.User"])
    );
}

#[test]
fn gutter_chooses_between_same_line_declarations() {
    let source = "package web; import org.apache.dubbo.config.annotation.*;\n\
                  class X { @DubboReference(group=\"blue\", version=\"1\") api.A a; \
                  @DubboReference(group=\"blue\", version=\"1\") api.B b; }";
    let provider = |name: &str| {
        format!(
            "package impl; import org.apache.dubbo.config.annotation.*;\n\
             @DubboService(interfaceClass=api.{name}.class, group=\"blue\", version=\"1\")\n\
             class {name}Impl implements api.{name} {{}}"
        )
    };
    let a = provider("A");
    let b = provider("B");
    let h = host(
        &[
            ("a/AImpl.java", &a),
            ("b/BImpl.java", &b),
            ("web/X.java", source),
        ],
        false,
    );
    let mut nav = Navigator::default();
    let doc = Document {
        path: "/project/web/X.java".into(),
        language: "java".into(),
        version: 1,
        text: source.into(),
    };
    let buttons = nav.gutter_actions(&doc);
    assert_eq!(buttons.len(), 1);
    assert!(buttons[0].tooltip.contains("选择"));
    let argument = buttons[0].argument.clone();
    focus(&h, "web/X.java", source, 1);
    h.answer_next_prompt(Some(&["1"]));
    assert_eq!(
        nav.run_command("navigate", &h.invocation(), argument.as_deref())
            .unwrap(),
        None
    );
    assert_eq!(h.opened_locations()[0].0, "b/BImpl.java");
}

#[test]
fn cursor_on_first_stacked_annotation_merges_all_annotations() {
    let src = "package backend;\n\
               import org.apache.dubbo.config.annotation.*;\n\
               import api.User;\n\
               @DubboService(interfaceClass=User.class, group=\"blue\", version=\"1\")\n\
               @DubboService(interfaceClass=User.class, group=\"red\", version=\"1\")\n\
               public class Impl implements User<String> {}";
    let client = C.replace("blue", "red");
    let h = host(&[(SERVER, src), (CLIENT, &client)], false);
    focus(&h, SERVER, src, 3);
    h.answer_next_prompt(Some(&["0"]));
    assert_eq!(
        Navigator::default()
            .run_command("find-consumers", &h.invocation(), None)
            .unwrap(),
        None
    );
    assert_eq!(h.opened_locations()[0].0, CLIENT);
}

#[test]
fn moved_target_relocates_only_when_unique() {
    let h = host(&[("a/Impl.java", P), ("b/Impl.java", P), (CLIENT, C)], true);
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    h.add_file("a/Impl.java", &format!("\n{P}"));
    h.answer_next_prompt(Some(&["0"]));
    nav.run_command("navigate", &h.invocation(), None).unwrap();
    assert_eq!(h.opened_locations()[0].0, "a/Impl.java");
    assert_eq!(h.opened_locations()[0].1, 6);

    let h = host(&[("a/Impl.java", P), ("b/Impl.java", P), (CLIENT, C)], true);
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    h.add_file("a/Impl.java", &format!("\n{P}\n\n{P}"));
    h.answer_next_prompt(Some(&["0"]));
    assert!(nav.run_command("navigate", &h.invocation(), None).is_err());
    assert!(h.opened_locations().is_empty());
}

#[test]
fn moved_stacked_identical_target_relocates_once() {
    let stacked = "package backend;\n\
         import api.User;\n\
         import org.apache.dubbo.config.annotation.*;\n\
         @DubboService(interfaceClass=User.class, group=\"blue\", version=\"1\")\n\
         @DubboService(interfaceClass=User.class, group=\"blue\", version=\"1\")\n\
         public class Impl implements User {}"
        .to_string();
    let h = host(
        &[("a/Impl.java", &stacked), ("b/Impl.java", P), (CLIENT, C)],
        true,
    );
    let mut nav = Navigator::default();
    focus(&h, CLIENT, C, 4);
    nav.run_command("reindex", &h.invocation(), None).unwrap();
    h.add_file("a/Impl.java", &format!("\n{stacked}"));
    h.answer_next_prompt(Some(&["0"]));
    nav.run_command("navigate", &h.invocation(), None).unwrap();
    assert_eq!(h.opened_locations()[0].0, "a/Impl.java");
    assert_eq!(h.opened_locations()[0].1, 6);
}

#[test]
fn project_boundary_rejects_foreign_source() {
    let h = host(&[(SERVER, P)], false);
    h.open_editor("/project-neighbor/C.java", "java", C, &[(3, 0, 3, 0)]);
    assert!(
        Navigator::default()
            .run_command("navigate", &h.invocation(), None)
            .is_err()
    );
    assert!(h.opened_locations().is_empty());
}
