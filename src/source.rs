//! Bounded Java declaration scanner. Offsets are bytes internally; the SDK uses UTF-16.
use crate::java::{self, Explicit, Interfaces, Role};
use crate::navigation::{Attribute, Service};
use openidea_plugin::{Position, text};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    pub role: Option<Role>,
    pub name: String,
    pub interfaces: Vec<String>,
    pub inferred: bool,
    pub group: Option<String>,
    pub version: Option<String>,
    pub start: Position,
    pub at: Position,
    pub end: Position,
}

impl Anchor {
    pub fn service<'a>(&'a self, fqn: &'a str, role: Role) -> Service<'a> {
        let attr =
            |s: &'a Option<String>| s.as_deref().map_or(Attribute::Unknown, Attribute::Verified);
        Service {
            role,
            fqn,
            inferred: self.inferred,
            group: attr(&self.group),
            version: attr(&self.version),
        }
    }
}

#[derive(Default, Debug)]
pub struct Parsed {
    pub anchors: Vec<Anchor>,
    pub incomplete: bool,
}

#[derive(Clone, Copy)]
struct Token<'a> {
    word: &'a str,
    offset: usize,
    close: usize,
}

fn lex(src: &str) -> Option<Vec<Token<'_>>> {
    let mut tokens: Vec<Token> = Vec::new();
    let mut stack = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        let c = rest.chars().next()?;
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        if rest.starts_with("//") {
            i += rest.find(['\r', '\n']).unwrap_or(rest.len());
            continue;
        }
        if let Some(body) = rest.strip_prefix("/*") {
            i += 4 + body.find("*/")?;
            continue;
        }
        let offset = i;
        i += c.len_utf8();
        if matches!(c, '\'' | '"') {
            let quote = if rest.starts_with("\"\"\"") {
                i += 2;
                "\"\"\""
            } else {
                &rest[..1]
            };
            while !src[i..].starts_with(quote) {
                let ch = src[i..].chars().next()?;
                if quote.len() == 1 && matches!(ch, '\r' | '\n') {
                    return None;
                }
                i += ch.len_utf8();
                if ch == '\\' {
                    let escaped = src[i..].chars().next()?;
                    if quote.len() == 1 && matches!(escaped, '\r' | '\n') {
                        return None;
                    }
                    i += escaped.len_utf8();
                }
            }
            i += quote.len();
        } else if ident(c) {
            i += src[i..].find(|ch| !ident(ch)).unwrap_or(src.len() - i);
        } else if matches!(c, '(' | '[' | '{') {
            stack.push((tokens.len(), c));
        } else if matches!(c, ')' | ']' | '}') {
            let (open, l) = stack.pop()?;
            if !matches!((l, c), ('(', ')') | ('[', ']') | ('{', '}')) {
                return None;
            }
            tokens[open].close = tokens.len();
        }
        if tokens.len() >= 100_000 {
            return None;
        }
        tokens.push(Token {
            word: &src[offset..i],
            offset,
            close: tokens.len(),
        });
    }
    stack.is_empty().then_some(tokens)
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn type_decl<'a>(ts: &[Token<'a>], i: usize) -> Option<&'a str> {
    let kind = word(ts, i);
    if !matches!(kind, "class" | "interface" | "record" | "enum")
        || (i > 0 && word(ts, i - 1) == ".")
    {
        return None;
    }
    let name = word(ts, i + 1);
    if !java::identifier(name) {
        return None;
    }
    if kind == "record" {
        // `record` is a restricted identifier; require a record header before treating it as a type.
        let mut j = i + 2;
        skip_angle(ts, &mut j)?;
        if word(ts, j) != "(" {
            return None;
        }
    }
    Some(name)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Brace {
    Type,
    Anonymous,
    Block,
}

fn skip_generic_back(ts: &[Token], j: &mut usize) -> bool {
    let mut angle = 0usize;
    loop {
        match word(ts, *j) {
            ">" => angle += 1,
            "<" => {
                angle = angle.saturating_sub(1);
                if angle == 0 {
                    break;
                }
            }
            _ => {}
        }
        if *j == 0 {
            return false;
        }
        *j -= 1;
    }
    if *j == 0 {
        return false;
    }
    *j -= 1;
    true
}

