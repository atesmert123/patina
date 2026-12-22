//! One running Patina per profile, and the command line's way of talking to it.
//!
//! A client connects to a private unix socket in the config folder, sends one line and
//! reads one line back. A lock file decides who owns the socket: the system releases the
//! lock when a process dies, so a socket left by a crash is recognised reliably.

const MAX_COMMAND: usize = 16 * 1024;

/// The address if `open` accepts it: only websites, never files or scripts.
pub fn open_url(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw.trim()).ok()?;
    let web = matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|host| !host.is_empty());
    let url: String = url.into();
    (web && url.len() < MAX_COMMAND - 16).then_some(url)
}

/// Check a command and bring it into its exact form.
fn parse(line: &str) -> Result<String, &'static str> {
    let line = line.trim();
    if line.contains(char::is_control) {
        return Err("error: invalid command");
    }
    match line.split_once(' ').unwrap_or((line, "")) {
        ("open", url) => open_url(url)
            .map(|url| format!("open {url}"))
            .ok_or("error: only http and https addresses can be opened"),
        ("new-window-focus" | "profiles" | "quit" | "ping", "") => Ok(line.into()),
        _ => Err("error: unknown command"),
    }
}

/// Send a command to the running Patina. `None` means none is running (or it does not
/// answer); otherwise the reply, which starts with `error:` when the command was refused.
pub fn send(cmd: &str) -> Option<String> {
    send_to(&crate::settings::config_dir()?, cmd)
}

/// The same for the Patina that runs with the profile in `dir`.
pub fn send_to(dir: &std::path::Path, cmd: &str) -> Option<String> {
    #[cfg(unix)]
    return imp::send(dir, cmd);
    #[cfg(not(unix))]
    {
        let _ = (dir, cmd, parse);
        None
    }
}

/// Become the running Patina and handle commands on a background thread. `ping` is
/// answered here and `open` addresses are already checked. Returns false when another
/// Patina owns this profile, or the socket could not be made.
pub fn listen(on_cmd: impl Fn(String) -> String + Send + 'static) -> bool {
    #[cfg(unix)]
    return crate::settings::config_dir().is_some_and(|dir| listen_in(&dir, on_cmd).is_some());
    #[cfg(not(unix))]
    {
        let _ = on_cmd;
        false
    }
}

/// Listen in a folder that is not this process's profile, until the result is told to `stop`.
pub fn listen_in(dir: &std::path::Path, on_cmd: impl Fn(String) -> String + Send + 'static) -> Option<Listening> {
    #[cfg(unix)]
    return imp::listen(dir, on_cmd).map(|(stop, socket)| Listening { stop, socket });
    #[cfg(not(unix))]
    {
        let _ = (dir, on_cmd);
        None
    }
}

pub struct Listening {
    #[cfg(unix)]
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(unix)]
    socket: std::path::PathBuf,
}

impl Listening {
    /// Give up the socket and the lock.
    pub fn stop(self) {
        #[cfg(unix)]
        {
            self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            // Wakes the thread, which is waiting for a client.
            let _ = std::os::unix::net::UnixStream::connect(&self.socket);
        }
    }
}

