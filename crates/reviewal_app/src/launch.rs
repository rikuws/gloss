//! What a launch asks for, and handing it to an instance that is already running.
//!
//! `reviewal [folder] [file[:line[:column]]]` is how the `reviewal open` command starts the app.
//! A second launch forwards its request over a local socket and exits, so a repository keeps one
//! window. Local only: a Unix socket in the user's runtime directory, never a network port.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Request {
    /// The folder (or a file inside the repository) to review.
    pub root: Option<PathBuf>,
    /// A file to show, with the line to put in view.
    pub file: Option<(PathBuf, Option<u32>)>,
}

/// Split `path[:line[:column]]`. The column is accepted and ignored: selection is by line.
fn split_position(arg: &str) -> (PathBuf, Option<u32>) {
    let mut path = arg;
    let mut numbers = Vec::new();
    while numbers.len() < 2 {
        let Some((head, tail)) = path.rsplit_once(':') else {
            break;
        };
        let Ok(n) = tail.parse::<u32>() else { break };
        if head.is_empty() {
            break;
        }
        numbers.push(n);
        path = head;
    }
    // Parsed right to left: the line is the number nearest the path.
    (PathBuf::from(path), numbers.last().copied())
}

impl Request {
    /// Read the arguments after the program name, resolving relative paths against `cwd`.
    pub fn parse(args: &[String], cwd: &Path) -> Self {
        let absolute = |p: PathBuf| if p.is_absolute() { p } else { cwd.join(p) };
        let mut request = Request::default();
        for arg in args.iter().filter(|a| !a.starts_with('-')) {
            let whole = absolute(PathBuf::from(arg));
            if whole.is_dir() && request.root.is_none() {
                request.root = Some(whole);
                continue;
            }
            if request.file.is_none() {
                let (path, line) = if whole.is_file() {
                    (whole, None)
                } else {
                    let (path, line) = split_position(arg);
                    (absolute(path), line)
                };
                request.file = Some((path, line));
            }
        }
        if request.root.is_none() {
            request.root = match &request.file {
                Some((file, _)) => file.parent().map(Path::to_path_buf),
                None => Some(cwd.to_path_buf()),
            };
        }
        request
    }

    #[cfg(unix)]
    fn encode(&self) -> String {
        let path = |p: Option<&PathBuf>| {
            p.map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        format!(
            "{}\n{}\n{}\n",
            path(self.root.as_ref()),
            path(self.file.as_ref().map(|(p, _)| p)),
            self.file.as_ref().and_then(|(_, line)| *line).unwrap_or(0),
        )
    }

    #[cfg(unix)]
    fn decode(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let path = |s: &str| (!s.is_empty()).then(|| PathBuf::from(s));
        let root = path(lines.next()?);
        let file = path(lines.next()?);
        let line = lines.next()?.parse::<u32>().ok().filter(|n| *n > 0);
        Some(Request {
            root,
            file: file.map(|f| (f, line)),
        })
    }
}

#[cfg(unix)]
mod single_instance {
    use super::Request;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    fn socket_path() -> PathBuf {
        if let Some(path) = std::env::var_os("REVIEWAL_SOCKET") {
            return PathBuf::from(path);
        }
        // The runtime directory is per user; the temp directory is shared, so name the user there.
        match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(dir) => PathBuf::from(dir).join("reviewal.sock"),
            None => {
                let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
                std::env::temp_dir().join(format!("reviewal-{user}.sock"))
            }
        }
    }

    /// Hand `request` to a running instance. False when there is none.
    pub fn forward(request: &Request) -> bool {
        let Ok(mut stream) = UnixStream::connect(socket_path()) else {
            return false;
        };
        stream.set_write_timeout(Some(Duration::from_secs(2))).ok();
        stream.write_all(request.encode().as_bytes()).is_ok()
    }

    /// Become the instance later launches forward to.
    pub fn listen() -> Option<Receiver<Request>> {
        let path = socket_path();
        // Nobody answered `forward`, so a socket file here is left over from a crash.
        std::fs::remove_file(&path).ok();
        let listener = UnixListener::bind(&path).ok()?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
                let mut text = String::new();
                if stream.read_to_string(&mut text).is_err() {
                    continue;
                }
                if let Some(request) = Request::decode(&text) {
                    if tx.send(request).is_err() {
                        break;
                    }
                }
            }
        });
        Some(rx)
    }
}

#[cfg(unix)]
pub use single_instance::{forward, listen};

#[cfg(not(unix))]
pub fn forward(_: &Request) -> bool {
    false
}

#[cfg(not(unix))]
pub fn listen() -> Option<std::sync::mpsc::Receiver<Request>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_line_and_column_off_a_path() {
        assert_eq!(
            split_position("src/a.ts:12"),
            (PathBuf::from("src/a.ts"), Some(12))
        );
        assert_eq!(
            split_position("src/a.ts:12:4"),
            (PathBuf::from("src/a.ts"), Some(12))
        );
        assert_eq!(
            split_position("src/a.ts"),
            (PathBuf::from("src/a.ts"), None)
        );
        assert_eq!(
            split_position("C:/x/a.ts:3"),
            (PathBuf::from("C:/x/a.ts"), Some(3))
        );
    }

    #[test]
    fn parses_what_the_cli_sends() {
        let dir = std::env::temp_dir().join(format!("reviewal-launch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "x\n").unwrap();
        let root = dir.to_string_lossy().to_string();

        let request = Request::parse(
            &[root.clone(), format!("{root}/src/a.ts:7")],
            Path::new("/"),
        );
        assert_eq!(request.root, Some(dir.clone()));
        assert_eq!(request.file, Some((dir.join("src/a.ts"), Some(7))));

        // A file alone: review the repository around it.
        let request = Request::parse(&["src/a.ts".to_string()], &dir);
        assert_eq!(request.root, Some(dir.join("src")));
        assert_eq!(request.file, Some((dir.join("src/a.ts"), None)));

        // Nothing: the current folder.
        assert_eq!(Request::parse(&[], &dir).root, Some(dir.clone()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_request_survives_the_socket_format() {
        let request = Request {
            root: Some(PathBuf::from("/tmp/repo")),
            file: Some((PathBuf::from("/tmp/repo/src/a.ts"), Some(12))),
        };
        assert_eq!(Request::decode(&request.encode()), Some(request));
        let bare = Request {
            root: Some(PathBuf::from("/tmp/repo")),
            file: None,
        };
        assert_eq!(Request::decode(&bare.encode()), Some(bare));
    }
}