fn strip_left_annotations(ts: &[Token], end: &mut usize) -> bool {
    while let Some(at) = annotation_start(ts, *end) {
        if at == 0 {
            return false;
        }
        *end = at;
    }
    true
}

fn anonymous_body(ts: &[Token], brace: usize) -> bool {
    if brace == 0 || word(ts, brace - 1) != ")" {
        return false;
    }
    let mut i = brace - 1;
    let mut depth = 0usize;
    loop {
        match word(ts, i) {
            ")" => depth += 1,
            "(" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        if i == 0 {
            return false;
        }
        i -= 1;
    }
    if i == 0 {
        return false;
    }
    let mut j = i - 1;
    loop {
        if word(ts, j) == ">" && !skip_generic_back(ts, &mut j) {
            return false;
        }
        let segment = j;
        if !java::identifier(word(ts, segment)) {
            return false;
        }
        let mut end = segment;
        if !strip_left_annotations(ts, &mut end) || end == 0 {
            return false;
        }
        j = end - 1;
        match word(ts, j) {
            "new" => return true,
            "." => {
                if j == 0 {
                    return false;
                }
                j -= 1;
            }
            _ => return false,
        }
    }
}

fn annotation_start(ts: &[Token], end: usize) -> Option<usize> {
    if end == 0 {
        return None;
    }
    let mut p = end;
    if word(ts, p - 1) == ")" {
        let mut depth = 0i32;
        loop {
            if p == 0 {
                return None;
            }
            p -= 1;
            match word(ts, p) {
                ")" => depth += 1,
                "(" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        if p == 0 {
            return None;
        }
    }
    let last = p - 1;
    if !ts.get(last).is_some_and(|t| t.word.starts_with(ident)) {
        return None;
    }
    let mut q = last;
    while q >= 2
        && word(ts, q - 1) == "."
        && ts.get(q - 2).is_some_and(|t| t.word.starts_with(ident))
    {
        q -= 2;
    }
    (q > 0 && word(ts, q - 1) == "@").then_some(q - 1)
}

fn declaration_start(ts: &[Token], mut k: usize) -> usize {
    loop {
        if k == 0 {
            return 0;
        }
        let prev = k - 1;
        let w = word(ts, prev);
        if w == "sealed" && prev >= 2 && word(ts, prev - 1) == "-" && word(ts, prev - 2) == "non" {
            k = prev - 2;
            continue;
        }
        if matches!(
            w,
            "public"
                | "private"
                | "protected"
                | "static"
                | "final"
                | "abstract"
                | "strictfp"
                | "sealed"
        ) {
            k = prev;
            continue;
        }
        if let Some(at) = annotation_start(ts, k) {
            k = at;
            continue;
        }
        return k;
    }
}
fn word<'a>(ts: &[Token<'a>], i: usize) -> &'a str {
    ts.get(i).map_or("", |t| t.word)
}
fn path(ts: &[Token], i: &mut usize) -> String {
    let mut name = String::new();
    while let Some(t) = ts.get(*i) {
        if !t.word.starts_with(ident) && t.word != "*" {
            break;
        }
        name.push_str(t.word);
        *i += 1;
        if word(ts, *i) != "." {
            break;
        }
        name.push('.');
        *i += 1;
    }
    name
}

