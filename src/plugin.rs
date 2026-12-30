use crate::{
    index::State,
    java::Role,
    navigation::{self, Checks, Confidence, Decision},
    scan::{Cache, fingerprint, relative},
    source::{Anchor, parse},
};
use openidea_plugin::{
    Error, Event, Invocation, NotificationLevel, PickItem, Plugin, Project, host,
    language_features::{Document, GutterAction, LanguageFeatures},
};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Navigator {
    caches: BTreeMap<String, Cache>,
    serial: u64,
}

fn role_key(role: Role) -> &'static str {
    match role {
        Role::Provider => "provider",
        Role::Consumer => "consumer",
    }
}

fn parse_role(s: &str) -> Option<Role> {
    match s {
        "provider" => Some(Role::Provider),
        "consumer" => Some(Role::Consumer),
        _ => None,
    }
}

fn identity(a: &Anchor) -> String {
    format!("{}@{}.{}", a.name, a.at.line, a.at.character)
}

fn same_identity(a: &Anchor, b: &Anchor) -> bool {
    a.role == b.role && a.name == b.name && a.at == b.at
}

fn merge_anchors(group: &[&Anchor]) -> Anchor {
    let first = group[0];
    let mut interfaces = Vec::new();
    for anchor in group {
        for fqn in &anchor.interfaces {
            if !interfaces.contains(fqn) {
                interfaces.push(fqn.clone());
            }
        }
    }
    let inferred = group.iter().any(|anchor| anchor.inferred)
        || group
            .iter()
            .any(|anchor| anchor.interfaces != first.interfaces);
    let same_attr = |get: fn(&Anchor) -> Option<&String>| {
        let value = get(first)?;
        group
            .iter()
            .all(|anchor| get(anchor) == Some(value))
            .then(|| value.clone())
    };
    let mut start = first.start;
    let mut end = first.end;
    for anchor in group.iter().skip(1) {
        if (anchor.start.line, anchor.start.character) < (start.line, start.character) {
            start = anchor.start;
        }
        if (anchor.end.line, anchor.end.character) > (end.line, end.character) {
            end = anchor.end;
        }
    }
    Anchor {
        role: first.role,
        name: first.name.clone(),
        interfaces,
        inferred,
        group: same_attr(|anchor| anchor.group.as_ref()),
        version: same_attr(|anchor| anchor.version.as_ref()),
        start,
        at: first.at,
        end,
    }
}

pub(crate) fn merge_declarations<'a>(anchors: impl IntoIterator<Item = &'a Anchor>) -> Vec<Anchor> {
    let mut groups: Vec<Vec<&Anchor>> = Vec::new();
    for anchor in anchors {
        if let Some(group) = groups
            .iter_mut()
            .find(|group| same_identity(group[0], anchor))
        {
            group.push(anchor);
        } else {
            groups.push(vec![anchor]);
        }
    }
    groups.iter().map(|group| merge_anchors(group)).collect()
}

fn arg(relative: &str, line: u32, a: &Anchor, role: Role, text_hash: u64) -> String {
    format!(
        "1:{relative}:{line}:{}:{}:{text_hash}",
        identity(a),
        role_key(role)
    )
}

struct GutterArg {
    line: u32,
    role: Role,
    identity: String,
    text_hash: u64,
}

fn parse_arg(value: &str, relative: &str) -> Result<GutterArg, Error> {
    let fields: Vec<_> = value.split(':').collect();
    let [version, path, line, ident, role, hash] = fields.as_slice() else {
        return Err("导航参数无效".into());
    };
    if *version != "1" || *path != relative || ident.is_empty() {
        return Err("导航参数无效".into());
    }
    let line = line.parse().map_err(|_| "导航参数无效")?;
    let role = parse_role(role).ok_or("导航参数无效")?;
    let text_hash = hash.parse().map_err(|_| "导航参数无效")?;
    Ok(GutterArg {
        line,
        role,
        identity: (*ident).into(),
        text_hash,
    })
}

