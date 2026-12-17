//! Live review model for the open repository, shared by the chrome, the panel and every file view.
//! It polls the event log (written by agents through the CLI or MCP server) and the git working
//! tree, so notes an agent adds appear within a second.

use crate::ask::{self, AgentCli, AskContext};
use crate::git::{self, ChangedFile, ReviewBase};
use gpui::{App, AppContext as _, Context, Entity, Task};
use reviewal_core::{
    schema::Severity,
    state::{Annotation, Status, Walkthrough},
    write::human_actor,
    Actor, ActorKind, EventStore, State,
};
use std::{
    collections::{HashMap, HashSet},
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

/// The event log's (modified time, length): cheap to read, changes on every append.
type StoreVersion = (Option<SystemTime>, u64);

const POLL: Duration = Duration::from_millis(700);
const RUN_POLL: Duration = Duration::from_millis(120);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepRef {
    pub walkthrough_id: String,
    pub index: usize,
}

/// Where a question was asked: a line range, and the walkthrough step it came from (if any).
#[derive(Clone, Debug)]
pub struct AskSeed {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub step: Option<String>,
}

/// What the agent's process has produced so far; written by its reader thread.
#[derive(Default)]
struct RunShared {
    output: String,
    child: Option<Child>,
    done: Option<Result<String, String>>,
}

/// An agent answering a question in a thread, keyed by the thread (annotation) id.
pub struct AskRun {
    pub agent: AgentCli,
    pub question: String,
    pub seed: AskSeed,
    pub started: Instant,
    /// What the agent has printed so far (Copilot and Claude stream their answer).
    pub output: String,
    pub error: Option<String>,
    shared: Arc<Mutex<RunShared>>,
    _task: Option<Task<()>>,
}

impl AskRun {
    pub fn running(&self) -> bool {
        self._task.is_some()
    }
}

impl Drop for AskRun {
    fn drop(&mut self) {
        // Stopping (or closing the window) kills the agent.
        if let Ok(mut shared) = self.shared.lock() {
            if let Some(child) = shared.child.as_mut() {
                let _ = child.kill();
            }
        }
    }
}

pub struct RepoReview {
    pub root: PathBuf,
    pub store: EventStore,
    pub state: Arc<State>,
    pub changed_files: Vec<ChangedFile>,
    pub current_step: Option<StepRef>,
    /// None: review uncommitted changes against HEAD (e.g. on the default branch itself).
    pub base: Option<ReviewBase>,
    /// Current branch (or short sha when detached), for the review bar.
    pub head_label: Option<String>,
    pub me: Actor,
    /// Bumped whenever notes or changed files change (cache key for views).
    pub generation: u64,
    /// Notes resolved in this session: shown as a slim "Resolved · Reopen" strip instead of vanishing.
    pub recently_resolved: HashSet<String>,
    /// A question is being written somewhere (its Ask is then the one filled control).
    pub composing: bool,
    /// Questions being answered right now (or that failed and can be retried), by thread id.
    pub asks: HashMap<String, AskRun>,
    version: StoreVersion,
    status_fingerprint: String,
    _poll: Task<()>,
}

impl RepoReview {
    /// The review model for the repository that contains `path`, if it is inside one.
    pub fn open(path: &Path, cx: &mut App) -> Option<Entity<RepoReview>> {
        let dir = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()?.to_path_buf()
        };
        let root = git::toplevel(&dir)?;
        let store = EventStore::for_repo(&root).ok()?;
        Some(cx.new(|cx| RepoReview::new(root, store, cx)))
    }

    fn new(root: PathBuf, store: EventStore, cx: &mut Context<Self>) -> Self {
        let me = human_actor(&root);
        let poll_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL).await;
            // git and file reads run on a background thread; only the result is applied here.
            let Ok(input) = this.update(cx, |this, _| this.poll_input()) else {
                break;
            };
            let snapshot = cx
                .background_executor()
                .spawn(async move { poll(input) })
                .await;
            if this
                .update(cx, |this, cx| {
                    if this.apply_poll(snapshot) {
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        });
        let mut this = Self {
            root,
            store,
            state: Arc::new(State::default()),
            changed_files: Vec::new(),
            current_step: None,
            base: None,
            head_label: None,
            me,
            generation: 0,
            recently_resolved: HashSet::new(),
            asks: HashMap::new(),
            composing: false,
            version: (None, u64::MAX),
            status_fingerprint: String::new(),
            _poll: poll_task,
        };
        this.reload();
        // Test hook for screenshots and UI review: preselect walkthrough step N (1-based).
        if let Some(n) = std::env::var("REVIEWAL_DEMO_STEP")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
        {
            if let Some(w) = this.walkthrough() {
                this.current_step = Some(StepRef {
                    walkthrough_id: w.id.clone(),
                    index: n.saturating_sub(1).min(w.steps.len().saturating_sub(1)),
                });
            }
        }
        this
    }

    fn poll_input(&self) -> PollInput {
        PollInput {
            root: self.root.clone(),
            store: self.store.clone(),
            version: self.version,
            walkthrough_from: self.walkthrough().map(|w| w.range.from.clone()),
            fingerprint: self.status_fingerprint.clone(),
        }
    }

    fn apply_poll(&mut self, p: PollResult) -> bool {
        let mut changed = false;
        if let Some((version, state)) = p.events {
            self.version = version;
            self.state = state;
            changed = true;
        }
        // A new walkthrough can change the base: let the next poll recompute git state.
        let from = self.walkthrough().map(|w| w.range.from.clone());
        if let Some(g) = p.git.filter(|g| g.walkthrough_from == from) {
            self.status_fingerprint = g.fingerprint;
            self.base = g.base;
            self.head_label = g.head_label;
            self.changed_files = g.files;
            changed = true;
        } else if changed {
            self.status_fingerprint.clear();
        }
        if changed {
            self.generation += 1;
        }
        changed
    }

    /// Re-read the event log and git state now. Synchronous: used right after the reviewer
    /// writes (resolve, ask), where the model must be current before the next frame.
    fn reload(&mut self) -> bool {
        let result = poll(self.poll_input());
        self.apply_poll(result)
    }

    /// The walkthrough to show: the most recent one that has steps.
    pub fn walkthrough(&self) -> Option<&Walkthrough> {
        self.state
            .walkthroughs
            .iter()
            .rev()
            .find(|w| !w.steps.is_empty())
    }

    pub fn current_index(&self) -> Option<usize> {
        let w = self.walkthrough()?;
        self.current_step
            .as_ref()
            .filter(|s| s.walkthrough_id == w.id)
            .map(|s| s.index)
    }

    pub fn open_annotations(&self) -> impl Iterator<Item = &Annotation> {
        self.state
            .annotations
            .iter()
            .filter(|a| a.status == Status::Open)
    }

    /// The commit a file's diff is taken against.
    pub fn against(&self) -> String {
        self.base
            .as_ref()
            .map(|b| b.sha.clone())
            .unwrap_or_else(|| "HEAD".into())
    }

    pub fn set_current_step(&mut self, step: Option<StepRef>, cx: &mut Context<Self>) {
        if self.current_step != step {
            self.current_step = step;
            cx.notify();
        }
    }

    pub fn resolve(&mut self, annotation_id: &str, cx: &mut Context<Self>) {
        match self.store.resolve(&self.me, annotation_id) {
            Ok(_) => {
                self.recently_resolved.insert(annotation_id.to_string());
            }
            Err(err) => log::error!("resolve failed: {err:#}"),
        }
        self.reload();
        cx.notify();
    }

    pub fn reopen(&mut self, annotation_id: &str, cx: &mut Context<Self>) {
        match self.store.reopen(&self.me, annotation_id) {
            Ok(_) => {
                self.recently_resolved.remove(annotation_id);
            }
            Err(err) => log::error!("reopen failed: {err:#}"),
        }
        self.reload();
        cx.notify();
    }

    pub fn set_composing(&mut self, composing: bool, cx: &mut Context<Self>) {
        if self.composing != composing {
            self.composing = composing;
            cx.notify();
        }
    }

    /// Ask `agent` a question about `seed`'s lines. With `thread`, it is a follow-up in that
    /// thread; otherwise the question starts a new thread anchored to the lines.
    pub fn ask(
        &mut self,
        seed: AskSeed,
        thread: Option<String>,
        question: String,
        agent: AgentCli,
        file_text: String,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let question = question.trim().to_string();
        if question.is_empty() {
            return None;
        }
        let result = match &thread {
            Some(id) => self
                .store
                .reply(&self.me, id, &question)
                .map(|_| id.clone()),
            None => reviewal_core::anchor::make_anchor(
                &seed.path,
                reviewal_core::anchor::Side::New,
                reviewal_core::schema::WORKTREE,
                seed.start_line,
                Some(seed.end_line),
                (None, None),
                &file_text,
            )
            .and_then(|anchor| {
                let id = reviewal_core::write::new_id("a");
                let body = reviewal_core::EventBody::AnnotationAdd {
                    annotation_id: id.clone(),
                    anchor,
                    range: None,
                    body: reviewal_core::redact::redact(&question),
                    severity: Severity::Info,
                    origin: None,
                };
                self.store
                    .append(&[reviewal_core::write::event(&self.me, body)])
                    .map(|_| id)
            }),
        };
        let id = match result {
            Ok(id) => id,
            Err(err) => {
                log::error!("could not save the question: {err:#}");
                return None;
            }
        };
        self.reload();
        self.start_run(id.clone(), seed, question, agent, file_text, cx);
        cx.notify();
        Some(id)
    }

    /// Run the agent again for the latest question in `thread`.
    pub fn retry(&mut self, thread: &str, cx: &mut Context<Self>) {
        let Some(mut run) = self.asks.remove(thread) else {
            return;
        };
        let text = std::fs::read_to_string(self.root.join(&run.seed.path)).unwrap_or_default();
        let (seed, question, agent) = (
            run.seed.clone(),
            std::mem::take(&mut run.question),
            run.agent.clone(),
        );
        drop(run);
        self.start_run(thread.to_string(), seed, question, agent, text, cx);
        cx.notify();
    }

    /// Stop the agent (dropping the run kills its process) and forget the run.
    pub fn stop(&mut self, thread: &str, cx: &mut Context<Self>) {
        if self.asks.remove(thread).is_some() {
            cx.notify();
        }
    }

    fn start_run(
        &mut self,
        thread: String,
        seed: AskSeed,
        question: String,
        agent: AgentCli,
        file_text: String,
        cx: &mut Context<Self>,
    ) {
        // Context for the prompt: the walkthrough, the base, and the thread so far (minus the question itself).
        let walkthrough = self
            .walkthrough()
            .map(|w| (w.title.clone(), byline(&w.actor).0));
        let base = self.base.as_ref().map(|b| (b.label.clone(), b.sha.clone()));
        let mut history: Vec<(String, String)> = Vec::new();
        if let Some(a) = self.state.annotations.iter().find(|a| a.id == thread) {
            history.push((byline(&a.actor).0, a.body.clone()));
            history.extend(
                a.replies
                    .iter()
                    .map(|r| (byline(&r.actor).0, r.body.clone())),
            );
        }
        if history
            .last()
            .is_some_and(|(_, b)| b.trim() == question.trim())
        {
            history.pop();
        }
        let ctx = AskContext {
            path: seed.path.clone(),
            start_line: seed.start_line,
            end_line: seed.end_line,
            file_text,
            walkthrough,
            step: seed.step.clone(),
            base,
            thread: history,
            question: question.clone(),
        };
        let shared = Arc::new(Mutex::new(RunShared::default()));
        {
            let (root, agent, shared) = (self.root.clone(), agent.clone(), shared.clone());
            std::thread::spawn(move || {
                let outcome = run_agent(&root, &agent, &ctx, &shared);
                if let Ok(mut s) = shared.lock() {
                    s.child = None;
                    s.done = Some(outcome);
                }
            });
        }
        let key = thread.clone();
        let poll_shared = shared.clone();
        let task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(RUN_POLL).await;
            let (output, done) = match poll_shared.lock() {
                Ok(mut s) => (s.output.clone(), s.done.take()),
                Err(_) => break,
            };
            let finished = done.is_some();
            let alive = this.update(cx, |this, cx| {
                let Some(run) = this.asks.get_mut(&key) else {
                    return false;
                };
                // Re-render for new output and, once a second, for the elapsed-time readout.
                run.output = output;
                match done {
                    None => {}
                    Some(Ok(answer)) if !answer.trim().is_empty() => {
                        let actor = run.agent.actor.clone();
                        if let Err(err) = this.store.reply(&actor, &key, answer.trim()) {
                            log::error!("could not save the answer: {err:#}");
                        }
                        this.asks.remove(&key);
                        this.reload();
                    }
                    Some(Ok(_)) => {
                        run.error = Some(format!(
                            "{} finished without an answer.",
                            run.agent.kind.label()
                        ));
                        run._task = None;
                    }
                    Some(Err(err)) => {
                        run.error = Some(err);
                        run._task = None;
                    }
                }
                cx.notify();
                true
            });
            if finished || !alive.unwrap_or(false) {
                break;
            }
        });
        self.asks.insert(
            thread,
            AskRun {
                agent,
                question,
                seed,
                started: Instant::now(),
                output: String::new(),
                error: None,
                shared,
                _task: Some(task),
            },
        );
    }
}