#[derive(Default)]
struct Scope<'a> {
    package: String,
    imports: Vec<String>,
    static_imports: Vec<String>,
    local: Vec<&'a str>,
    top_level: Vec<&'a str>,
    nested: Vec<&'a str>,
    top_annotations: Vec<&'a str>,
}
impl Scope<'_> {
    fn wildcard(&self) -> bool {
        self.imports.iter().any(|p| {
            p.ends_with(".*")
                && !matches!(
                    p.as_str(),
                    "org.apache.dubbo.config.annotation.*"
                        | "com.alibaba.dubbo.config.annotation.*"
                )
        })
    }

    fn resolve(&self, name: &str) -> Option<String> {
        if let Some((head, _)) = name.split_once('.') {
            if self.static_imports.iter().any(|s| s == head) {
                return None;
            }
            let mut matches = self
                .imports
                .iter()
                .filter(|p| p.rsplit('.').next() == Some(head));
            if let Some(first) = matches.next() {
                let resolved = format!("{first}{}", &name[head.len()..]);
                return (matches.all(|x| x == first)
                    && !self.local.contains(&head)
                    && java::qualified(&resolved))
                .then_some(resolved);
            }
            if self.top_level.contains(&head)
                && !self.nested.contains(&head)
                && !self.package.is_empty()
            {
                let resolved = format!("{}.{name}", self.package);
                return java::qualified(&resolved).then_some(resolved);
            }
            let package_like = head.chars().next().is_some_and(char::is_lowercase);
            if !package_like || self.local.contains(&head) {
                return None;
            }
            return java::qualified(name).then(|| name.to_owned());
        }
        if name.is_empty() || !java::identifier(name) {
            return None;
        }
        if self.static_imports.iter().any(|s| s == name) {
            return None;
        }
        let mut matches = self
            .imports
            .iter()
            .filter(|p| p.rsplit('.').next() == Some(name));
        if let Some(first) = matches.next() {
            return (matches.all(|x| x == first) && !self.local.contains(&name))
                .then(|| first.clone());
        }
        if self.top_level.contains(&name)
            && !self.nested.contains(&name)
            && !self.package.is_empty()
        {
            return Some(format!("{}.{name}", self.package));
        }
        if self.package.is_empty() || self.wildcard() || self.nested.contains(&name) {
            return None;
        }
        Some(format!("{}.{name}", self.package))
    }
}

type Args<'a> = BTreeMap<&'a str, String>;
fn arguments<'a>(ts: &[Token<'a>], start: usize) -> Option<Args<'a>> {
    let mut args = Args::new();
    if word(ts, start) != "(" {
        return Some(args);
    }
    let mut i = start + 1;
    let end = ts[start].close;
    while i < end {
        let key = ts[i].word;
        if word(ts, i + 1) != "=" {
            return None;
        }
        i += 2;
        let mut value = String::new();
        while i < end && ts[i].word != "," {
            value.push_str(ts[i].word);
            i = ts[i].close + 1;
        }
        if value.is_empty() || args.insert(key, value).is_some() {
            return None;
        }
        i += 1;
    }
    Some(args)
}
fn literal(s: &str) -> Option<&str> {
    s.strip_prefix('"')?
        .strip_suffix('"')
        .filter(|v| !v.contains(['"', '\\']) && !v.trim().is_empty())
}

fn skip_modifiers(ts: &[Token], mut i: usize) -> usize {
    loop {
        match word(ts, i) {
            "public" | "private" | "protected" | "static" | "final" | "volatile" | "transient"
            | "abstract" | "strictfp" | "synchronized" | "sealed" | "default" | "native" => i += 1,
            "non" if word(ts, i + 1) == "-" && word(ts, i + 2) == "sealed" => i += 3,
            "@" => {
                i += 1;
                path(ts, &mut i);
                if word(ts, i) == "(" {
                    i = ts[i].close + 1;
                }
            }
            _ => return i,
        }
    }
}
fn skip_angle(ts: &[Token], i: &mut usize) -> Option<()> {
    if word(ts, *i) != "<" {
        return Some(());
    }
    let mut depth = 0isize;
    loop {
        let t = ts.get(*i)?;
        match t.word {
            "<" => {
                depth += 1;
                *i += 1;
            }
            ">" => {
                depth -= 1;
                *i += 1;
                if depth == 0 {
                    return Some(());
                }
            }
            "(" | "[" => *i = t.close + 1,
            ";" | "{" => return None,
            _ => *i += 1,
        }
    }
}
fn type_annotations(ts: &[Token], i: &mut usize) {
    while word(ts, *i) == "@" {
        *i += 1;
        path(ts, i);
        if word(ts, *i) == "(" {
            *i = ts[*i].close + 1;
        }
    }
}
fn type_name(ts: &[Token], i: &mut usize) -> Option<String> {
    type_annotations(ts, i);
    let token = ts.get(*i)?;
    if !token.word.starts_with(ident) {
        return None;
    }
    let mut name = token.word.to_owned();
    *i += 1;
    skip_angle(ts, i)?;
    while word(ts, *i) == "." {
        *i += 1;
        type_annotations(ts, i);
        let token = ts.get(*i)?;
        if !token.word.starts_with(ident) {
            return None;
        }
        name.push('.');
        name.push_str(token.word);
        *i += 1;
        skip_angle(ts, i)?;
    }
    Some(name)
}