impl LanguageFeatures for Navigator {
    fn gutter_actions(&mut self, doc: &Document) -> Vec<GutterAction> {
        if doc.language != "java" || !doc.text.contains("dubbo") {
            return vec![];
        }
        let Some(root) = host::invoking_project().and_then(|p| p.root().ok()) else {
            return vec![];
        };
        let Some(local) = relative(&root, &doc.path) else {
            return vec![];
        };
        let mut rows = BTreeMap::new();
        let text_hash = fingerprint(&doc.text);
        let parsed = parse(&doc.text);
        for a in merge_declarations(parsed.anchors.iter().filter(|a| a.role.is_some())) {
            let Some(role) = a.role else { continue };
            let line = a.start.line;
            let action = if role == Role::Provider {
                "查找消费者"
            } else {
                "查找提供者"
            };
            rows.entry(line)
                .and_modify(|item: &mut GutterAction| item.tooltip = "Dubbo：选择声明".into())
                .or_insert_with(|| GutterAction {
                    line,
                    icon: Some(
                        if role == Role::Provider {
                            "icons/provider.svg"
                        } else {
                            "icons/consumer.svg"
                        }
                        .into(),
                    ),
                    tooltip: format!("Dubbo：{action} · {}", a.name),
                    command: "navigate".into(),
                    argument: Some(arg(&local, line, &a, role, text_hash)),
                });
        }
        rows.into_values().collect()
    }
}

fn outcome(level: NotificationLevel, message: &str) -> Result<Option<String>, Error> {
    host::notify(level, "Dubbo", message);
    Ok(Some(message.into()))
}

fn choose(title: &str, rows: Vec<(String, String)>) -> Result<Option<usize>, Error> {
    let mut page = 0;
    loop {
        let offset = page * 100;
        let mut items: Vec<_> = rows
            .iter()
            .enumerate()
            .skip(offset)
            .take(100)
            .map(|(i, (label, desc))| PickItem {
                key: i.to_string(),
                label: label.clone(),
                description: Some(desc.clone()),
            })
            .collect();
        let extra = |key: &str, label: &str| PickItem {
            key: key.into(),
            label: label.into(),
            description: None,
        };
        if page > 0 {
            items.push(extra("prev", "上一页"));
        }
        if rows.len() > offset + 100 {
            items.push(extra("next", "下一页"));
        }
        // OpenIDEA 0.1.63's anchored pick resolves `onClose(None)` before running the
        // chosen row, so `pick_at` always cancels. Use the centered picker instead.
        let Some(key) = host::pick(&format!("{title} · 共 {} 项", rows.len()), &items)? else {
            return Ok(None);
        };
        if !items.iter().any(|v| v.key == key) {
            return Ok(None);
        }
        match key.as_str() {
            "prev" => page -= 1,
            "next" => page += 1,
            _ => return Ok(key.parse().ok()),
        }
    }
}

fn locate_target(
    project: &Project,
    local: &str,
    doc_text: &str,
    file: &str,
    expected: &Anchor,
) -> Result<Option<Anchor>, Error> {
    let src = if file == local {
        doc_text.to_owned()
    } else {
        project.read_file(file)?
    };
    let parsed = parse(&src);
    let declarations = merge_declarations(parsed.anchors.iter().filter(|a| a.role.is_some()));
    if let Some(exact) = declarations.iter().find(|b| *b == expected) {
        return Ok(Some(exact.clone()));
    }
    if parsed.incomplete {
        return Ok(None);
    }
    let mut matches = declarations.iter().filter(|b| {
        b.role == expected.role
            && b.name == expected.name
            && b.interfaces == expected.interfaces
            && b.inferred == expected.inferred
            && b.group == expected.group
            && b.version == expected.version
    });
    let Some(first) = matches.next() else {
        return Ok(None);
    };
    // Stacked identical annotations are one declaration at the same name token.
    Ok(matches
        .all(|b| b.role == first.role && b.name == first.name && b.at == first.at)
        .then(|| first.clone()))
}

