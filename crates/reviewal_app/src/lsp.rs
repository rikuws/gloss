//! A small Language Server Protocol client: one server process, spoken to over its standard
//! input and output with JSON-RPC.
//!
//! The client only reads code. It opens documents, asks where things are defined and used,
//! what they are, and which symbols a file has, and it listens for diagnostics. It never
//! edits, formats or runs anything through the server.

use futures::channel::{mpsc, oneshot};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

pub mod types;

/// A message body larger than this is not a message we asked for.
const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

type Pending = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, String>>>>>;

/// Something the server said without being asked: (method, params).
pub type Notification = (String, Value);

/// A running language server process.
pub struct Server {
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Pending,
    next_id: AtomicI64,
    child: Mutex<Child>,
}

/// One message with its `Content-Length` header.
pub fn frame(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

/// The next message from `reader`: `Ok(None)` at the end of the stream.
pub fn read_message(reader: &mut impl BufRead) -> std::io::Result<Option<Value>> {
    let invalid = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_string());
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().ok();
            }
        }
    }
    let length = length.ok_or_else(|| invalid("no Content-Length"))?;
    if length > MAX_MESSAGE_BYTES {
        return Err(invalid("message too large"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|_| invalid("not JSON"))
}

/// What to answer when the server asks the client something. We have no configuration to
/// give and nothing to register: the polite empty answer keeps servers going.
fn answer(method: &str, params: &Value) -> Value {
    match method {
        "workspace/configuration" => {
            let count = params["items"].as_array().map_or(0, Vec::len);
            Value::Array(vec![Value::Null; count])
        }
        _ => Value::Null,
    }
}

fn send(stdin: &Mutex<ChildStdin>, message: &Value) -> std::io::Result<()> {
    let mut stdin = stdin.lock().unwrap_or_else(|e| e.into_inner());
    stdin.write_all(&frame(message))?;
    stdin.flush()
}

impl Server {
    /// Start `program` in `root`. Notifications arrive on the returned channel, which closes
    /// when the server goes away.
    pub fn start(
        program: &Path,
        args: &[&str],
        root: &Path,
    ) -> std::io::Result<(Arc<Server>, mpsc::UnboundedReceiver<Notification>)> {
        let mut child = Command::new(program)
            .args(args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let missing = || std::io::Error::other("the server has no standard streams");
        let stdin = Arc::new(Mutex::new(child.stdin.take().ok_or_else(missing)?));
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let pending: Pending = Arc::default();
        let (notify, notifications) = mpsc::unbounded();
        let (reader_pending, reader_stdin) = (pending.clone(), stdin.clone());
        std::thread::Builder::new()
            .name("language-server-reader".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                Self::read_loop(&mut reader, &reader_pending, &reader_stdin, &notify);
                // Nobody will answer what is still waiting.
                reader_pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
            })?;
        let server = Server {
            stdin,
            pending,
            next_id: AtomicI64::new(1),
            child: Mutex::new(child),
        };
        Ok((Arc::new(server), notifications))
    }

    fn read_loop(
        reader: &mut impl BufRead,
        pending: &Pending,
        stdin: &Mutex<ChildStdin>,
        notify: &mpsc::UnboundedSender<Notification>,
    ) {
        while let Ok(Some(mut message)) = read_message(reader) {
            let id = message.get("id").cloned();
            let method = message
                .get("method")
                .and_then(Value::as_str)
                .map(String::from);
            match (method, id) {
                // The server asks us something.
                (Some(method), Some(id)) => {
                    let result = answer(&method, &message["params"]);
                    let reply = json!({ "jsonrpc": "2.0", "id": id, "result": result });
                    if send(stdin, &reply).is_err() {
                        return;
                    }
                }
                (Some(method), None) => {
                    if notify
                        .unbounded_send((method, message["params"].take()))
                        .is_err()
                    {
                        return;
                    }
                }
                // An answer to one of our requests.
                (None, Some(id)) => {
                    let waiting = id.as_i64().and_then(|id| {
                        pending
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&id)
                    });
                    if let Some(waiting) = waiting {
                        let result = match message.get("error") {
                            Some(error) => Err(error["message"]
                                .as_str()
                                .unwrap_or("the server reported an error")
                                .to_string()),
                            None => Ok(message["result"].take()),
                        };
                        waiting.send(result).ok();
                    }
                }
                (None, None) => {}
            }
        }
    }

    /// Ask the server; the answer (or why there is none) comes on the returned channel.
    pub fn request(&self, method: &str, params: Value) -> oneshot::Receiver<Result<Value, String>> {
        let (tx, rx) = oneshot::channel();
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if send(&self.stdin, &message).is_err() {
            // Dropping the sender tells the caller there will be no answer.
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
        }
        rx
    }

    pub fn notify(&self, method: &str, params: Value) {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        send(&self.stdin, &message).ok();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // Say goodbye, then make sure: a server must not outlive the window it served.
        self.notify("exit", Value::Null);
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        child.kill().ok();
        child.wait().ok();
    }
}