fn body_brace(ts: &[Token], start: usize) -> Option<usize> {
    let mut i = start;
    while let Some(t) = ts.get(i) {
        match t.word {
            ";" => return None,
            "(" | "[" => i = t.close + 1,
            "{" => return Some(i),
            _ => i += 1,
        }
    }
    None
}

enum FieldEnd {
    Semicolon(usize),
    ParameterList,
    Truncated,
}

fn field_end(ts: &[Token], start: usize) -> FieldEnd {
    let mut i = start;
    while let Some(t) = ts.get(i) {
        match t.word {
            ";" => return FieldEnd::Semicolon(i),
            ")" => return FieldEnd::ParameterList,
            _ => i = t.close + 1,
        }
    }
    FieldEnd::Truncated
}

fn declaration(
    src: &str,
    ts: &[Token],
    scope: &Scope,
    start: usize,
    after: usize,
    role: Role,
) -> Option<Anchor> {
    let args = arguments(ts, after)?;
    let mut i = skip_modifiers(
        ts,
        if word(ts, after) == "(" {
            ts[after].close + 1
        } else {
            after
        },
    );
    let mut direct = Vec::new();
    let name;
    let mut inferred = false;
    if role == Role::Provider {
        if word(ts, i) != "class" {
            return None;
        }
        i += 1;
        name = i;
        type_name(ts, &mut i)?;
        if word(ts, i) == "extends" {
            i += 1;
            type_name(ts, &mut i)?;
        }
        if word(ts, i) == "implements" {
            loop {
                i += 1;
                direct.push(type_name(ts, &mut i)?);
                if word(ts, i) != "," {
                    break;
                }
            }
        }
        if word(ts, i) == "permits" {
            loop {
                i += 1;
                type_name(ts, &mut i)?;
                if word(ts, i) != "," {
                    break;
                }
            }
        }
        if word(ts, i) != "{" {
            return None;
        }
        i = ts[i].close;
    } else {
        let ty = type_name(ts, &mut i)?;
        name = i;
        i += 1;
        if word(ts, i) == "(" {
            let end = ts[i].close;
            let setter = || {
                ts.get(name)
                    .and_then(|t| t.word.strip_prefix("set"))
                    .is_some_and(|rest| rest.chars().next().is_some_and(char::is_uppercase))
            };
            if ty != "void" || !setter() {
                return None;
            }
            i = skip_modifiers(ts, i + 1);
            direct.push(type_name(ts, &mut i)?);
            if i + 1 != end || !java::identifier(word(ts, i)) {
                return None;
            }
            i = end;
        } else {
            let term = word(ts, i);
            if !matches!(term, ";" | "=" | "," | ")") {
                return None;
            }
            inferred = matches!(term, "," | ")");
            direct.push(ty);
            if term != ")" {
                match field_end(ts, i) {
                    FieldEnd::Semicolon(end) => i = end,
                    FieldEnd::ParameterList if term == "," => {}
                    _ => return None,
                }
            }
        }
    }
    if !java::identifier(word(ts, name)) {
        return None;
    }
    let class_attr = args
        .get("interfaceClass")
        .filter(|s| s.as_str() != "void.class");
    let class = class_attr.map(|s| s.strip_suffix(".class").and_then(|n| scope.resolve(n)));
    let class = match &class {
        None => Explicit::Absent,
        Some(Some(v)) => Explicit::Resolved(v),
        _ => Explicit::Unresolved,
    };
    let explicit = match args.get("interfaceName") {
        None => Explicit::Absent,
        Some(v) if v == "\"\"" => Explicit::Absent,
        Some(v) => literal(v).map_or(Explicit::Unresolved, Explicit::Resolved),
    };
    let names: Vec<_> = direct
        .iter()
        .map(|n| scope.resolve(n).unwrap_or_default())
        .collect();
    let refs: Vec<_> = names.iter().map(String::as_str).collect();
    if class == Explicit::Absent && explicit == Explicit::Absent {
        inferred |= role == Role::Provider
            || direct.iter().any(|s| {
                !s.contains('.')
                    && !scope
                        .imports
                        .iter()
                        .any(|p| p.rsplit('.').next() == Some(s))
            });
    }
    let generic = |s: &str| {
        matches!(
            s,
            "org.apache.dubbo.rpc.service.GenericService"
                | "com.alibaba.dubbo.rpc.service.GenericService"
        )
    };
    let mut interfaces = match java::interfaces(class, explicit, &refs, true) {
        Interfaces::Known(v) => vec![v.to_owned()],
        Interfaces::Choose(v) => {
            inferred = true;
            v.into_iter().map(String::from).collect()
        }
        Interfaces::Unknown => vec![],
    };
    interfaces.retain(|s| !generic(s));
    if let [selected] = interfaces.as_slice() {
        let conflicting = names.iter().any(|s| {
            !matches!(s.as_str(), "java.io.Serializable" | "java.lang.Cloneable") && !generic(s)
        });
        inferred |= !names.contains(selected) && conflicting;
    }
    let attr = |k: &str| args.get(k).and_then(|v| literal(v)).map(String::from);
    Some(Anchor {
        role: Some(role),
        name: ts.get(name)?.word.to_string(),
        interfaces,
        inferred,
        group: attr("group"),
        version: attr("version"),
        start: text::position(src, ts[start].offset),
        at: text::position(src, ts[name].offset),
        end: text::position(src, ts.get(i)?.offset),
    })
}

