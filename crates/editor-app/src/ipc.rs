use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use editor_core::{config::config_dir, IpcOpenRequest};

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

/// Try sending `req` to an already-running primary subnotepad instance.
/// If `req.wait` is `true`, blocks until the remote tab is closed.
/// Returns `true` if delivered (caller should exit immediately).
pub fn try_forward_to_running_instance(req: &IpcOpenRequest) -> bool {
    let sock_path = instance_socket_path();
    let Ok(mut stream) = UnixStream::connect(&sock_path) else {
        return false;
    };
    let Ok(payload) = req.to_json_line() else {
        return false;
    };
    if stream.write_all(payload.as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);

    if req.wait {
        let mut ack = [0u8; 8];
        let _ = stream.read(&mut ack);
    }
    true
}

/// RAII guard that removes the Unix domain socket file when the primary instance exits.
pub struct IpcServerGuard {
    sock_path: Option<PathBuf>,
}

impl Drop for IpcServerGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.sock_path {
            let _ = fs::remove_file(p);
        }
    }
}

/// Bind the single-instance Unix socket and spawn a lightweight listener thread.
pub fn start_ipc_server<F>(mut on_request: F) -> IpcServerGuard
where
    F: FnMut(IpcOpenRequest, Option<Arc<dyn Send + Sync>>) + Send + 'static,
{
    let sock_path = instance_socket_path();
    // Safe to remove stale socket because `try_forward_to_running_instance` already checked liveness
    let _ = fs::remove_file(&sock_path);

    let Ok(listener) = UnixListener::bind(&sock_path) else {
        return IpcServerGuard { sock_path: None };
    };

    let _ = thread::Builder::new()
        .name("subnotepad-ipc".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                // Requests are served one at a time; a client that connects and stalls must not
                // block every later `subnotepad file` call
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut raw = String::new();
                let read_ok = {
                    let mut reader = BufReader::new((&stream).take(64 * 1024 * 1024));
                    reader.read_line(&mut raw).is_ok()
                };
                if read_ok {
                    if let Ok(req) = IpcOpenRequest::from_json_line(&raw) {
                        let wait_token: Option<Arc<dyn Send + Sync>> = if req.wait {
                            Some(Arc::new(WaitStreamOnDrop(stream)))
                        } else {
                            None
                        };
                        on_request(req, wait_token);
                    }
                }
            }
        });

    IpcServerGuard {
        sock_path: Some(sock_path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn test_unix_socket_roundtrip_and_wait_unblock() {
        let sock =
            std::env::temp_dir().join(format!("subnotepad_ipc_test_{}.sock", std::process::id()));
        let _ = fs::remove_file(&sock);

        let listener = UnixListener::bind(&sock).unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            if let Some(Ok(stream)) = listener.incoming().next() {
                let mut raw = String::new();
                BufReader::new(&stream).read_line(&mut raw).unwrap();
                let req = IpcOpenRequest::from_json_line(&raw).unwrap();
                let tok: Option<Arc<dyn Send + Sync>> = if req.wait {
                    Some(Arc::new(WaitStreamOnDrop(stream)))
                } else {
                    None
                };
                tx.send((req, tok)).unwrap();
            }
        });

        let sock_client = sock.clone();
        let client_handle = thread::spawn(move || {
            let mut client = UnixStream::connect(&sock_client).unwrap();
            let sent = IpcOpenRequest {
                files: vec![(PathBuf::from("/tmp/example.txt"), Some(10), Some(2))],
                stdin_bytes: Some(b"hello from stdin pipe".to_vec()),
                wait: true,
            };
            client
                .write_all(sent.to_json_line().unwrap().as_bytes())
                .unwrap();
            let _ = client.shutdown(Shutdown::Write);
            let mut ack = [0u8; 8];
            let n = client.read(&mut ack).unwrap();
            assert!(n > 0);
        });

        let (received, wait_tok) = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(received.wait);
        assert_eq!(received.files.len(), 1);
        assert_eq!(received.files[0].1, Some(10));
        assert_eq!(
            received.stdin_bytes.as_deref(),
            Some(&b"hello from stdin pipe"[..])
        );

        // Simulate user editing for 40ms then closing the tab (dropping `wait_tok`)
        let t0 = Instant::now();
        thread::sleep(Duration::from_millis(40));
        drop(wait_tok);

        client_handle.join().unwrap();
        assert!(t0.elapsed() >= Duration::from_millis(35));

        let _ = fs::remove_file(&sock);
    }
}