/// Run the agent to completion on this (background) thread, streaming its stdout into `shared`.
fn run_agent(
    root: &Path,
    agent: &AgentCli,
    ctx: &AskContext,
    shared: &Arc<Mutex<RunShared>>,
) -> Result<String, String> {
    let prompt = ask::build_prompt(root, ctx);
    let ask::Invocation {
        mut command,
        stdin,
        answer_file,
    } = ask::invocation(agent, root, &prompt);
    command
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", agent.path.display()))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    let mut stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    shared.lock().map_err(|_| "closed".to_string())?.child = Some(child);

    let streams = answer_file.is_none();
    let mut out = String::new();
    if let Some(stdout) = stdout.as_mut() {
        let mut buf = vec![0u8; 4096];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            let n = stdout.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            pending.extend_from_slice(&buf[..n]);
            // Keep incomplete UTF-8 sequences for the next read.
            let valid = match std::str::from_utf8(&pending) {
                Ok(_) => pending.len(),
                Err(e) => e.valid_up_to(),
            };
            out.push_str(&String::from_utf8_lossy(&pending[..valid]));
            pending.drain(..valid);
            if streams {
                shared.lock().map_err(|_| "closed".to_string())?.output = out.clone();
            }
        }
    }
    let status = {
        let child = shared
            .lock()
            .map_err(|_| "closed".to_string())?
            .child
            .take();
        match child {
            Some(mut child) => child.wait().map_err(|e| e.to_string())?,
            None => return Err("stopped".into()),
        }
    };
    let stderr = err_thread.join().unwrap_or_default();
    if !status.success() {
        return Err(format!(
            "{} couldn't answer: {}",
            agent.kind.label(),
            ask::summarize_error(&stderr, status.code())
        ));
    }
    match answer_file {
        Some(file) => {
            let answer = std::fs::read_to_string(&file).map_err(|e| e.to_string());
            let _ = std::fs::remove_file(&file);
            answer
        }
        None => Ok(out),
    }
}