pub fn parse(src: &str) -> Parsed {
    let failed = || Parsed {
        incomplete: true,
        ..Parsed::default()
    };
    if src.len() > 1_048_576 || src.contains("\\u") {
        return failed();
    }
    let Some(ts) = lex(src) else { return failed() };
    let mut scope = Scope::default();
    let mut type_depth = 0usize;
    for (i, t) in ts.iter().enumerate() {
        if t.word == "{" {
            type_depth += 1;
        } else if t.word == "}" {
            type_depth = type_depth.saturating_sub(1);
        }
        match t.word {
            "package" => scope.package = path(&ts, &mut (i + 1)),
            // Static imports may name fields or methods; treating them as type
            // imports can shadow the real annotation or interface type. Keep
            // single static names only as guards against same-package fallback.
            "import" if word(&ts, i + 1) == "static" => {
                let mut j = i + 2;
                let target = path(&ts, &mut j);
                if !target.ends_with(".*")
                    && let Some((_, name)) = target.rsplit_once('.')
                {
                    scope.static_imports.push(name.to_owned());
                }
            }
            "import" => scope.imports.push(path(&ts, &mut (i + 1))),
            _ => {
                if let Some(name) = type_decl(&ts, i) {
                    scope.local.push(name);
                    if type_depth > 0 {
                        scope.nested.push(name);
                    } else {
                        scope.top_level.push(name);
                        if t.word == "interface" && i > 0 && word(&ts, i - 1) == "@" {
                            scope.top_annotations.push(name);
                        }
                    }
                }
            }
        }
    }
    let imports: Vec<_> = scope.imports.iter().map(String::as_str).collect();
    let mut out = Parsed::default();
    let mut braces: Vec<Brace> = Vec::new();
    let mut type_names: Vec<Option<&str>> = Vec::new();
    // True while the matching brace is an enum body that is still in its
    // constant list, where a top-level `{` introduces an anonymous constant body.
    let mut enum_phase: Vec<bool> = Vec::new();
    let mut pending_type: Option<&str> = None;
    let mut pending_is_enum = false;
    let mut group_depth = 0usize;
    let mut parens: Vec<usize> = Vec::new();
    for (i, t) in ts.iter().enumerate() {
        let decl = type_decl(&ts, i);
        match t.word {
            "(" => {
                group_depth += 1;
                parens.push(i);
            }
            "[" => group_depth += 1,
            ")" => {
                group_depth = group_depth.saturating_sub(1);
                parens.pop();
            }
            "]" => group_depth = group_depth.saturating_sub(1),
            "{" => {
                let (kind, is_enum) = if group_depth == 0 {
                    let kind = pending_type.take();
                    let is_enum = kind.is_some() && pending_is_enum;
                    pending_is_enum = false;
                    (kind, is_enum)
                } else {
                    (None, false)
                };
                let enum_constant = group_depth == 0
                    && kind.is_none()
                    && braces.last() == Some(&Brace::Type)
                    && enum_phase.last() == Some(&true);
                braces.push(if kind.is_some() {
                    Brace::Type
                } else if enum_constant || anonymous_body(&ts, i) {
                    Brace::Anonymous
                } else {
                    Brace::Block
                });
                type_names.push(kind);
                enum_phase.push(is_enum);
            }
            "}" => {
                braces.pop();
                type_names.pop();
                enum_phase.pop();
                if group_depth == 0 {
                    pending_type = None;
                    pending_is_enum = false;
                }
            }
            ";" => {
                pending_type = None;
                pending_is_enum = false;
                if group_depth == 0
                    && braces.last() == Some(&Brace::Type)
                    && let Some(phase) = enum_phase.last_mut()
                    && *phase
                {
                    *phase = false;
                }
            }
            _ => {
                if let Some(name) = decl {
                    pending_type = Some(name);
                    pending_is_enum = t.word == "enum";
                }
            }
        }
        if out.anchors.len() >= 256 {
            out.incomplete = true;
            break;
        }
        // Nested member interfaces use their enclosing named types; never alias a top-level namesake.
        if t.word == "interface"
            && (i == 0 || word(&ts, i - 1) != "@")
            && !scope.package.is_empty()
            && braces.iter().all(|b| *b == Brace::Type)
            && type_names.iter().all(Option::is_some)
            && let Some(name) = decl
        {
            let Some(brace) = body_brace(&ts, i) else {
                continue;
            };
            let mut fqn = scope.package.clone();
            for enclosing in type_names.iter().flatten() {
                fqn.push('.');
                fqn.push_str(enclosing);
            }
            fqn.push('.');
            fqn.push_str(name);
            out.anchors.push(Anchor {
                role: None,
                name: name.into(),
                interfaces: vec![fqn],
                inferred: false,
                group: None,
                version: None,
                start: text::position(src, ts[declaration_start(&ts, i)].offset),
                at: text::position(src, ts[i + 1].offset),
                end: text::position(src, ts[ts[brace].close].offset),
            });
        }
        if t.word != "@" {
            continue;
        }
        let mut j = i + 1;
        let n = path(&ts, &mut j);
        let shadowed = scope.local.contains(&n.as_str());
        let local_annotation = shadowed && scope.top_annotations.contains(&n.as_str());
        let Some(role) = java::annotation(&n, &imports, shadowed) else {
            if matches!(
                n.as_str(),
                "DubboReference" | "DubboService" | "Service" | "Reference"
            ) && java::unresolved_dubbo_annotation(&n, &imports, local_annotation)
            {
                out.incomplete = true;
            }
            continue;
        };
        // Dubbo injection annotations are only valid on type members and their parameters,
        // not on local variables inside method/initializer blocks or lambda parameters.
        // Fields of local and anonymous classes are members again even when an outer block
        // encloses them.
        let lambda_parameter = parens.last().is_some_and(|open| {
            let close = ts[*open].close;
            word(&ts, close + 1) == "-" && word(&ts, close + 2) == ">"
        });
        if braces.last().is_some_and(|b| *b == Brace::Block) || lambda_parameter {
            continue;
        }
        if let Some(a) = declaration(src, &ts, &scope, i, j, role) {
            out.incomplete |= a.interfaces.is_empty();
            out.anchors.push(a);
        } else {
            out.incomplete = true;
        }
    }
    out
}
