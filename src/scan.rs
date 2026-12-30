use crate::{
    index::{Build, BuildError, Index, PartialReason, State},
    source::{Anchor, parse},
};
use openidea_plugin::{Error, Project, Task, TextQuery, host};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Snapshot {
    pub entries: BTreeMap<String, Vec<Anchor>>,
    files: BTreeMap<String, u64>,
}

pub fn fingerprint(s: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    s.hash(&mut hash);
    hash.finish()
}

pub fn relative(root: &str, path: &str) -> Option<String> {
    let root = root.replace('\\', "/");
    let path = path.replace('\\', "/");
    let rel = if path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') {
        path.strip_prefix(root.trim_end_matches('/'))?
            .strip_prefix('/')?
    } else {
        &path
    };
    (rel.ends_with(".java")
        && !rel.contains(':')
        && !rel.chars().any(char::is_control)
        && !rel.split('/').any(|s| matches!(s, "" | ".." | ".")))
    .then(|| rel.to_owned())
}

fn candidates(project: &Project) -> Result<(BTreeSet<String>, bool), Error> {
    let root = project.root()?;
    let query = TextQuery {
        pattern: r"\bdubbo\b|@\s*Dubbo(Service|Reference)\b".into(),
        regex: true,
        case_sensitive: true,
        include: vec!["**/*.java".into()],
        ..Default::default()
    };
    let result = project.search_text(&query, 10_000)?;
    let mut limited = result.limit_hit || result.matches.len() >= 10_000;
    let mut paths = BTreeSet::new();
    for m in result.matches {
        if let Some(path) = relative(&root, &m.location.path) {
            paths.insert(path);
        } else {
            limited = true;
        }
    }
    Ok((paths, limited))
}

impl Snapshot {
    /// Recheck unsaved files as well as additions before a direct jump. Bound synchronous work.
    pub fn verify(&self, project: &Project) -> Result<Option<bool>, Error> {
        let (paths, limited) = candidates(project)?;
        if limited || paths.iter().ne(self.files.keys()) {
            return Ok(Some(false));
        }
        if self.files.len() > 30 {
            return Ok(None);
        }
        for (path, hash) in &self.files {
            if fingerprint(&project.read_file(path)?) != *hash {
                return Ok(Some(false));
            }
        }
        Ok(Some(true))
    }
}

struct Job {
    id: String,
    token: Build,
    generation: u64,
    task: Task,
    pending: BTreeSet<String>,
    total: u32,
    reasons: Vec<PartialReason>,
    draft: Snapshot,
}

#[derive(Default)]
pub struct Cache {
    pub index: Index<Snapshot>,
    job: Option<Job>,
}

impl Cache {
    pub fn timer(&self) -> Option<&str> {
        self.job.as_ref().map(|j| j.id.as_str())
    }

    pub fn ensure(&mut self, project: &Project, force: bool, id: String) -> Result<bool, Error> {
        let generation = project.generation()?;
        if !force && self.index.lookup(generation).is_some() {
            return Ok(true);
        }
        if !force
            && self
                .job
                .as_ref()
                .is_some_and(|j| j.generation == generation && !j.task.is_cancelled())
        {
            return Ok(false);
        }
        if let Some(old) = self.job.take() {
            host::cancel_schedule(&old.id);
        }
        self.index.invalidate();
        let task = host::begin_detached_task(&id, "建立 Dubbo 服务索引")?;
        let (pending, limited) = candidates(project)?;
        let (token, _) = self.index.start(generation, true);
        self.job = Some(Job {
            id,
            token,
            generation,
            task,
            total: pending.len() as u32,
            pending,
            reasons: if limited {
                vec![PartialReason::SearchLimit]
            } else {
                Vec::new()
            },
            draft: Snapshot::default(),
        });
        self.step(project)
    }

    pub fn step(&mut self, project: &Project) -> Result<bool, Error> {
        let Some(mut j) = self.job.take() else {
            return Err(Error::Cancelled);
        };
        let start = host::call_budget().interrupt_ms;
        let result = (|| {
            if project.generation()? != j.generation {
                return Err("项目已变化，请重新查询".into());
            }
            for _ in 0..30 {
                if j.task.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                let Some(path) = j.pending.pop_first() else {
                    break;
                };
                match project.read_file(&path) {
                    Ok(src) => {
                        let parsed = parse(&src);
                        if parsed.incomplete {
                            j.reasons.push(PartialReason::ParseFailed);
                        }
                        j.draft.files.insert(path.clone(), fingerprint(&src));
                        j.draft.entries.insert(
                            path,
                            parsed
                                .anchors
                                .into_iter()
                                .filter(|a| a.role.is_some())
                                .collect(),
                        );
                    }
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(_) => j.reasons.push(PartialReason::ReadFailed),
                }
                if start.saturating_sub(host::call_budget().interrupt_ms) >= 30 {
                    break;
                }
            }
            j.task
                .report(j.total - j.pending.len() as u32, Some(j.total), None);
            if j.task.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if project.generation()? != j.generation {
                return Err("项目已变化，请重新查询".into());
            }
            if !j.pending.is_empty() {
                host::schedule(&j.id, 250)?;
            }
            Ok(())
        })();
        if let Err(err) = result {
            self.index.cancel(&j.token);
            return Err(err);
        }
        if !j.pending.is_empty() {
            self.job = Some(j);
            return Ok(false);
        }
        let snapshot = if j.reasons.is_empty() {
            Ok(j.draft)
        } else {
            Err(BuildError::Incomplete(j.draft, j.reasons))
        };
        self.index.finish(&j.token, j.generation, snapshot);
        Ok(matches!(self.index.state(), State::Ready | State::Partial))
    }
}
