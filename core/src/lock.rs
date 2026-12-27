use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct LockInfo {
    pid: u32,
    session_id: String,
    acquired_at: String,
}

#[derive(Debug)]
pub enum LockError {
    Held { session_id: String, pid: u32 },
    Busy,
    Io(std::io::Error),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::Held { session_id, pid } => {
                write!(f, "Lock held by session {session_id} (pid {pid})")
            }
            LockError::Busy => write!(f, "Another computer-use session holds the desktop lock"),
            LockError::Io(e) => write!(f, "IO error: {e}"),
        }
    }
}

impl std::error::Error for LockError {}

impl From<std::io::Error> for LockError {
    fn from(e: std::io::Error) -> Self {
        LockError::Io(e)
    }
}

pub struct ComputerUseLock {
    path: PathBuf,
    // Keep the OS lock held while Drop removes our compatibility marker.
    _guard: File,
}

impl ComputerUseLock {
    pub fn acquire(session_id: &str, config_dir: &Path) -> Result<Self, LockError> {
        let parent = config_dir
            .parent()
            .ok_or_else(|| std::io::Error::other("config_dir has no parent"))?;
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        fs::create_dir_all(config_dir)?;
        // All clients under this config root must lock the same file. Keep the
        // file in place even after release so no process locks a replaced inode.
        let guard = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(parent.join("computer-use.guard"))?;
        match guard.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(LockError::Busy),
            Err(TryLockError::Error(err)) => return Err(err.into()),
        }

        // Keep recognizing the completed PID markers used by older clients.
        let path = config_dir.join("computer-use.lock");
        let other_dir = if config_dir.ends_with("agentboster-desktop") {
            parent.join("agentboster-cli")
        } else {
            parent.join("agentboster-desktop")
        };
        for marker in [&path, &other_dir.join("computer-use.lock")] {
            if let Ok(contents) = fs::read_to_string(marker)
                && let Ok(info) = serde_json::from_str::<LockInfo>(&contents)
                && process_alive(info.pid)
            {
                return Err(LockError::Held {
                    session_id: info.session_id,
                    pid: info.pid,
                });
            }
        }

        let info = LockInfo {
            pid: std::process::id(),
            session_id: session_id.to_string(),
            acquired_at: chrono::Utc::now().to_rfc3339(),
        };
        let mut marker = tempfile::NamedTempFile::new_in(config_dir)?;
        marker.write_all(serde_json::to_string(&info).unwrap().as_bytes())?;
        marker.persist(&path).map_err(|err| err.error)?;

        Ok(Self {
            path,
            _guard: guard,
        })
    }
}

impl Drop for ComputerUseLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(target_os = "windows")]
fn process_alive(pid: u32) -> bool {
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .map(|o| {
            let out = String::from_utf8_lossy(&o.stdout);
            out.contains(&pid.to_string())
        })
        .unwrap_or(false)
}

#[cfg(not(any(unix, target_os = "windows")))]
fn process_alive(_pid: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn cli_and_desktop_compete_for_the_same_lock() {
        let root = tempfile::tempdir().unwrap();
        let ready = Barrier::new(2);
        let checked = Barrier::new(2);
        let winners = std::thread::scope(|scope| {
            let start = |app| {
                let dir = root.path().join(app);
                let ready = &ready;
                let checked = &checked;
                scope.spawn(move || {
                    ready.wait();
                    let lock = ComputerUseLock::acquire(app, &dir);
                    checked.wait();
                    lock.is_ok()
                })
            };
            let cli = start("agentboster-cli");
            let desktop = start("agentboster-desktop");
            usize::from(cli.join().unwrap()) + usize::from(desktop.join().unwrap())
        });
        assert_eq!(winners, 1);
        let _lock = ComputerUseLock::acquire("next", &root.path().join("agentboster-cli")).unwrap();
    }

    #[test]
    fn guard_excludes_clients_before_a_pid_marker_exists() {
        let root = tempfile::tempdir().unwrap();
        let guard = File::create(root.path().join("computer-use.guard")).unwrap();
        guard.try_lock().unwrap();
        for client in ["agentboster-cli", "agentboster-desktop"] {
            assert!(matches!(
                ComputerUseLock::acquire(client, &root.path().join(client)),
                Err(LockError::Busy)
            ));
        }
    }

    #[test]
    fn acquire_and_release() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("agentboster-cli");
        let lock_path = dir.join("computer-use.lock");
        {
            let lock = ComputerUseLock::acquire("session-1", &dir).unwrap();
            assert!(lock_path.exists());
            drop(lock);
        }
        assert!(!lock_path.exists());
    }

    #[test]
    fn same_session_cannot_double_acquire() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("agentboster-cli");
        let _lock = ComputerUseLock::acquire("session-1", &dir).unwrap();
        let result = ComputerUseLock::acquire("session-2", &dir);
        assert!(result.is_err());
    }

    #[test]
    fn stale_lock_is_reclaimed() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("agentboster-cli");
        let lock_path = dir.join("computer-use.lock");
        let info = LockInfo {
            pid: 999_999_999,
            session_id: "old-session".to_string(),
            acquired_at: "2020-01-01T00:00:00Z".to_string(),
        };
        fs::create_dir_all(&dir).unwrap();
        fs::write(&lock_path, serde_json::to_string(&info).unwrap()).unwrap();

        let lock = ComputerUseLock::acquire("new-session", &dir);
        assert!(lock.is_ok());
    }

    #[test]
    fn lock_error_display() {
        let err = LockError::Held {
            session_id: "s1".to_string(),
            pid: 42,
        };
        assert!(err.to_string().contains("s1"));
        assert!(err.to_string().contains("42"));
    }
}