struct PollInput {
    root: PathBuf,
    store: EventStore,
    version: StoreVersion,
    walkthrough_from: Option<String>,
    fingerprint: String,
}

struct GitSnapshot {
    walkthrough_from: Option<String>,
    fingerprint: String,
    base: Option<ReviewBase>,
    head_label: Option<String>,
    files: Vec<ChangedFile>,
}

struct PollResult {
    events: Option<(StoreVersion, Arc<State>)>,
    git: Option<GitSnapshot>,
}

/// One poll: the event log if it changed, git state if it changed.
fn poll(input: PollInput) -> PollResult {
    let mut events = None;
    let mut walkthrough_from = input.walkthrough_from.clone();
    let v = input.store.version();
    if v != input.version {
        if let Ok(read) = input.store.read() {
            let state = Arc::new(reviewal_core::reduce(&read.events));
            walkthrough_from = state
                .walkthroughs
                .iter()
                .rev()
                .find(|w| !w.steps.is_empty())
                .map(|w| w.range.from.clone());
            events = Some((v, state));
        }
    }
    let root = &input.root;
    let head = git::git(root, &["rev-parse", "HEAD"]).unwrap_or_default();
    let (status_raw, mut files) = git::status(root);
    let fingerprint = format!(
        "{head}\0{}\0{status_raw}",
        walkthrough_from.clone().unwrap_or_default()
    );
    let git_state = (fingerprint != input.fingerprint).then(|| {
        let base = git::compute_base(root, walkthrough_from.as_deref());
        if let Some(base) = &base {
            // Committed branch changes too, not just the working tree.
            for (status, path) in git::diff_names(root, &base.sha) {
                if !files.iter().any(|f| f.path == path) {
                    files.push(ChangedFile {
                        path,
                        status,
                        added: 0,
                        removed: 0,
                    });
                }
            }
            files.sort_by(|a, b| a.path.cmp(&b.path));
        }
        let against = base
            .as_ref()
            .map(|b| b.sha.clone())
            .unwrap_or_else(|| "HEAD".into());
        let counts = git::numstat(root, &against);
        for f in files.iter_mut() {
            if let Some((a, r)) = counts.get(&f.path) {
                (f.added, f.removed) = (*a, *r);
            } else if f.status == '?' {
                f.added = std::fs::read_to_string(root.join(&f.path))
                    .map(|t| t.lines().count() as u32)
                    .unwrap_or(0);
            }
        }
        GitSnapshot {
            walkthrough_from: walkthrough_from.clone(),
            fingerprint,
            base,
            head_label: git::head_label(root),
            files,
        }
    });
    PollResult {
        events,
        git: git_state,
    }
}