#[cfg(unix)]
mod imp {
    use super::{parse, MAX_COMMAND};
    use std::fs::{self, File, Permissions, TryLockError};
    use std::io::{self, ErrorKind, Read, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// How long a client may take to send its command.
    const COMMAND_TIME: Duration = Duration::from_secs(2);
    /// How long a client waits for the reply.
    const REPLY_TIME: Duration = Duration::from_secs(5);
    /// `sun_path` holds 104 bytes on macOS (108 on Linux), including the final zero.
    const MAX_PATH: usize = 103;
    const MAX_CLIENTS: usize = 16;

    /// Usually `patina.sock` in the config folder. If that path is too long for a socket,
    /// a private folder in the temporary folder, named after the config folder.
    fn socket_path(dir: &Path) -> Option<PathBuf> {
        let path = dir.join("patina.sock");
        if path.as_os_str().len() <= MAX_PATH {
            return Some(path);
        }
        let owner = fs::metadata(dir).ok()?.uid();
        // FNV-1a, because it must be the same in every build of Patina.
        let hash = dir
            .as_os_str()
            .as_bytes()
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3));
        [std::env::temp_dir(), PathBuf::from("/tmp")].into_iter().find_map(|base| {
            let folder = base.join(format!("patina-{hash:016x}"));
            let path = folder.join("s");
            if path.as_os_str().len() > MAX_PATH {
                return None;
            }
            let _ = fs::DirBuilder::new().mode(0o700).create(&folder);
            // In a shared /tmp somebody else could have made the folder first.
            let metadata = fs::symlink_metadata(&folder).ok()?;
            (metadata.is_dir() && metadata.uid() == owner && metadata.mode() & 0o077 == 0).then_some(path)
        })
    }

    pub fn send(dir: &Path, cmd: &str) -> Option<String> {
        let command = match parse(cmd) {
            Ok(command) => command,
            Err(error) => return Some(error.into()),
        };
        let mut stream = UnixStream::connect(socket_path(dir)?).ok()?;
        let _ = stream.set_write_timeout(Some(COMMAND_TIME));
        stream.write_all(format!("{command}\n").as_bytes()).ok()?;
        match read_line(&mut stream, REPLY_TIME) {
            Ok(reply) => Some(reply),
            // Closed without a reply: Patina was already quitting when it took the command.
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => Some(String::new()),
            Err(_) => None,
        }
    }

    pub fn listen(dir: &Path, on_cmd: impl Fn(String) -> String + Send + 'static) -> Option<(Arc<AtomicBool>, PathBuf)> {
        match bind(dir) {
            Ok((lock, listener)) => {
                let (stop, socket) = (Arc::new(AtomicBool::new(false)), socket_path(dir)?);
                let (stopped, path) = (stop.clone(), socket.clone());
                std::thread::Builder::new()
                    .name("patina-instance".into())
                    .spawn(move || {
                        let _lock = lock;
                        accept(listener, Arc::new(Mutex::new(on_cmd)), &stopped);
                        let _ = fs::remove_file(path);
                    })
                    .ok()?;
                Some((stop, socket))
            }
            Err(error) => {
                eprintln!("Patina does not accept commands: {error}");
                None
            }
        }
    }

    fn bind(dir: &Path) -> io::Result<(File, UnixListener)> {
        fs::create_dir_all(dir)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(dir.join("patina.lock"))?;
        let path = socket_path(dir)
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "no usable place for the socket"))?;
        let running = match lock.try_lock() {
            Ok(()) => false,
            Err(TryLockError::WouldBlock) => true,
            // Some network drives have no locks; then ask whether anybody answers.
            Err(TryLockError::Error(_)) => UnixStream::connect(&path).is_ok(),
        };
        if running {
            return Err(io::Error::new(ErrorKind::AddrInUse, "Patina is already running"));
        }
        // We hold the lock, so an existing socket is left over from a crash.
        match fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, Permissions::from_mode(0o600))?;
        Ok((lock, listener))
    }

    fn accept<F: Fn(String) -> String + Send + 'static>(listener: UnixListener, on_cmd: Arc<Mutex<F>>, stop: &AtomicBool) {
        let clients = Arc::new(AtomicUsize::new(0));
        for stream in listener.incoming() {
            if stop.load(Ordering::SeqCst) { return; }
            let Ok(stream) = stream else {
                // For example out of file handles: wait instead of spinning.
                std::thread::sleep(Duration::from_millis(200));
                continue;
            };
            // Each client has its own thread, so a silent one can't hold up the others.
            if clients.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
                clients.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            let on_cmd = on_cmd.clone();
            let counter = Slot(clients.clone());
            let _ = std::thread::Builder::new().name("patina-command".into()).spawn(move || {
                let _counter = counter;
                serve(stream, &on_cmd);
            });
        }
    }

    /// Frees the client's place, also when its thread could not start or panicked.
    struct Slot(Arc<AtomicUsize>);
    impl Drop for Slot {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn serve<F: Fn(String) -> String>(mut stream: UnixStream, on_cmd: &Mutex<F>) {
        let Ok(line) = read_line(&mut stream, COMMAND_TIME) else { return };
        let reply = match parse(&line) {
            Ok(command) if command == "ping" => "pong".into(),
            Ok(command) => on_cmd.lock().unwrap_or_else(|error| error.into_inner())(command),
            Err(error) => error.into(),
        };
        let _ = stream.set_write_timeout(Some(COMMAND_TIME));
        let _ = stream.write_all(format!("{}\n", reply.replace(['\n', '\r'], " ")).as_bytes());
    }

    /// Read up to the line end. The time limit covers the whole line, so sending one byte
    /// at a time does not extend it.
    fn read_line(stream: &mut UnixStream, limit: Duration) -> io::Result<String> {
        let deadline = Instant::now() + limit;
        let mut line = Vec::new();
        let mut buffer = [0; 1024];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ErrorKind::TimedOut.into());
            }
            // macOS refuses this once the other side has closed; reading can't block then.
            let _ = stream.set_read_timeout(Some(left));
            let count = match stream.read(&mut buffer) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(count) => count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if let Some(end) = buffer[..count].iter().position(|byte| *byte == b'\n') {
                line.extend_from_slice(&buffer[..end]);
                return String::from_utf8(line).map_err(|_| ErrorKind::InvalidData.into());
            }
            line.extend_from_slice(&buffer[..count]);
            if line.len() > MAX_COMMAND {
                return Err(ErrorKind::InvalidData.into());
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::mpsc::channel;

        fn folder(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!("pi-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            dir
        }

        #[test]
        fn commands_arrive_and_are_checked() {
            let dir = folder("cmd");
            assert_eq!(send(&dir, "ping"), None);
            let (tx, rx) = channel();
            assert!(listen(&dir, move |command| {
                tx.send(command.clone()).unwrap();
                format!("ok\n{command}")
            }).is_some());
            assert_eq!(send(&dir, "ping").as_deref(), Some("pong"));
            assert_eq!(send(&dir, "open https://Example.com/a b").as_deref(), Some("ok open https://example.com/a%20b"));
            assert_eq!(rx.recv().unwrap(), "open https://example.com/a%20b");
            for bad in ["open file:///etc/passwd", "open javascript:alert(1)", "open", "open patina://settings",
                "ping\nquit", "quit now", "", "rm"] {
                assert!(send(&dir, bad).unwrap().starts_with("error:"), "{bad}");
            }
            // The server checks too, not only the client.
            let mut raw = UnixStream::connect(socket_path(&dir).unwrap()).unwrap();
            raw.write_all(b"open file:///etc/passwd\n").unwrap();
            assert!(read_line(&mut raw, COMMAND_TIME).unwrap().starts_with("error:"));
            assert!(rx.try_recv().is_err());
            let mode = fs::metadata(socket_path(&dir).unwrap()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            // A second instance must not take over.
            assert!(listen(&dir, |_| "second".into()).is_none());
            assert_eq!(send(&dir, "new-window-focus").as_deref(), Some("ok new-window-focus"));
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn socket_of_a_crashed_instance_is_replaced() {
            let dir = folder("stale");
            drop(UnixListener::bind(dir.join("patina.sock")).unwrap());
            assert!(dir.join("patina.sock").exists());
            assert_eq!(send(&dir, "ping"), None);
            assert!(listen(&dir, |_| "ok".into()).is_some());
            assert_eq!(send(&dir, "ping").as_deref(), Some("pong"));
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn a_stopped_listener_makes_room() {
            let dir = folder("stop");
            let stop = crate::instance::listen_in(&dir, |_| "ok".into()).unwrap();
            assert_eq!(send(&dir, "ping").as_deref(), Some("pong"));
            stop.stop();
            let free = (0..100).any(|_| { std::thread::sleep(Duration::from_millis(10)); listen(&dir, |_| "ok".into()).is_some() });
            assert!(free);
            assert_eq!(send(&dir, "ping").as_deref(), Some("pong"));
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn silent_and_flooding_clients_do_not_block() {
            let dir = folder("silent");
            assert!(listen(&dir, |_| "ok".into()).is_some());
            let silent: Vec<_> = (0..3).map(|_| UnixStream::connect(socket_path(&dir).unwrap()).unwrap()).collect();
            let started = Instant::now();
            assert_eq!(send(&dir, "ping").as_deref(), Some("pong"));
            assert!(started.elapsed() < Duration::from_secs(1));
            let mut flood = UnixStream::connect(socket_path(&dir).unwrap()).unwrap();
            let _ = flood.write_all(&[b'x'; 3 * MAX_COMMAND]);
            assert!(read_line(&mut flood, REPLY_TIME).is_err());
            // The silent ones are dropped after the time limit.
            for mut stream in silent {
                assert_eq!(read_line(&mut stream, REPLY_TIME).unwrap_err().kind(), ErrorKind::UnexpectedEof);
            }
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn long_folders_use_a_short_private_path() {
            let dir = folder("long").join("x".repeat(120));
            assert!(listen(&dir, |_| "ok".into()).is_some());
            let path = socket_path(&dir).unwrap();
            assert!(path.as_os_str().len() <= MAX_PATH && !path.starts_with(&dir));
            assert_eq!(fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777, 0o700);
            assert_eq!(send(&dir, "quit").as_deref(), Some("ok"));
            let _ = fs::remove_dir_all(path.parent().unwrap());
            let _ = fs::remove_dir_all(dir.parent().unwrap());
        }
    }
}
