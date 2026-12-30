//! Read-only check of a user-supplied Java provider and consumer via the SDK mock.
use openidea_dubbo_service_nav::{Navigator, java::Role, source::parse};
use openidea_plugin::{Location, Plugin, TextMatch, TextSearch, mock::MockHost};

fn main() {
    let files: Vec<_> = std::env::args_os()
        .skip(1)
        .map(|p| std::fs::read_to_string(p).expect("读取 Java 文件失败"))
        .collect();
    assert_eq!(files.len(), 2, "请按顺序传入提供者、消费者源码路径");
    let h = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    h.set_project_root(Some("/demo"));
    let paths = ["provider/ServiceImpl.java", "consumer/Consumer.java"];
    let mut matches = Vec::new();
    for (path, src) in paths.iter().zip(&files) {
        h.add_file(path, src);
        matches.push(TextMatch {
            location: Location {
                path: format!("/demo/{path}"),
                range: Default::default(),
            },
            line: String::new(),
        });
    }
    h.on_search(move |_, _| {
        Ok(TextSearch {
            matches: matches.clone(),
            limit_hit: false,
        })
    });
    for (i, role) in [Role::Provider, Role::Consumer].into_iter().enumerate() {
        let doc = parse(&files[i]);
        let a = doc
            .anchors
            .iter()
            .find(|a| a.role == Some(role))
            .expect("未识别到指定角色");
        let line = a.start.line;
        h.open_editor(
            &format!("/demo/{}", paths[i]),
            "java",
            &files[i],
            &[(line, 0, line, 0)],
        );
        h.answer_next_prompt(Some(&["0"]));
        Navigator::default()
            .run_command("navigate", &h.invocation(), None)
            .unwrap();
        let hits = h.opened_locations();
        assert_eq!(hits.len(), i + 1);
        assert_eq!(hits[i].0, paths[1 - i]);
        println!(
            "{role:?} {}:{} → {:?}, 目标行 {}",
            a.name,
            line + 1,
            a.interfaces,
            hits[i].1 + 1
        );
    }
}