// ------------------------------------------------------------------ presentation helpers

/// Stable colour slot per author: humans blue (0), Codex orange (2), Claude violet (3),
/// Copilot teal (4); anyone else by a hash of their name.
pub fn color_slot(actor: &Actor) -> usize {
    if actor.kind == ActorKind::Human {
        return 0;
    }
    let n = actor.name.to_ascii_lowercase();
    if n.contains("claude") {
        3
    } else if n.contains("codex") {
        2
    } else if n.contains("copilot") {
        4
    } else {
        1 + (n
            .bytes()
            .fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize))
            % 7)
    }
}

pub fn byline(actor: &Actor) -> (String, Option<String>) {
    match actor.kind {
        ActorKind::Github => (format!("@{}", actor.name), None),
        _ => (actor.name.clone(), actor.model.clone()),
    }
}

/// "2 hours ago" from an ISO timestamp written by `toISOString()`.
pub fn relative_time(iso: &str) -> String {
    let Some(then) = millis_from_iso(iso) else {
        return String::new();
    };
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let s = ((now - then) / 1000).max(0);
    for (secs, name) in [
        (31_536_000, "year"),
        (2_592_000, "month"),
        (604_800, "week"),
        (86_400, "day"),
        (3600, "hour"),
        (60, "minute"),
    ] {
        let n = s / secs;
        if n >= 1 {
            return format!("{n} {name}{} ago", if n == 1 { "" } else { "s" });
        }
    }
    "just now".into()
}