/// The servers we know how to start, by the language of a file. Nothing is downloaded: a
/// server is used when it is already installed and on the PATH.
pub struct Known {
    /// The protocol's name for the language ("typescript", "rust").
    pub language: &'static str,
    /// One server serves all of these (TypeScript and JavaScript share one).
    pub family: &'static str,
    pub candidates: &'static [(&'static str, &'static [&'static str])],
}

pub fn known(path: &str) -> Option<Known> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    let typescript: &[(&str, &[&str])] = &[("typescript-language-server", &["--stdio"])];
    let (language, family, candidates): (_, _, &'static [(&str, &[&str])]) =
        match extension.as_str() {
            "rs" => ("rust", "rust", &[("rust-analyzer", &[])]),
            "ts" | "mts" | "cts" => ("typescript", "typescript", typescript),
            "tsx" => ("typescriptreact", "typescript", typescript),
            "js" | "mjs" | "cjs" => ("javascript", "typescript", typescript),
            "jsx" => ("javascriptreact", "typescript", typescript),
            "py" => (
                "python",
                "python",
                &[
                    ("pyright-langserver", &["--stdio"]),
                    ("basedpyright-langserver", &["--stdio"]),
                    ("pylsp", &[]),
                ],
            ),
            "go" => ("go", "go", &[("gopls", &[])]),
            "c" | "h" => ("c", "c", &[("clangd", &[])]),
            "cc" | "cpp" | "cxx" | "hpp" | "hh" => ("cpp", "c", &[("clangd", &[])]),
            _ => return None,
        };
    Some(Known {
        language,
        family,
        candidates,
    })
}

/// Where `program` is on the PATH, if it is.
pub fn find_on_path(program: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"]
            .iter()
            .map(|ext| format!("{program}.{ext}"))
            .collect()
    } else {
        vec![program.to_string()]
    };
    std::env::split_paths(&paths)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_reads_messages() {
        let message = json!({ "jsonrpc": "2.0", "method": "é" });
        let mut bytes = frame(&message);
        bytes.extend(frame(&json!({ "id": 2 })));
        let mut reader = std::io::Cursor::new(bytes);
        assert_eq!(read_message(&mut reader).unwrap(), Some(message));
        assert_eq!(read_message(&mut reader).unwrap(), Some(json!({ "id": 2 })));
        assert_eq!(read_message(&mut reader).unwrap(), None);
        // Other headers are skipped; the length counts bytes.
        let mut reader =
            std::io::Cursor::new(b"Content-Type: x\r\ncontent-length: 2\r\n\r\n{}".to_vec());
        assert_eq!(read_message(&mut reader).unwrap(), Some(json!({})));
        assert!(read_message(&mut std::io::Cursor::new(b"X: 1\r\n\r\n{}".to_vec())).is_err());
        assert!(read_message(&mut std::io::Cursor::new(
            b"Content-Length: 5\r\n\r\n{}".to_vec()
        ))
        .is_err());
        let huge = format!("Content-Length: {}\r\n\r\n", MAX_MESSAGE_BYTES + 1);
        assert!(read_message(&mut std::io::Cursor::new(huge.into_bytes())).is_err());
    }

    #[test]
    fn answers_the_servers_questions_with_nothing() {
        let params = json!({ "items": [{}, {}] });
        assert_eq!(
            answer("workspace/configuration", &params),
            json!([null, null])
        );
        assert_eq!(answer("client/registerCapability", &params), Value::Null);
    }

    #[test]
    fn knows_servers_by_file_type() {
        assert_eq!(known("src/a.ts").unwrap().language, "typescript");
        assert_eq!(known("a.TSX").unwrap().family, "typescript");
        assert_eq!(known("main.rs").unwrap().candidates[0].0, "rust-analyzer");
        assert!(known("README.md").is_none());
        assert!(known("Makefile").is_none());
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Talks to a real server when one is installed: `cargo test -- --ignored live`.
    #[test]
    #[ignore]
    fn initializes_a_real_server() {
        let root = std::env::var("REVIEWAL_LIVE_ROOT").expect("REVIEWAL_LIVE_ROOT");
        let root = Path::new(&root);
        let program = find_on_path("typescript-language-server").expect("server on PATH");
        let (server, _notifications) = Server::start(&program, &["--stdio"], root).unwrap();
        let uri = types::path_to_uri(root);
        let answer = futures::executor::block_on(server.request(
            "initialize",
            json!({ "processId": std::process::id(), "rootUri": uri, "capabilities": {} }),
        ));
        assert!(matches!(answer, Ok(Ok(_))), "{answer:?}");
        server.notify("initialized", json!({}));
        // Any TypeScript file under the root will do.
        let Some(file) = std::env::var_os("REVIEWAL_LIVE_FILE") else {
            return;
        };
        let file = root.join(file);
        let uri = types::path_to_uri(&file);
        let text = std::fs::read_to_string(&file).unwrap();
        server.notify(
            "textDocument/didOpen",
            json!({ "textDocument": {
                "uri": uri, "languageId": "typescript", "version": 1, "text": text,
            } }),
        );
        let answer = futures::executor::block_on(server.request(
            "textDocument/documentSymbol",
            json!({ "textDocument": { "uri": uri } }),
        ));
        let found = types::symbols(&answer.unwrap().unwrap());
        eprintln!("{found:?}");
        assert!(!found.is_empty());
    }
}