fn match_target(source: &Anchor, target: &Anchor, fqn: &str, wanted: Role) -> Option<Confidence> {
    if target.role != Some(wanted) || !target.interfaces.iter().any(|s| s == fqn) {
        return None;
    }
    let from = source.role.unwrap_or(if wanted == Role::Provider {
        Role::Consumer
    } else {
        Role::Provider
    });
    navigation::relation(source.service(fqn, from), target.service(fqn, wanted))
}

impl Plugin for Navigator {
    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        for event in events {
            if let Event::ProjectClosed(root) = event
                && let Some(cache) = self.caches.remove(root)
                && let Some(timer) = cache.timer()
            {
                host::cancel_schedule(timer);
            }
            let Event::Timer(id) = event else { continue };
            let Some((root, cache)) = self.caches.iter_mut().find(|(_, c)| c.timer() == Some(id))
            else {
                continue;
            };
            let Some(project) = ctx
                .project()
                .filter(|p| p.root().as_ref().ok() == Some(root))
            else {
                *cache = Cache::default();
                continue;
            };
            match cache.step(&project) {
                Ok(false) | Err(Error::Cancelled) => {}
                Ok(true) if cache.index.state() == State::Partial => host::notify(
                    NotificationLevel::Warning,
                    "Dubbo",
                    "索引不完整，请尝试重建索引或重新导航。",
                ),
                Ok(true) => host::notify(
                    NotificationLevel::Info,
                    "Dubbo",
                    "索引处理完成，请再次点击服务导航。",
                ),
                Err(_) => host::notify(
                    NotificationLevel::Warning,
                    "Dubbo",
                    "项目变化或索引失败，请重试。",
                ),
            }
        }
    }

    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        argument: Option<&str>,
    ) -> Result<Option<String>, Error> {
        let project = ctx.project().ok_or("请先打开项目")?;
        let root = project.root()?;
        // ProjectClosed needs the events grant. Reconcile roots on commands only,
        // without reading files from other windows or requesting that grant.
        if self.caches.keys().any(|key| key != &root)
            && let Ok(projects) = host::projects()
        {
            let open: Vec<_> = projects.iter().filter_map(|p| p.root().ok()).collect();
            self.caches.retain(|key, cache| {
                let keep = key == &root || open.contains(key);
                if !keep && let Some(timer) = cache.timer() {
                    host::cancel_schedule(timer);
                }
                keep
            });
        }
        self.serial = self.serial.wrapping_add(1);
        let task_id = format!("dubbo-{}", self.serial);
        let cache = self.caches.entry(root.clone()).or_default();
        if id == "reindex" {
            let (level, message) = if !cache.ensure(&project, true, task_id)? {
                (NotificationLevel::Info, "正在重建 Dubbo 索引")
            } else if cache.index.state() == State::Partial {
                (NotificationLevel::Warning, "Dubbo 索引不完整")
            } else {
                (NotificationLevel::Info, "Dubbo 索引已更新")
            };
            return outcome(level, message);
        }
        let editor = ctx.editor().ok_or("请打开 Java 文件")?;
        let path = editor.path();
        let local = relative(&root, &path).ok_or("请选择当前项目内的 Java 文件")?;
        let doc = editor.document()?;
        let parsed = parse(&doc.text);
        let mut anchors = Vec::new();
        if let Some(value) = argument {
            let arg = parse_arg(value, &local)?;
            if arg.text_hash != fingerprint(&doc.text) {
                return Err("文档已变化，请重新点击".into());
            }
            let on_line: Vec<_> = parsed
                .anchors
                .iter()
                .filter(|a| a.role.is_some() && a.start.line == arg.line)
                .collect();
            if !on_line
                .iter()
                .any(|a| a.role == Some(arg.role) && identity(a) == arg.identity)
            {
                return Err("声明已变化，请重新点击".into());
            }
            let expanded: Vec<_> = parsed
                .anchors
                .iter()
                .filter(|b| {
                    b.role.is_some()
                        && (b.start.line == arg.line || on_line.iter().any(|a| same_identity(a, b)))
                })
                .collect();
            anchors.extend(merge_declarations(expanded));
        } else {
            let pos = editor
                .selections()?
                .first()
                .ok_or("请定位到服务声明")?
                .start;
            let selected: Vec<_> = parsed
                .anchors
                .iter()
                .filter(|a| a.start <= pos && pos <= a.end)
                .collect();
            let expanded: Vec<_> = parsed
                .anchors
                .iter()
                .filter(|b| selected.iter().any(|a| same_identity(a, b)))
                .collect();
            anchors.extend(merge_declarations(expanded));
        }
        let source = match anchors.as_slice() {
            [] => {
                return outcome(
                    NotificationLevel::Warning,
                    "当前位置没有可识别的 Dubbo 声明或接口",
                );
            }
            [one] => one,
            _ => {
                let Some(index) = choose(
                    "选择声明",
                    anchors
                        .iter()
                        .map(|a| (a.name.clone(), a.interfaces.join(", ")))
                        .collect(),
                )?
                else {
                    return Ok(None);
                };
                &anchors[index]
            }
        };
        let wanted = match (id, source.role) {
            ("find-providers", None | Some(Role::Consumer))
            | ("navigate", Some(Role::Consumer)) => Role::Provider,
            ("find-consumers", None | Some(Role::Provider))
            | ("navigate", Some(Role::Provider)) => Role::Consumer,
            ("navigate", None) => {
                let Some(direction) = choose(
                    "选择导航方向",
                    vec![
                        ("查找提供者".into(), source.name.clone()),
                        ("查找消费者".into(), source.name.clone()),
                    ],
                )?
                else {
                    return Ok(None);
                };
                if direction == 0 {
                    Role::Provider
                } else {
                    Role::Consumer
                }
            }
            _ => {
                return outcome(
                    NotificationLevel::Warning,
                    "请在对应的提供者、消费者或接口声明上执行命令",
                );
            }
        };
        let fqn = match source.interfaces.as_slice() {
            [] => {
                return outcome(
                    NotificationLevel::Warning,
                    "无法确定服务接口，请检查接口声明及导入",
                );
            }
            [one] => one,
            many => {
                let Some(index) = choose(
                    "服务接口不明确，请选择查询范围",
                    many.iter()
                        .map(|s| (s.clone(), "候选：多个接口或属性冲突".into()))
                        .collect(),
                )?
                else {
                    return Ok(None);
                };
                &many[index]
            }
        };
        if !cache.ensure(&project, false, task_id)? {
            return outcome(
                NotificationLevel::Info,
                "正在分批建立索引，完成后请再次点击",
            );
        }
        let generation = project.generation()?;
        let state = cache.index.state();
        let snap = cache.index.lookup(generation).ok_or("项目已变化，请重试")?;
        let mut targets: BTreeMap<String, (&str, Anchor, Confidence)> = BTreeMap::new();
        let mut same = false;
        for (file, entries) in &snap.entries {
            let file = file.as_str();
            for target in merge_declarations(entries.iter()) {
                if target.role == Some(wanted) && target.interfaces.contains(fqn) {
                    same = true;
                }
                if let Some(conf) = match_target(source, &target, fqn, wanted) {
                    // Stacked annotations on one declaration share the name position.
                    let key = format!("{file}:{:010}:{:010}", target.at.line, target.at.character);
                    match targets.entry(key) {
                        std::collections::btree_map::Entry::Occupied(mut entry) => {
                            let (_, _, existing) = entry.get_mut();
                            *existing = (*existing).combine(conf);
                        }
                        std::collections::btree_map::Entry::Vacant(entry) => {
                            entry.insert((file, target, conf));
                        }
                    }
                }
            }
        }
        let mut complete = !parsed.incomplete && state == State::Ready;
        if complete {
            match snap.verify(&project) {
                Ok(Some(true)) => {}
                Err(err) => {
                    cache.index.invalidate();
                    return Err(err);
                }
                Ok(Some(false)) => {
                    cache.index.invalidate();
                    return outcome(
                        NotificationLevel::Warning,
                        "项目源码发生变化，索引已失效，请再次导航。",
                    );
                }
                Ok(None) => complete = false,
            }
        }
        let current = || -> Result<bool, Error> {
            let e = ctx.editor().ok_or(Error::Cancelled)?;
            Ok(e.path() == path
                && e.document()?.text == doc.text
                && project.generation()? == generation
                && ctx.project().ok_or(Error::Cancelled)?.root()? == root)
        };
        let valid = |file: &str, a: &Anchor| -> Result<bool, Error> {
            let src = if file == local {
                doc.text.clone()
            } else {
                project.read_file(file)?
            };
            let parsed = parse(&src);
            Ok(
                merge_declarations(parsed.anchors.iter().filter(|a| a.role.is_some()))
                    .iter()
                    .any(|b| a == b),
            )
        };
        let target_valid = if targets.len() == 1 {
            let (file, a, _) = targets.values().next().expect("one target");
            match valid(file, a) {
                Ok(true) => true,
                result => {
                    cache.index.invalidate();
                    result?;
                    return outcome(NotificationLevel::Warning, "目标源码已变化，请重新导航");
                }
            }
        } else {
            false
        };
        let context_valid = current()?;
        let checks = Checks {
            fresh: project.generation()? == generation,
            complete,
            source_valid: context_valid,
            target_valid,
            request_current: context_valid,
        };
        let decision = navigation::decide(
            state,
            checks,
            targets.iter().map(|(k, (_, _, c))| (k.as_str(), *c)),
        );
        let selected = match decision {
            Decision::Missing => {
                return outcome(
                    NotificationLevel::Warning,
                    if same {
                        "发现同接口声明，但分组或版本不匹配"
                    } else {
                        "当前项目未找到匹配源码，服务可能在其他仓库或依赖中"
                    },
                );
            }
            Decision::Incomplete => {
                return outcome(
                    NotificationLevel::Warning,
                    "索引不完整或源码变化，请重新索引",
                );
            }
            Decision::Stop | Decision::Refresh => return Err("导航上下文已变化，请重试".into()),
            Decision::Open(key) => key,
            Decision::Pick(rows) | Decision::PickIncomplete(rows) => {
                let title = if complete {
                    "选择 Dubbo 目标"
                } else {
                    "索引不完整，可能还有其他目标"
                };
                let items = rows
                    .iter()
                    .map(|(key, conf)| {
                        let (file, a, _) = &targets[*key];
                        let level = match conf {
                            Confidence::Exact => "精确".to_owned(),
                            Confidence::Candidate(r) => {
                                format!("候选：{}", r.labels().collect::<Vec<_>>().join("、"))
                            }
                        };
                        (
                            format!("{} · {level}", a.name),
                            format!(
                                "{fqn} · group={} version={} · {file}:{}",
                                a.group.as_deref().unwrap_or("?"),
                                a.version.as_deref().unwrap_or("?"),
                                a.at.line + 1
                            ),
                        )
                    })
                    .collect();
                let Some(index) = choose(title, items)? else {
                    return Ok(None);
                };
                rows[index].0
            }
        };
        let (file, expected, _) = &targets[selected];
        let relocated = match locate_target(&project, &local, &doc.text, file, expected) {
            Ok(Some(anchor)) => anchor,
            Ok(None) => {
                cache.index.invalidate();
                return Err("源码或编辑器已变化，已取消跳转".into());
            }
            Err(err) => {
                cache.index.invalidate();
                return Err(err);
            }
        };
        match current() {
            Ok(true) => {}
            Ok(false) => {
                cache.index.invalidate();
                return Err("源码或编辑器已变化，已取消跳转".into());
            }
            Err(err) => {
                cache.index.invalidate();
                return Err(err);
            }
        }
        host::open_location(file, relocated.at.line, relocated.at.character)?;
        Ok(None)
    }
}
