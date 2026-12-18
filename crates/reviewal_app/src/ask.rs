//! Ask the reviewer's own coding agent (GitHub Copilot CLI, Claude Code or Codex) about lines under
//! review. The agent runs locally in the repository, read-only, non-interactively; its answer
//! streams into the thread and is saved as a reply in the review's event log.
//!
//! Nothing here talks to a network itself: the agent CLI does, with the user's own login, exactly
//! as it would in their terminal.

use reviewal_core::{Actor, ActorKind, State};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

/// The agent CLIs Ask knows how to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentKind {
    Copilot,
    Claude,
    Codex,
}

impl AgentKind {
    const ALL: [AgentKind; 3] = [AgentKind::Copilot, AgentKind::Claude, AgentKind::Codex];

    pub fn label(self) -> &'static str {
        match self {
            AgentKind::Copilot => "Copilot",
            AgentKind::Claude => "Claude",
            AgentKind::Codex => "Codex",
        }
    }

    fn bin(self) -> &'static str {
        match self {
            AgentKind::Copilot => "copilot",
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
        }
    }

    /// The actor name used when the walkthrough/notes do not already name this agent.
    fn default_actor(self) -> &'static str {
        match self {
            AgentKind::Copilot => "copilot-cli",
            AgentKind::Claude => "claude-code",
            AgentKind::Codex => "codex",
        }
    }

    pub fn of_actor(name: &str) -> Option<Self> {
        let n = name.to_ascii_lowercase();
        if n.contains("copilot") {
            Some(AgentKind::Copilot)
        } else if n.contains("claude") {
            Some(AgentKind::Claude)
        } else if n.contains("codex") {
            Some(AgentKind::Codex)
        } else {
            None
        }
    }
}

/// An agent CLI found on this machine.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentCli {
    pub kind: AgentKind,
    pub path: PathBuf,
    /// Actor written on the agent's replies (matches the agent that wrote the walkthrough).
    pub actor: Actor,
}

/// The file names a command can have: as is, plus the Windows launcher forms.
fn executable_names(bin: &str) -> impl Iterator<Item = String> {
    let extensions: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };
    let bin = bin.to_string();
    extensions.iter().map(move |ext| format!("{bin}{ext}"))
}

/// A regular file that may be run (on Unix: with an execute bit).
fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// Agent CLIs found on PATH or in the usual install folders, in preference order.
fn installed() -> &'static [(AgentKind, PathBuf)] {
    static FOUND: OnceLock<Vec<(AgentKind, PathBuf)>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".local/bin"));
            dirs.push(home.join(".npm-global/bin"));
        }
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        AgentKind::ALL
            .into_iter()
            .filter_map(|k| {
                dirs.iter()
                    .flat_map(|d| executable_names(k.bin()).map(move |name| d.join(name)))
                    .find(|p| is_executable(p))
                    .map(|p| (k, p))
            })
            .collect()
    })
}

pub fn available(state: &State) -> Vec<AgentCli> {
    installed()
        .iter()
        .map(|(k, p)| AgentCli {
            kind: *k,
            path: p.clone(),
            actor: actor_for(*k, state),
        })
        .collect()
}

/// The agent to ask: `REVIEWAL_AGENT` if set, else the settings file's `agent`, else the agent that wrote this review's walkthrough
/// or most recent note, else the first one installed (Copilot, Claude, Codex).
pub fn preferred(state: &State, setting: Option<&str>) -> Option<AgentCli> {
    let agents = available(state);
    let env = std::env::var("REVIEWAL_AGENT").ok();
    if let Some(want) = env.as_deref().or(setting).and_then(AgentKind::of_actor) {
        if let Some(a) = agents.iter().find(|a| a.kind == want) {
            return Some(a.clone());
        }
    }
    let authors = state
        .walkthroughs
        .iter()
        .rev()
        .map(|w| &w.actor)
        .chain(state.annotations.iter().rev().map(|a| &a.actor));
    for actor in authors.filter(|a| a.kind == ActorKind::Agent) {
        if let Some(kind) = AgentKind::of_actor(&actor.name) {
            if let Some(a) = agents.iter().find(|a| a.kind == kind) {
                return Some(a.clone());
            }
        }
    }
    agents.into_iter().next()
}

fn actor_for(kind: AgentKind, state: &State) -> Actor {
    let known = state
        .walkthroughs
        .iter()
        .rev()
        .map(|w| &w.actor)
        .chain(state.annotations.iter().rev().map(|a| &a.actor))
        .find(|a| a.kind == ActorKind::Agent && AgentKind::of_actor(&a.name) == Some(kind));
    match known {
        Some(a) => Actor {
            kind: ActorKind::Agent,
            name: a.name.clone(),
            session: None,
            model: None,
        },
        None => Actor {
            kind: ActorKind::Agent,
            name: kind.default_actor().into(),
            session: None,
            model: None,
        },
    }
}

