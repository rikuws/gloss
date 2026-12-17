//! What a launch asks for, and handing it to an instance that is already running.
//!
//! `reviewal [folder] [file[:line[:column]]]` is how the `reviewal open` command starts the app.
//! A second launch forwards its request over a local socket and exits, so a repository keeps one
//! window. Local only: a Unix socket in a directory only this user can enter, never a network
//! port.

use std::path::{Path, PathBuf};

/// What a launch asks to see.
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
        // `path:10-20` is a range: its first line is where to land.
        let first = tail.split_once('-').map_or(tail, |(first, _)| first);
        let Ok(n) = first.parse::<u32>() else { break };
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
    /// The first argument that names nothing on disk. The `reviewal` command-line tool shares
    /// this app's name: when the app is the one found on PATH, `reviewal blame attach HEAD` (the
    /// post-commit hook) must end with a message, not open a window on every commit.
    ///
    /// Only a bare word counts (`blame`, `attach`, `HEAD`): something that reads as a path (it
    /// has a separator or an extension) may be a file the change deleted, which is worth
    /// opening to see what was removed.
    pub fn stray_argument(args: &[String], cwd: &Path) -> Option<String> {
        args.iter()
            .filter(|a| !a.starts_with('-'))
            .find(|arg| {
                let whole = cwd.join(arg.as_str());
                let bare = !arg.contains(['/', '\\', '.']);
                bare && !whole.exists() && !cwd.join(split_position(arg).0).exists()
            })
            .cloned()
    }

    /// The first option, if any: the app takes none, so each gets an answer instead of a window.
    pub fn option(args: &[String]) -> Option<&str> {
        args.iter().map(String::as_str).find(|a| a.starts_with('-'))
    }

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
                // The nearest folder that exists: the file itself may have been deleted.
                Some((file, _)) => file
                    .ancestors()
                    .skip(1)
                    .find(|dir| dir.is_dir())
                    .map(Path::to_path_buf),
                None => Some(cwd.to_path_buf()),
            };
        }
        request
    }

    /// The request as it crosses the socket: three NUL-separated fields (root, file, line).
    /// Paths cannot contain NUL, so nothing in a path can break the framing.
    #[cfg(unix)]
    fn encode(&self) -> Vec<u8> {
        use std::os::unix::ffi::OsStrExt;
        let mut out = Vec::new();
        let path = |p: Option<&PathBuf>| p.map(|p| p.as_os_str().as_bytes().to_vec());
        out.extend(path(self.root.as_ref()).unwrap_or_default());
        out.push(0);
        out.extend(path(self.file.as_ref().map(|(p, _)| p)).unwrap_or_default());
        out.push(0);
        let line = self.file.as_ref().and_then(|(_, line)| *line).unwrap_or(0);
        out.extend(line.to_string().into_bytes());
        out
    }

    #[cfg(unix)]
    fn decode(bytes: &[u8]) -> Option<Self> {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let mut fields = bytes.split(|b| *b == 0);
        let path = |b: &[u8]| (!b.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(b)));
        let root = path(fields.next()?);
        let file = path(fields.next()?);
        let line = std::str::from_utf8(fields.next()?)
            .ok()?
            .parse::<u32>()
            .ok()?;
        if fields.next().is_some() {
            return None;
        }
        Some(Request {
            root,
            file: file.map(|f| (f, Some(line).filter(|n| *n > 0))),
        })
    }
}

/// What starting up found: this is the instance, another one took the request, or there is no
/// way to tell here (each launch then gets its own window).
// Without a socket (not Unix) every launch is `Alone`.
/// What this launch turned out to be: the instance others forward to, one that forwarded its
/// request and should exit, or one with no socket to share.
#[cfg_attr(not(unix), allow(dead_code))]
pub enum Instance {
    Primary(Primary),
    Forwarded,
    Alone,
}

/// The requests later launches forward, and the socket they arrive on.
pub struct Primary {
    pub requests: futures::channel::mpsc::UnboundedReceiver<Request>,
    socket: Socket,
}

/// The bound socket file and what identifies it, so only our own file is removed at quit.
#[derive(Clone)]
pub struct Socket {
    #[cfg_attr(not(unix), allow(dead_code))]
    path: PathBuf,
    #[cfg_attr(not(unix), allow(dead_code))]
    identity: (u64, u64),
}

impl Primary {
    /// The socket, to release when the app quits.
    pub fn socket(&self) -> Socket {
        self.socket.clone()
    }
}

impl Socket {
    #[cfg(all(test, unix))]
    fn path(&self) -> &Path {
        &self.path
    }

