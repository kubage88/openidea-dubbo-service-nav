use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartialReason {
    SearchLimit,
    SearchSize,
    ReadFailed,
    ParseFailed,
    TypeLimit,
    FileLimit,
    AmbiguousType,
    DependencyUnresolved,
    Timeout,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct Build {
    identity: Rc<()>,
    generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Uninitialized,
    Building,
    Ready,
    Partial,
    Stale,
    Rebuilding,
    Failed,
    Cancelled,
}

/// One index per open project instance. Tokens are bound to that instance by identity.
pub struct Index<T> {
    active: Option<Build>,
    snapshot: Option<(u64, T)>,
    state: State,
    partial_reasons: Vec<PartialReason>,
}

impl<T> Default for Index<T> {
    fn default() -> Self {
        Self {
            active: None,
            snapshot: None,
            state: State::Uninitialized,
            partial_reasons: Vec::new(),
        }
    }
}

impl<T> Index<T> {
    pub fn state(&self) -> State {
        self.state
    }

    pub fn partial_reasons(&self) -> &[PartialReason] {
        if self.state == State::Partial {
            &self.partial_reasons
        } else {
            &[]
        }
    }

    /// The second value tells the scheduler whether to enqueue a new job.
    pub fn start(&mut self, generation: u64, force: bool) -> (Build, bool) {
        if !force
            && let Some(job) = &self.active
            && job.generation == generation
        {
            return (job.clone(), false);
        }
        let job = Build {
            identity: Rc::new(()),
            generation,
        };
        self.active = Some(job.clone());
        self.state = if self.snapshot.is_some() {
            State::Rebuilding
        } else {
            State::Building
        };
        (job, true)
    }

    fn owns(&self, job: &Build) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| Rc::ptr_eq(&active.identity, &job.identity))
    }

    pub fn invalidate(&mut self) {
        self.active = None;
        self.state = State::Stale;
    }

    pub fn cancel(&mut self, job: &Build) {
        if self.owns(job) {
            self.active = None;
            self.state = State::Cancelled;
        }
    }

    pub fn finish(&mut self, job: &Build, generation: u64, result: Result<T, BuildError<T>>) {
        if !self.owns(job) {
            return;
        }
        self.active = None;
        if generation != job.generation {
            self.invalidate();
            return;
        }
        self.partial_reasons.clear();
        match result {
            Ok(snapshot) => {
                self.snapshot = Some((generation, snapshot));
                self.state = State::Ready;
            }
            Err(BuildError::Incomplete(snapshot, mut reasons)) => {
                if reasons.is_empty() {
                    reasons.push(PartialReason::Unknown);
                }
                self.partial_reasons = reasons;
                self.snapshot = Some((generation, snapshot));
                self.state = State::Partial;
            }
            Err(BuildError::Failed) => self.state = State::Failed,
        }
    }

    pub fn lookup(&mut self, generation: u64) -> Option<&T> {
        // A later callback may still carry the generation captured before this lookup.
        if self
            .active
            .as_ref()
            .is_some_and(|job| job.generation != generation)
        {
            self.invalidate();
            return None;
        }
        if !matches!(self.state, State::Ready | State::Partial) {
            return None;
        }
        if self.snapshot.as_ref()?.0 != generation {
            self.invalidate();
            return None;
        }
        self.snapshot.as_ref().map(|(_, data)| data)
    }
}

pub enum BuildError<T> {
    Incomplete(T, Vec<PartialReason>),
    Failed,
}
