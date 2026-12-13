use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcHandoffMessage {
    pub token: String,
    pub activate: bool,
    pub commands: Option<String>,
}

pub trait IpcBackend {
    fn endpoint_description(&self) -> String;
}

pub struct SingleInstanceServer {
    _lock: PlatformLock,
    ipc_info_file: Option<PathBuf>,
    #[cfg(unix)]
    sock_path: Option<PathBuf>,
}

impl Drop for SingleInstanceServer {
    fn drop(&mut self) {
        if let Some(ref p) = self.ipc_info_file {
            let _ = std::fs::remove_file(p);
        }
        #[cfg(unix)]
        if let Some(ref p) = self.sock_path {
            let _ = std::fs::remove_file(p);
        }
    }
}

pub enum InstanceAcquireResult {
    Primary {
        server: SingleInstanceServer,
        receiver: std::sync::mpsc::Receiver<IpcHandoffMessage>,
    },
    ForwardedToExisting,
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::net::{TcpListener, TcpStream};
    use std::time::{SystemTime, UNIX_EPOCH};

    const ERROR_ALREADY_EXISTS: u32 = 183;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *const c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> *mut c_void;
        fn GetLastError() -> u32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    pub struct PlatformLock {
        handle: *mut c_void,
    }

    // The mutex handle is an OS kernel handle safe to release from drop on exit.
    unsafe impl Send for PlatformLock {}
    unsafe impl Sync for PlatformLock {}

    impl Drop for PlatformLock {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    CloseHandle(self.handle);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn try_acquire_or_forward(
        ipc_dir: &Path,
        scope_name: &str,
        commands: Option<String>,
    ) -> Result<InstanceAcquireResult, String> {
        std::fs::create_dir_all(ipc_dir)
            .map_err(|e| format!("Failed to prepare IPC folder {}: {e}", ipc_dir.display()))?;
        let sanitized: String = scope_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let mutex_name = to_wide_null(&format!("Local\\{sanitized}_SingleInstance_v1"));
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
        if handle.is_null() {
            return Err("CreateMutexW returned null handle.".to_string());
        }
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

        if already_exists {
            unsafe {
                CloseHandle(handle);
            }
            let info_file = ipc_dir.join(format!("{sanitized}.ipc"));
            for _ in 0..25 {
                if let Ok(raw) = std::fs::read_to_string(&info_file) {
                    let mut lines = raw.lines();
                    if let (Some(port_s), Some(token)) = (lines.next(), lines.next()) {
                        if let Ok(port) = port_s.trim().parse::<u16>() {
                            let addr = format!("127.0.0.1:{port}");
                            if let Ok(mut stream) = TcpStream::connect_timeout(
                                &addr.parse().unwrap(),
                                Duration::from_millis(250),
                            ) {
                                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                                let msg = IpcHandoffMessage {
                                    token: token.trim().to_string(),
                                    activate: true,
                                    commands: commands.clone(),
                                };
                                let line =
                                    serde_json::to_string(&msg).map_err(|e| e.to_string())?;
                                if stream.write_all(format!("{line}\n").as_bytes()).is_ok() {
                                    let mut reader = BufReader::new(stream);
                                    let mut ack = String::new();
                                    let _ = reader.read_line(&mut ack);
                                    return Ok(InstanceAcquireResult::ForwardedToExisting);
                                }
                            }
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            return Err(
                "Another FFsake Runner instance is running, but its IPC channel did not respond."
                    .to_string(),
            );
        }

        let lock = PlatformLock { handle };
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("Failed to bind single-instance IPC port: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let token = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let info_file = ipc_dir.join(format!("{sanitized}.ipc"));
        std::fs::write(&info_file, format!("{port}\n{token}\n"))
            .map_err(|e| format!("Failed to write IPC file: {e}"))?;

        let (tx, rx) = std::sync::mpsc::channel();
        let expected_token = token;
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut stream) = conn else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let Ok(cloned) = stream.try_clone() else {
                    continue;
                };
                let mut reader = BufReader::new(cloned.take(1024 * 1024));
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok() {
                    if let Ok(msg) = serde_json::from_str::<IpcHandoffMessage>(line.trim()) {
                        if msg.token == expected_token {
                            let _ = stream.write_all(b"OK\n");
                            let _ = tx.send(msg);
                        }
                    }
                }
            }
        });

        Ok(InstanceAcquireResult::Primary {
            server: SingleInstanceServer {
                _lock: lock,
                ipc_info_file: Some(info_file),
            },
            receiver: rx,
        })
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::fs::OpenOptions;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixListener;
    use std::os::unix::net::UnixStream;

    pub struct PlatformLock {
        _file: std::fs::File,
    }

    pub fn try_acquire_or_forward(
        ipc_dir: &Path,
        scope_name: &str,
        commands: Option<String>,
    ) -> Result<InstanceAcquireResult, String> {
        let base_dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| ipc_dir.to_path_buf());
        std::fs::create_dir_all(&base_dir)
            .map_err(|e| format!("Failed to prepare IPC folder {}: {e}", base_dir.display()))?;

        let sanitized: String = scope_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let uid = unsafe { libc::getuid() };
        let lock_path = base_dir.join(format!("{sanitized}-{uid}.lock"));
        let sock_path = base_dir.join(format!("{sanitized}-{uid}.sock"));

        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| format!("Failed to open lock file {}: {e}", lock_path.display()))?;

        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            for _ in 0..25 {
                if let Ok(mut stream) = UnixStream::connect(&sock_path) {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let msg = IpcHandoffMessage {
                        token: String::new(),
                        activate: true,
                        commands: commands.clone(),
                    };
                    let line = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
                    if stream.write_all(format!("{line}\n").as_bytes()).is_ok() {
                        let mut reader = BufReader::new(stream);
                        let mut ack = String::new();
                        let _ = reader.read_line(&mut ack);
                        return Ok(InstanceAcquireResult::ForwardedToExisting);
                    }
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            return Err(
                "Another FFsake Runner instance is running, but its socket did not respond."
                    .to_string(),
            );
        }

        let _ = std::fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path)
            .map_err(|e| format!("Failed to bind IPC socket {}: {e}", sock_path.display()))?;

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut stream) = conn else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let Ok(cloned) = stream.try_clone() else {
                    continue;
                };
                let mut reader = BufReader::new(cloned.take(1024 * 1024));
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok() {
                    if let Ok(msg) = serde_json::from_str::<IpcHandoffMessage>(line.trim()) {
                        let _ = stream.write_all(b"OK\n");
                        let _ = tx.send(msg);
                    }
                }
            }
        });

        Ok(InstanceAcquireResult::Primary {
            server: SingleInstanceServer {
                _lock: PlatformLock { _file: file },
                ipc_info_file: None,
                sock_path: Some(sock_path),
            },
            receiver: rx,
        })
    }
}

pub use platform::PlatformLock;

pub fn acquire_or_forward(
    ipc_dir: &Path,
    scope_name: &str,
    commands: Option<String>,
) -> Result<InstanceAcquireResult, String> {
    platform::try_acquire_or_forward(ipc_dir, scope_name, commands)
}