/// How the prompt reaches the agent and where its final answer appears.
pub struct Invocation {
    pub command: Command,
    pub stdin: Option<String>,
    /// Codex writes its final message to a file; its stdout is progress.
    pub answer_file: Option<PathBuf>,
}

/// The name an answer's own folder starts with: what `agent_run` removes with the answer.
pub const ANSWER_DIR_PREFIX: &str = "reviewal-ask-";

/// Where an agent is told to write its answer: a file in a folder of its own that only this
/// user can open. The temp folder is shared with every user on Linux, and the answer quotes
/// private code. There is no falling back to a file in the shared folder: without a folder
/// of its own the question fails.
fn answer_path() -> std::io::Result<PathBuf> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(ANSWER_DIR_PREFIX);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Private from the moment it exists, whatever the umask.
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    Ok(builder.tempdir()?.keep().join("answer.md"))
}

/// Read-only, non-interactive invocation of `agent` in `root`.
pub fn invocation(agent: &AgentCli, root: &Path, prompt: &str) -> std::io::Result<Invocation> {
    let mut command = Command::new(&agent.path);
    command
        .current_dir(root)
        .env("NO_COLOR", "1")
        .env("CI", "1");
    Ok(match agent.kind {
        // Non-interactive Copilot denies anything that would need approval; deny writes outright too.
        AgentKind::Copilot => {
            command
                .arg("-p")
                .arg(prompt)
                .args(["--no-color", "--deny-tool", "write"]);
            Invocation {
                command,
                stdin: None,
                answer_file: None,
            }
        }
        // Plan mode is Claude Code's read-only mode.
        AgentKind::Claude => {
            command.args(["-p", "--permission-mode", "plan", "--output-format", "text"]);
            Invocation {
                command,
                stdin: Some(prompt.to_string()),
                answer_file: None,
            }
        }
        AgentKind::Codex => {
            let file = answer_path()?;
            command
                .args([
                    "exec",
                    "--sandbox",
                    "read-only",
                    "--color",
                    "never",
                    "--skip-git-repo-check",
                    "--ephemeral",
                ])
                .arg("-o")
                .arg(&file)
                .arg("-");
            Invocation {
                command,
                stdin: Some(prompt.to_string()),
                answer_file: Some(file),
            }
        }
    })
}

/// What the agent is asked about.
pub struct AskContext {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    /// Whole current file text.
    pub file_text: String,
    pub walkthrough: Option<(String, String)>, // (title, author)
    /// The step being discussed, when the question was asked from a walkthrough step.
    pub step: Option<String>,
    pub base: Option<(String, String)>, // (label, sha)
    /// Earlier messages in the thread: (author, body).
    pub thread: Vec<(String, String)>,
    pub question: String,
}

const MAX_SNIPPET_LINES: usize = 200;
const CONTEXT_LINES: usize = 15;
const MAX_DIFF_LINES: usize = 400;

