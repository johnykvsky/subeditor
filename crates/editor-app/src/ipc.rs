use std::fs::{self, File, TryLockError};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use editor_core::config::{config_dir, create_private_file};
use editor_core::IpcOpenRequest;

/// Unix domain socket paths must fit within `sun_path` (104 bytes on macOS, 108 on Linux).
/// Keep a safety margin for the terminating NUL.
const MAX_SOCKET_PATH_LEN: usize = 96;

fn socket_path_fits(path: &Path) -> bool {
    path.as_os_str().len() <= MAX_SOCKET_PATH_LEN
}

pub fn instance_socket_path() -> PathBuf {
    let dir = config_dir();
    let _ = fs::create_dir_all(&dir);
    let candidate = dir.join("instance.sock");
    if socket_path_fits(&candidate) {
        return candidate;
    }
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "user".into());
    // macOS temp dirs live under /var/folders/<...>/T, which can be long enough to overflow
    // sun_path; /tmp is always short and shared.
    let fallback = std::env::temp_dir().join(format!("subnotepad-{user}.sock"));
    if socket_path_fits(&fallback) {
        fallback
    } else {
        PathBuf::from("/tmp").join(format!("subnotepad-{user}.sock"))
    }
}

/// Kept inside `Document::wait_tokens` when `--wait` (`-w`) is active;
/// dropping it signals the waiting CLI process to exit cleanly.
struct WaitStreamOnDrop(UnixStream);

impl Drop for WaitStreamOnDrop {
    fn drop(&mut self) {
        let _ = self.0.write_all(b"ok\n");
        let _ = self.0.flush();
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// Whether a primary instance is listening. The probe connection sends nothing, which the
/// server reads as an empty request line and ignores.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn running_instance_alive() -> bool {
    UnixStream::connect(instance_socket_path()).is_ok()
}

/// Outcome of handing a request to a running instance.
#[derive(Debug, PartialEq, Eq)]
pub enum Forward {
    Delivered,
    /// Nothing is listening on the socket.
    NoInstance,
    /// An instance is running, but it didn't take the request.
    Failed(String),
}

/// How long a running instance may take to confirm that it received a request.
const ACK_TIMEOUT: Duration = Duration::from_secs(30);
const ACK: &str = "received\n";
const REFUSED: &str = "error\n";

/// Try sending `req` to an already-running primary subnotepad instance.
/// If `req.wait` is `true`, blocks until the remote tab is closed.
pub fn try_forward_to_running_instance(req: &IpcOpenRequest) -> Forward {
    let Ok(stream) = UnixStream::connect(instance_socket_path()) else {
        return Forward::NoInstance;
    };
    match forward_over(&stream, req) {
        Ok(()) => Forward::Delivered,
        Err(e) => Forward::Failed(e.to_string()),
    }
}

fn forward_over(mut stream: &UnixStream, req: &IpcOpenRequest) -> io::Result<()> {
    let mut out = BufWriter::new(stream);
    req.write_to(&mut out)?;
    drop(out);
    let _ = stream.shutdown(Shutdown::Write);

    stream.set_read_timeout(Some(ACK_TIMEOUT))?;
    // Byte by byte, so nothing after the reply is consumed
    let mut reply = Vec::new();
    let mut byte = [0u8; 1];
    while !reply.ends_with(b"\n") && reply.len() < 64 {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => reply.push(byte[0]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            // Versions up to 0.0.6 reply only once the waited-for tab is closed
            Err(_) if req.wait && reply.is_empty() && req.stdin_bytes.is_none() => break,
            Err(e) => return Err(e),
        }
    }
    if reply == REFUSED.as_bytes() {
        return Err(io::Error::other("the running window rejected the request"));
    }
    // Versions up to 0.0.6 close the connection without a word, and ignore piped text sent this way
    if reply.is_empty() && req.stdin_bytes.is_some() {
        return Err(io::Error::other("the running window did not reply"));
    }
    if req.wait && (reply.is_empty() || reply == ACK.as_bytes()) {
        stream.set_read_timeout(None)?;
        let _ = stream.read(&mut byte);
    }
    Ok(())
}

/// Proof of being the only primary instance: an exclusive lock on a file in the config directory,
/// released by the system when the process ends, however it ends.
pub struct PrimaryLock {
    _file: Option<File>,
}

fn try_lock_primary() -> Option<PrimaryLock> {
    let dir = config_dir();
    let _ = fs::create_dir_all(&dir);
    let Ok(file) = create_private_file(&dir.join("instance.lock")) else {
        return Some(PrimaryLock { _file: None });
    };
    match file.try_lock() {
        Ok(()) => Some(PrimaryLock { _file: Some(file) }),
        Err(TryLockError::WouldBlock) => None,
        // No locks on this filesystem: the socket is the only guard, as before
        Err(TryLockError::Error(_)) => Some(PrimaryLock { _file: None }),
    }
}

/// What this process should do with its request.
pub enum Startup {
    /// A running instance took it.
    Forwarded,
    /// Become the primary instance.
    Primary(PrimaryLock),
    /// A primary instance exists but can't take the request: open a separate window, which leaves
    /// the session and the socket alone.
    Standalone(String),
}

/// Forward `req` to the primary instance, or become it.
pub fn forward_or_become_primary(req: &IpcOpenRequest) -> Startup {
    // The lock is held but nothing listens while an instance is starting up or shutting down
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match try_forward_to_running_instance(req) {
            Forward::Delivered => return Startup::Forwarded,
            Forward::Failed(e) => return Startup::Standalone(e),
            Forward::NoInstance => {}
        }
        if let Some(lock) = try_lock_primary() {
            return Startup::Primary(lock);
        }
        if Instant::now() >= deadline {
            return Startup::Standalone("the running window is not responding".into());
        }
        thread::sleep(Duration::from_millis(40));
    }
}

