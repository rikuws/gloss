//! Code intelligence for one folder: the language servers that answer "where is this
//! defined", "who uses it" and "what is it", and the diagnostics they report.
//!
//! A language server runs code from the folder it serves (build scripts, plugins, whatever
//! its configuration names), so none starts until the reviewer has trusted the folder. Until
//! then the folder is in Restricted Mode and reviewing works as before, without these answers.

use crate::lsp::types::{
    hover_text, locations, path_to_uri, published, symbols, Diagnostic, Level, Location, Position,
    Symbol,
};
use crate::lsp::{self, Server};
use futures::future::{FutureExt as _, Shared};
use futures::StreamExt as _;
use gpui::{Context, EventEmitter, Task};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What changed in a folder's code intelligence.
pub enum IntelEvent {
    /// The folder was trusted: documents can be opened with their servers now.
    Trusted,
    Diagnostics,
}

struct Running {
    server: Arc<Server>,
    /// Resolves once the server has answered `initialize` (false: it never did).
    ready: Shared<Task<bool>>,
    _listen: Task<()>,
}

/// The language servers of one folder, and what they have reported.
pub struct Intel {
    root: PathBuf,
    /// The root as the file system names it: servers report paths that way.
    real_root: PathBuf,
    trusted: bool,
    /// Whether a server we could start is installed for a file of this folder.
    wanted: bool,
    /// By language family.
    servers: HashMap<&'static str, Running>,
    /// Families whose server is not installed or would not start.
    unavailable: HashSet<&'static str>,
    /// Open documents: path relative to the root, and (version, text) as last sent.
    documents: HashMap<String, (i64, String)>,
    /// By path relative to the root.
    diagnostics: BTreeMap<String, Vec<Diagnostic>>,
    _probe: Task<()>,
}

impl EventEmitter<IntelEvent> for Intel {}

/// What we tell a server we can do with its answers.
fn capabilities() -> Value {
    json!({
        "general": { "positionEncodings": ["utf-16"] },
        "textDocument": {
            "synchronization": { "didSave": false },
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "definition": { "linkSupport": true },
            "references": {},
            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
            "publishDiagnostics": {},
        },
        "workspace": { "configuration": true, "workspaceFolders": true },
        "window": { "workDoneProgress": false },
    })
}

impl Intel {
    pub fn new(root: PathBuf) -> Self {
        let trusted = crate::state::is_trusted(&root);
        let real_root = root.canonicalize().unwrap_or_else(|_| root.clone());
        Self {
            root,
            real_root,
            trusted,
            wanted: false,
            servers: HashMap::new(),
            unavailable: HashSet::new(),
            documents: HashMap::new(),
            diagnostics: BTreeMap::new(),
            _probe: Task::ready(()),
        }
    }

    /// The folder's files are known: see whether a server we could start is installed for
    /// any of them.
    pub fn set_files(&mut self, files: Arc<Vec<String>>, cx: &mut Context<Self>) {
        // Looking along the PATH touches the disk: not on the main thread.
        self._probe = cx.spawn(async move |this, cx| {
            let wanted = cx
                .background_executor()
                .spawn(async move {
                    let mut families: HashMap<&'static str, bool> = HashMap::new();
                    files
                        .iter()
                        .filter_map(|path| lsp::known(path))
                        .any(|known| {
                            *families.entry(known.family).or_insert_with(|| {
                                known
                                    .candidates
                                    .iter()
                                    .any(|(program, _)| lsp::find_on_path(program).is_some())
                            })
                        })
                })
                .await;
            this.update(cx, |this, cx| {
                if this.wanted != wanted {
                    this.wanted = wanted;
                    cx.notify();
                }
            })
            .ok();
        });
    }