    /// Remove the socket file if it is still the one this instance bound. Done under the same
    /// lock a starting instance holds, so a socket it has just bound in our place stays.
    pub fn release(&self) {
        #[cfg(unix)]
        single_instance::release(self);
    }
}

#[cfg(unix)]
mod single_instance {
    use super::{Instance, Primary, Request};
    use std::fs::{DirBuilder, File, OpenOptions, Permissions};
    use std::io::{Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// A request is two paths and a number.
    const MAX_REQUEST: u64 = 64 * 1024;
    const TIMEOUT: Duration = Duration::from_secs(2);
    const MAX_CONNECTIONS: usize = 16;
    /// Below the smallest `sun_path` (104 bytes on macOS), with room for the final NUL.
    const MAX_SOCKET_PATH: usize = 100;

    /// A directory only this user can enter, for the socket and its lock. Never the shared temp
    /// directory, and never named from an environment variable's text.
    fn runtime_dir() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("REVIEWAL_SOCKET_DIR") {
            return Some(PathBuf::from(path));
        }
        let dir = match std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
            Some(dir) => PathBuf::from(dir).join("reviewal"),
            None => {
                let home = PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty())?);
                if cfg!(target_os = "macos") {
                    home.join("Library/Application Support/Reviewal/run")
                } else {
                    home.join(".local/state/reviewal/run")
                }
            }
        };
        Some(dir)
    }

    fn prepare(dir: &Path) -> Option<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .ok()?;
        // An existing directory keeps its mode: make sure it is ours alone.
        std::fs::set_permissions(dir, Permissions::from_mode(0o700)).ok()
    }

    fn send(socket: &Path, request: &Request) -> bool {
        let Ok(mut stream) = UnixStream::connect(socket) else {
            return false;
        };
        stream.set_write_timeout(Some(TIMEOUT)).ok();
        stream.write_all(&request.encode()).is_ok()
    }

    fn receive(mut stream: UnixStream) -> Option<Request> {
        stream.set_read_timeout(Some(TIMEOUT)).ok();
        let mut bytes = Vec::new();
        // One byte more than allowed, to tell an oversized request from one that just fits:
        // it is refused whole, never acted on cut short.
        (&mut stream)
            .take(MAX_REQUEST + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_REQUEST {
            return None;
        }
        Request::decode(&bytes)
    }

    fn lock(dir: &Path) -> Option<File> {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(dir.join("reviewal.lock"))
            .ok()
            .filter(|f| f.lock().is_ok())
    }

    fn identity(path: &Path) -> Option<(u64, u64)> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        Some((meta.dev(), meta.ino()))
    }

    pub fn release(socket: &super::Socket) {
        let Some(dir) = socket.path.parent() else {
            return;
        };
        let _lock = lock(dir);
        if identity(&socket.path) == Some(socket.identity) {
            std::fs::remove_file(&socket.path).ok();
        }
    }

    /// Unix socket paths are short (104 bytes on macOS, 108 on Linux). When the private
    /// directory makes the path too long (a long user name), use `/tmp/reviewal-<uid>` instead,
    /// and only if it is a real directory that is ours alone.
    fn short_dir(private: &Path) -> Option<PathBuf> {
        let uid = std::fs::metadata(private).ok()?.uid();
        let dir = PathBuf::from(format!("/tmp/reviewal-{uid}"));
        match DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
        let meta = std::fs::symlink_metadata(&dir).ok()?;
        let ours = meta.is_dir() && meta.uid() == uid && meta.permissions().mode() & 0o077 == 0;
        ours.then_some(dir)
    }

    /// Forward `request` to the running instance, or become that instance.
    pub fn start(request: &Request) -> Instance {
        let Some(dir) = runtime_dir() else {
            return Instance::Alone;
        };
        if prepare(&dir).is_none() {
            return Instance::Alone;
        }
        let dir = if dir.join("reviewal.sock").as_os_str().len() < MAX_SOCKET_PATH {
            dir
        } else {
            match short_dir(&dir) {
                Some(dir) => dir,
                None => return Instance::Alone,
            }
        };
        let socket = dir.join("reviewal.sock");
        if send(&socket, request) {
            return Instance::Forwarded;
        }
        // Nobody answered. Two launches can get here together: the lock lets one at a time
        // decide, so neither removes a socket the other has just bound.
        let lock = lock(&dir);
        if lock.is_none() {
            return Instance::Alone;
        }
        if send(&socket, request) {
            return Instance::Forwarded;
        }
        // Still nobody: a socket file here is left over from a crash.
        std::fs::remove_file(&socket).ok();
        let Ok(listener) = UnixListener::bind(&socket) else {
            return Instance::Alone;
        };
        std::fs::set_permissions(&socket, Permissions::from_mode(0o600)).ok();
        let Some(identity) = identity(&socket) else {
            return Instance::Alone;
        };
        drop(lock);

        let (tx, requests) = futures::channel::mpsc::unbounded();
        let active = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                // One short-lived thread per connection, so a slow sender delays nobody else;
                // at most a handful at once, so a flood of connections cannot pile up threads.
                if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    active.fetch_sub(1, Ordering::SeqCst);
                    continue; // dropping the stream closes it
                }
                let (tx, active) = (tx.clone(), active.clone());
                std::thread::spawn(move || {
                    if let Some(request) = receive(stream) {
                        tx.unbounded_send(request).ok();
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Instance::Primary(Primary {
            requests,
            socket: super::Socket {
                path: socket,
                identity,
            },
        })
    }
}

#[cfg(unix)]
pub use single_instance::start;

#[cfg(not(unix))]
pub fn start(_: &Request) -> Instance {
    Instance::Alone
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

        // A CLI subcommand is not a path.
        let hook = [
            "blame".to_string(),
            "attach".to_string(),
            "HEAD".to_string(),
        ];
        assert_eq!(
            Request::stray_argument(&hook, &dir),
            Some("blame".to_string())
        );
        assert_eq!(
            Request::stray_argument(&[format!("{root}/src/a.ts:7")], &dir),
            None
        );
        assert_eq!(Request::stray_argument(&["src".to_string()], &dir), None);
        // A file the change deleted reads as a path: open the repository around it.
        let gone = ["src/gone/old.ts:3".to_string()];
        assert_eq!(Request::stray_argument(&gone, &dir), None);
        let request = Request::parse(&gone, &dir);
        assert_eq!(request.root, Some(dir.join("src")));
        assert_eq!(request.file, Some((dir.join("src/gone/old.ts"), Some(3))));
        assert_eq!(
            Request::option(&["src".into(), "--help".into()]),
            Some("--help")
        );
        assert_eq!(Request::option(&["src".into()]), None);

        // Nothing: the current folder.
        assert_eq!(Request::parse(&[], &dir).root, Some(dir.clone()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_request_survives_the_socket_format() {
        let request = Request {
            root: Some(PathBuf::from("/tmp/repo")),
            // A newline in a name is legal and must not break the framing.
            file: Some((PathBuf::from("/tmp/repo/src/odd\nname.ts"), Some(12))),
        };
        assert_eq!(Request::decode(&request.encode()), Some(request));
        let bare = Request {
            root: Some(PathBuf::from("/tmp/repo")),
            file: None,
        };
        assert_eq!(Request::decode(&bare.encode()), Some(bare));
        assert_eq!(Request::decode(b"/a\0/b\0x"), None);
        assert_eq!(Request::decode(b"/a\0/b\x001\0extra"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_second_launch_forwards_to_the_first() {
        use futures::StreamExt as _;
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("reviewal-sock-{}", std::process::id()));
        // No other test reads this variable.
        std::env::set_var("REVIEWAL_SOCKET_DIR", &dir);
        let first = Request {
            root: Some(PathBuf::from("/tmp/one")),
            file: None,
        };
        let Instance::Primary(mut primary) = start(&first) else {
            panic!("the first launch should become the instance");
        };
        let socket = primary.socket();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(socket.path()), 0o600);

        let second = Request {
            root: Some(PathBuf::from("/tmp/two")),
            file: Some((PathBuf::from("/tmp/two/a.rs"), Some(3))),
        };
        assert!(matches!(start(&second), Instance::Forwarded));
        let got = futures::executor::block_on(primary.requests.next());
        assert_eq!(got, Some(second));

        // A request over the limit is refused whole, and the listener keeps working.
        {
            use std::io::Write as _;
            let mut stream = std::os::unix::net::UnixStream::connect(socket.path()).unwrap();
            let mut big = b"/tmp/three\0".to_vec();
            big.extend(std::iter::repeat_n(b'a', 70 * 1024));
            big.extend(b"\x001");
            stream.write_all(&big).ok();
        }
        let third = Request {
            root: Some(PathBuf::from("/tmp/four")),
            file: None,
        };
        assert!(matches!(start(&third), Instance::Forwarded));
        let got = futures::executor::block_on(primary.requests.next());
        assert_eq!(got, Some(third));

        // Quitting removes our socket, but not one a newer instance bound in its place.
        std::fs::remove_file(socket.path()).unwrap();
        std::fs::write(socket.path(), b"someone else's").unwrap();
        socket.release();
        assert!(socket.path().exists());
        std::env::remove_var("REVIEWAL_SOCKET_DIR");
        std::fs::remove_dir_all(&dir).ok();
    }
}