/// Build the prompt. Runs git, so call it off the main thread.
pub fn build_prompt(root: &Path, c: &AskContext) -> String {
    let lines: Vec<&str> = c.file_text.lines().collect();
    let (s, e) = (
        c.start_line.max(1) as usize,
        (c.end_line as usize).min(lines.len().max(1)),
    );
    let from = s.saturating_sub(CONTEXT_LINES).max(1);
    let to = (e + CONTEXT_LINES)
        .min(lines.len())
        .min(from + MAX_SNIPPET_LINES);
    let width = to.to_string().len();
    let mut snippet = String::new();
    for n in from..=to {
        let mark = if n >= s && n <= e { '>' } else { ' ' };
        snippet.push_str(&format!(
            "{mark}{n:>width$} | {}\n",
            lines.get(n - 1).copied().unwrap_or("")
        ));
    }
    let lang = Path::new(&c.path)
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("");
    let against = c
        .base
        .as_ref()
        .map_or_else(|| "HEAD".into(), |b| b.1.clone());
    let diff = Command::new("git")
        .args([
            "diff",
            "--no-color",
            "--no-ext-diff",
            &against,
            "--",
            &c.path,
        ])
        .current_dir(root)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    let diff_lines: Vec<&str> = diff.lines().collect();
    let diff = if diff_lines.len() > MAX_DIFF_LINES {
        format!(
            "{}\n… ({} more lines)",
            diff_lines[..MAX_DIFF_LINES].join("\n"),
            diff_lines.len() - MAX_DIFF_LINES
        )
    } else {
        diff
    };

    let mut p = String::new();
    p.push_str("You are helping a developer review a code change in the git repository in the current directory.\n");
    p.push_str("Answer their question about the code below. Do not modify files, and do not run commands that change anything; ");
    p.push_str("read other files in the repository whenever that helps you answer accurately.\n");
    p.push_str("Reply in concise GitHub-flavoured Markdown: lead with the answer, then the reasoning. Refer to code as path:line.\n\n");
    if let Some((title, author)) = &c.walkthrough {
        p.push_str(&format!(
            "Change under review: \"{title}\" (walkthrough by {author}).\n"
        ));
    }
    match &c.base {
        Some((label, sha)) => p.push_str(&format!(
            "The change is compared with {label} ({}).\n",
            &sha[..sha.len().min(12)]
        )),
        None => p.push_str("The change is the uncommitted work compared with HEAD.\n"),
    }
    if let Some(step) = &c.step {
        p.push_str(&format!(
            "The reviewer is on this walkthrough step: {step}\n"
        ));
    }
    let range = if s == e {
        format!("line {s}")
    } else {
        format!("lines {s}-{e}")
    };
    p.push_str(&format!(
        "\nThe question is about {} {range} (marked with >):\n```{lang}\n{snippet}```\n",
        c.path
    ));
    if !diff.trim().is_empty() {
        p.push_str(&format!(
            "\nDiff of {} for this change:\n```diff\n{}\n```\n",
            c.path,
            diff.trim_end()
        ));
    }
    if !c.thread.is_empty() {
        p.push_str("\nConversation so far in this thread:\n");
        for (who, body) in &c.thread {
            p.push_str(&format!("--- {who}:\n{}\n", body.trim()));
        }
    }
    p.push_str(&format!(
        "\nThe reviewer's question:\n{}\n",
        c.question.trim()
    ));
    p
}

/// First meaningful line of an agent's error output, for the inline error message.
pub fn summarize_error(stderr: &str, code: Option<i32>) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('!') && !l.to_ascii_lowercase().contains("mcp"))
        .map(|l| l.chars().take(160).collect::<String>());
    match (line, code) {
        (Some(l), _) => l,
        (None, Some(c)) => format!("It exited with code {c} and no message."),
        (None, None) => "It stopped without an answer.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_marks_lines_and_carries_the_question() {
        let c = AskContext {
            path: "src/a.ts".into(),
            start_line: 2,
            end_line: 3,
            file_text: "one\ntwo\nthree\nfour\n".into(),
            walkthrough: Some(("Harden tokens".into(), "claude-code".into())),
            step: None,
            base: None,
            thread: vec![("claude-code".into(), "Length check leaks length.".into())],
            question: "Is that a real risk?".into(),
        };
        let p = build_prompt(Path::new("/nonexistent"), &c);
        assert!(p.contains(">2 | two") && p.contains(">3 | three") && p.contains(" 1 | one"));
        assert!(p.contains("src/a.ts lines 2-3"));
        assert!(p.contains("--- claude-code:\nLength check leaks length."));
        assert!(p.trim_end().ends_with("Is that a real risk?"));
        assert!(p.contains("Do not modify files"));
    }

    #[cfg(unix)]
    #[test]
    fn an_answer_is_written_where_only_this_user_can_read() {
        use std::os::unix::fs::PermissionsExt;
        let file = answer_path().unwrap();
        let dir = file.parent().unwrap();
        let mode = std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert!(!file.exists(), "the agent creates the file itself");
        let other = answer_path().unwrap();
        assert_ne!(other, file, "each question has its own");
        std::fs::remove_dir(other.parent().unwrap()).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn error_summary_skips_policy_banners() {
        let err = " ! Third-party MCP servers are disabled by your organization's policy.\nError: not logged in\n";
        assert_eq!(summarize_error(err, Some(1)), "Error: not logged in");
        assert_eq!(
            summarize_error("", Some(2)),
            "It exited with code 2 and no message."
        );
    }

    #[test]
    fn agents_are_recognised_by_actor_name() {
        assert_eq!(AgentKind::of_actor("copilot-cli"), Some(AgentKind::Copilot));
        assert_eq!(AgentKind::of_actor("claude-code"), Some(AgentKind::Claude));
        assert_eq!(AgentKind::of_actor("Codex"), Some(AgentKind::Codex));
        assert_eq!(AgentKind::of_actor("riku"), None);
    }
}