/// "37 minutes ago" plus the exact UTC time for a tooltip.
pub fn when(iso: &str) -> (String, String) {
    let exact = iso
        .get(..16)
        .map(|s| format!("{} UTC", s.replace('T', " ")))
        .unwrap_or_else(|| iso.to_string());
    (relative_time(iso), exact)
}

fn millis_from_iso(iso: &str) -> Option<i64> {
    if iso.len() < 19 {
        return None;
    }
    let num = |r: std::ops::Range<usize>| iso.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hh, mm, ss) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let ms = if iso.as_bytes().get(19) == Some(&b'.') {
        num(20..23).unwrap_or(0)
    } else {
        0
    };
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400 + hh * 3600 + mm * 60 + ss) * 1000) + ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iso_like_javascript() {
        assert_eq!(millis_from_iso("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(
            millis_from_iso("2026-12-11T10:05:03.123Z"),
            Some(1_796_983_503_123)
        );
        assert_eq!(
            millis_from_iso("2000-02-29T00:00:00.000Z"),
            Some(951_782_400_000)
        );
    }

    #[test]
    fn authors_keep_their_colour_slots() {
        let agent = |name: &str| Actor {
            kind: ActorKind::Agent,
            name: name.into(),
            session: None,
            model: None,
        };
        assert_eq!(color_slot(&agent("claude-code")), 3);
        assert_eq!(color_slot(&agent("codex")), 2);
        assert_eq!(color_slot(&agent("copilot-cli")), 4);
        assert_eq!(
            color_slot(&Actor {
                kind: ActorKind::Human,
                name: "riku".into(),
                session: None,
                model: None
            }),
            0
        );
    }
}