/// RAII guard that removes the Unix domain socket file when the primary instance exits, and then
/// gives up the primary role.
pub struct IpcServerGuard {
    sock_path: Option<PathBuf>,
    _lock: PrimaryLock,
}

impl Drop for IpcServerGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.sock_path {
            let _ = fs::remove_file(p);
        }
    }
}

/// Bind the single-instance Unix socket and spawn a lightweight listener thread.
pub fn start_ipc_server<F>(lock: PrimaryLock, mut on_request: F) -> IpcServerGuard
where
    F: FnMut(IpcOpenRequest, Option<Arc<dyn Send + Sync>>) + Send + 'static,
{
    let sock_path = instance_socket_path();
    // Stale: whoever holds the lock is the only primary instance
    let _ = fs::remove_file(&sock_path);

    let Ok(listener) = UnixListener::bind(&sock_path) else {
        return IpcServerGuard {
            sock_path: None,
            _lock: lock,
        };
    };

    let _ = thread::Builder::new()
        .name("subnotepad-ipc".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                // Requests are served one at a time; a client that connects and stalls must not
                // block every later `subnotepad file` call
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                match IpcOpenRequest::read_from(&mut BufReader::new(&stream)) {
                    Ok((req, ack)) => {
                        if ack {
                            let _ = (&stream).write_all(ACK.as_bytes());
                        }
                        let wait_token: Option<Arc<dyn Send + Sync>> = if req.wait {
                            Some(Arc::new(WaitStreamOnDrop(stream)))
                        } else {
                            None
                        };
                        on_request(req, wait_token);
                    }
                    Err(_) => {
                        let _ = (&stream).write_all(REFUSED.as_bytes());
                    }
                }
            }
        });

    IpcServerGuard {
        sock_path: Some(sock_path),
        _lock: lock,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn request(files: Vec<PathBuf>, stdin: Option<Vec<u8>>, wait: bool) -> IpcOpenRequest {
        IpcOpenRequest {
            files: files.into_iter().map(|p| (p, Some(10), Some(2))).collect(),
            stdin_bytes: stdin,
            wait,
        }
    }

    /// One test, because the socket and the lock are shared by the whole process.
    #[test]
    fn requests_reach_the_single_primary_instance() {
        use std::os::unix::ffi::OsStringExt;

        editor_core::test_support::isolate_config_dir();
        assert_eq!(
            try_forward_to_running_instance(&request(vec![], None, false)),
            Forward::NoInstance
        );
        let Startup::Primary(lock) = forward_or_become_primary(&request(vec![], None, false))
        else {
            panic!("the first instance must become primary");
        };
        // Until it listens, others wait for it instead of taking over
        assert!(try_lock_primary().is_none());
        let (tx, rx) = mpsc::channel();
        let guard = start_ipc_server(lock, move |req, tok| tx.send((req, tok)).unwrap());
        let next = || rx.recv_timeout(Duration::from_secs(10)).unwrap();

        // More piped text than one JSON line may hold, and a file name that isn't UTF-8
        let name = PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/\xff.txt".to_vec()));
        let big = vec![b'x'; 40 << 20];
        let sent = request(vec![name.clone()], Some(big), false);
        assert!(matches!(
            forward_or_become_primary(&sent),
            Startup::Forwarded
        ));
        let (got, tok) = next();
        assert_eq!(got.files, [(name, Some(10), Some(2))]);
        assert!(got.stdin_bytes == sent.stdin_bytes && tok.is_none());

        // Garbage is refused without disturbing later requests
        let mut bad = UnixStream::connect(instance_socket_path()).unwrap();
        bad.write_all(b"nonsense\n").unwrap();
        let mut reply = String::new();
        bad.read_to_string(&mut reply).unwrap();
        assert_eq!(reply, REFUSED);

        // The format of versions up to 0.0.6
        let mut old = UnixStream::connect(instance_socket_path()).unwrap();
        let line = request(vec![], Some(b"piped".to_vec()), false)
            .to_json_line()
            .unwrap();
        old.write_all(line.as_bytes()).unwrap();
        assert_eq!(next().0.stdin_bytes.as_deref(), Some(&b"piped"[..]));

        // `--wait` returns once the tab is closed
        let waiting = thread::spawn(|| {
            try_forward_to_running_instance(&request(vec!["/tmp/a".into()], None, true))
        });
        let (got, tok) = next();
        assert!(got.wait);
        thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished());
        drop(tok);
        assert_eq!(waiting.join().unwrap(), Forward::Delivered);

        drop(guard);
        // A child process being spawned by another test may briefly hold a copy of the lock
        let deadline = Instant::now() + Duration::from_secs(2);
        while try_lock_primary().is_none() {
            assert!(Instant::now() < deadline, "the lock was not released");
            thread::sleep(Duration::from_millis(10));
        }
    }
}