    /// Restricted Mode: there is code intelligence to be had here, and the folder is not
    /// trusted yet.
    pub fn restricted(&self) -> bool {
        self.wanted && !self.trusted
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The reviewer trusts the folder: remember it and let the servers start.
    pub fn trust(&mut self, cx: &mut Context<Self>) {
        if self.trusted {
            return;
        }
        self.trusted = true;
        let root = self.root.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(err) = crate::state::trust(&root) {
                    log::warn!("could not remember the trusted folder: {err}");
                }
            })
            .detach();
        cx.emit(IntelEvent::Trusted);
        cx.notify();
    }

    /// Whether any server is running (so "no problems" means something).
    pub fn active(&self) -> bool {
        !self.servers.is_empty()
    }

    /// Whether `path` is open with a language server.
    pub fn serves(&self, path: &str) -> bool {
        self.documents.contains_key(path)
    }

    pub fn diagnostics(&self, path: &str) -> &[Diagnostic] {
        self.diagnostics.get(path).map_or(&[], Vec::as_slice)
    }

    pub fn all_diagnostics(&self) -> impl Iterator<Item = (&String, &Diagnostic)> {
        self.diagnostics
            .iter()
            .flat_map(|(path, list)| list.iter().map(move |d| (path, d)))
    }

    /// (errors, warnings) across the folder.
    pub fn counts(&self) -> (usize, usize) {
        let count = |level| {
            self.all_diagnostics()
                .filter(|(_, d)| d.level == level)
                .count()
        };
        (count(Level::Error), count(Level::Warning))
    }

    /// The path relative to the root, for a file inside it.
    pub fn relative(&self, path: &Path) -> Option<String> {
        let inside = path
            .strip_prefix(&self.real_root)
            .or_else(|_| path.strip_prefix(&self.root))
            .ok()?;
        Some(inside.to_string_lossy().replace('\\', "/"))
    }

    fn uri(&self, path: &str) -> String {
        path_to_uri(&self.real_root.join(path))
    }

    /// The server for `path`'s language, started if need be.
    fn server_for(&mut self, path: &str, cx: &mut Context<Self>) -> Option<&mut Running> {
        if !self.trusted {
            return None;
        }
        let known = lsp::known(path)?;
        if self.unavailable.contains(known.family) {
            return None;
        }
        if !self.servers.contains_key(known.family) {
            let started = known.candidates.iter().find_map(|(program, args)| {
                let program = lsp::find_on_path(program)?;
                match Server::start(&program, args, &self.real_root) {
                    Ok(started) => Some(started),
                    Err(err) => {
                        log::warn!("could not start {}: {err}", program.display());
                        None
                    }
                }
            });
            let Some((server, mut notifications)) = started else {
                self.unavailable.insert(known.family);
                return None;
            };
            let listen = cx.spawn(async move |this, cx| {
                while let Some((method, params)) = notifications.next().await {
                    if method != "textDocument/publishDiagnostics" {
                        continue;
                    }
                    let Some((path, found)) = published(&params) else {
                        continue;
                    };
                    let updated = this.update(cx, |this, cx| {
                        let Some(path) = this.relative(&path) else {
                            return;
                        };
                        if found.is_empty() {
                            this.diagnostics.remove(&path);
                        } else {
                            this.diagnostics.insert(path, found);
                        }
                        cx.emit(IntelEvent::Diagnostics);
                        cx.notify();
                    });
                    if updated.is_err() {
                        break;
                    }
                }
            });
            let root_uri = path_to_uri(&self.real_root);
            let name = self
                .real_root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let initialize = server.request(
                "initialize",
                json!({
                    "processId": std::process::id(),
                    "clientInfo": { "name": "Reviewal", "version": env!("CARGO_PKG_VERSION") },
                    "rootUri": root_uri,
                    "workspaceFolders": [{ "uri": root_uri, "name": name }],
                    "capabilities": capabilities(),
                }),
            );
            let greeted = server.clone();
            let ready = cx
                .background_executor()
                .spawn(async move {
                    match initialize.await {
                        Ok(Ok(_)) => {
                            greeted.notify("initialized", json!({}));
                            true
                        }
                        // The server's own words say what it is missing.
                        Ok(Err(why)) => {
                            log::warn!("the language server would not start: {why}");
                            false
                        }
                        Err(_) => {
                            log::warn!("the language server went away before it answered");
                            false
                        }
                    }
                })
                .shared();
            self.servers.insert(
                known.family,
                Running {
                    server,
                    ready,
                    _listen: listen,
                },
            );
            cx.notify();
        }
        self.servers.get_mut(known.family)
    }

    /// Show the server `path` as it is on disk now (`text`): opened the first time, changed
    /// after that. Nothing happens for a language without a server, or before the folder is
    /// trusted.
    pub fn open_document(&mut self, path: &str, text: &str, cx: &mut Context<Self>) {
        let Some(known) = lsp::known(path) else {
            return;
        };
        let uri = self.uri(path);
        let previous = self.documents.get(path).map(|(version, _)| *version);
        if self
            .documents
            .get(path)
            .is_some_and(|(_, sent)| sent == text)
        {
            return;
        }
        let version = previous.map_or(1, |version| version + 1);
        let message = if previous.is_some() {
            (
                "textDocument/didChange",
                json!({
                    "textDocument": { "uri": uri, "version": version },
                    "contentChanges": [{ "text": text }],
                }),
            )
        } else {
            (
                "textDocument/didOpen",
                json!({ "textDocument": {
                    "uri": uri, "languageId": known.language, "version": version, "text": text,
                } }),
            )
        };
        let background = cx.background_executor().clone();
        let Some(running) = self.server_for(path, cx) else {
            return;
        };
        let (server, opened) = (running.server.clone(), running.ready.clone());
        // Everything asked after this waits until the server has been shown the document:
        // a question about a file it has not seen would get no answer.
        running.ready = background
            .spawn(async move {
                let ready = opened.await;
                if ready {
                    server.notify(message.0, message.1);
                }
                ready
            })
            .shared();
        self.documents
            .insert(path.to_string(), (version, text.to_string()));
    }

    /// Ask the server of `path` and read its answer with `read`, off the main thread.
    /// `None`: no server, no answer, or the document is not open.
    fn ask<T: Send + 'static>(
        &mut self,
        path: &str,
        method: &'static str,
        params: Value,
        read: impl FnOnce(&Value) -> T + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Option<T>> {
        if !self.documents.contains_key(path) {
            return Task::ready(None);
        }
        let Some(running) = self.server_for(path, cx) else {
            return Task::ready(None);
        };
        let (server, ready) = (running.server.clone(), running.ready.clone());
        cx.background_executor().spawn(async move {
            if !ready.await {
                return None;
            }
            let answer = server.request(method, params).await.ok()?.ok()?;
            Some(read(&answer))
        })
    }

    fn at(&self, path: &str, position: Position) -> Value {
        json!({ "textDocument": { "uri": self.uri(path) }, "position": position.to_json() })
    }

    pub fn definition(
        &mut self,
        path: &str,
        position: Position,
        cx: &mut Context<Self>,
    ) -> Task<Option<Vec<Location>>> {
        let params = self.at(path, position);
        self.ask(path, "textDocument/definition", params, locations, cx)
    }

    pub fn references(
        &mut self,
        path: &str,
        position: Position,
        cx: &mut Context<Self>,
    ) -> Task<Option<Vec<Location>>> {
        let mut params = self.at(path, position);
        params["context"] = json!({ "includeDeclaration": true });
        self.ask(path, "textDocument/references", params, locations, cx)
    }

    pub fn hover(
        &mut self,
        path: &str,
        position: Position,
        cx: &mut Context<Self>,
    ) -> Task<Option<String>> {
        let params = self.at(path, position);
        let answer = self.ask(path, "textDocument/hover", params, hover_text, cx);
        cx.background_executor()
            .spawn(async move { answer.await.flatten() })
    }

    pub fn symbols(&mut self, path: &str, cx: &mut Context<Self>) -> Task<Option<Vec<Symbol>>> {
        let params = json!({ "textDocument": { "uri": self.uri(path) } });
        self.ask(path, "textDocument/documentSymbol", params, symbols, cx)
    }
}
