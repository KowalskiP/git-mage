//! Embedded general-purpose terminals (SPEC §M5): spawn the user's login shell
//! in a pty rooted at a repo directory, stream output to the UI, accept input,
//! resize, and kill. Multiple independent sessions can run at once.
//!
//! Mirrors the pty plumbing of `supervisor.rs` but is shell-agnostic and carries
//! no agent/worktree semantics — events use the `term:*` namespace.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::error::{AppError, AppResult};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TermSession {
    pub id: String,
    pub cwd: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
}

struct Running {
    session: TermSession,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    stop: Arc<AtomicBool>,
    /// Recent raw output (capped) so reopening a session shows scrollback.
    buffer: Arc<Mutex<TerminalBuffer>>,
}

const BUFFER_CAP: usize = 256 * 1024;

#[derive(Default)]
pub struct Terminals {
    sessions: Mutex<HashMap<String, Running>>,
}

#[derive(Serialize, Clone)]
pub(crate) struct OutputEvent {
    pub(crate) id: String,
    pub(crate) sequence: u64,
    pub(crate) data: Vec<u8>,
}

#[derive(Clone, Default, Serialize)]
pub struct TerminalBuffer {
    sequence: u64,
    data: Vec<u8>,
    pub(crate) exited: bool,
}

impl TerminalBuffer {
    pub(crate) fn append(&mut self, data: &[u8]) -> u64 {
        self.sequence += 1;
        self.data.extend_from_slice(data);
        if self.data.len() > BUFFER_CAP {
            let cut = self.data.len() - BUFFER_CAP;
            // Do not start a restored UTF-8 stream halfway through a code point.
            let cut = cut + self.data[cut..].iter().take_while(|byte| (**byte & 0xc0) == 0x80).count();
            self.data.drain(..cut);
        }
        self.sequence
    }
}

/// The user's login shell, falling back to a sensible default per platform.
pub(crate) fn default_shell() -> String {
    if let Ok(sh) = std::env::var("SHELL") {
        if !sh.is_empty() {
            return sh;
        }
    }
    if cfg!(windows) {
        "powershell.exe".into()
    } else {
        "/bin/bash".into()
    }
}

pub(crate) fn shell_arguments(shell: &str) -> Vec<String> {
    if !cfg!(windows) && shell.ends_with("sh") {
        vec!["-l".into()]
    } else {
        Vec::new()
    }
}

impl Terminals {
    /// Spawn a login shell in a pty with cwd=`cwd`, streaming output via
    /// `term:output` and a `term:exited` event on EOF. `title` is a UI label.
    pub fn open(&self, app: &AppHandle, cwd: &str, title: &str) -> AppResult<TermSession> {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::Msg(format!("openpty: {e}")))?;

        let shell = default_shell();
        let mut cmd = CommandBuilder::new(&shell);
        for argument in shell_arguments(&shell) {
            cmd.arg(argument);
        }
        cmd.cwd(cwd);
        // portable-pty starts with an empty env; inherit ours and advertise a tty.
        for (k, v) in std::env::vars() {
            cmd.env(k, v);
        }
        cmd.env("TERM", "xterm-256color");

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::Msg(format!("spawn {shell}: {e}")))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| AppError::Msg(format!("reader: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| AppError::Msg(format!("writer: {e}")))?;

        let id = format!(
            "t{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let stop = Arc::new(AtomicBool::new(false));
        let buffer = Arc::new(Mutex::new(TerminalBuffer::default()));

        let app2 = app.clone();
        let id2 = id.clone();
        let stop2 = stop.clone();
        let buffer2 = buffer.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let data = &buf[..n];
                        let sequence = buffer2.lock().unwrap().append(data);
                        let _ = app2.emit(
                            "term:output",
                            OutputEvent {
                                id: id2.clone(),
                                sequence,
                                data: data.to_vec(),
                            },
                        );
                    }
                }
            }
            buffer2.lock().unwrap().exited = true;
            stop2.store(true, Ordering::Relaxed);
            let _ = app2.emit("term:exited", id2.clone());
        });

        let session = TermSession {
            id: id.clone(),
            cwd: cwd.to_string(),
            title: title.to_string(),
            process: None,
        };
        self.sessions.lock().unwrap().insert(
            id,
            Running {
                session: session.clone(),
                child,
                writer,
                master: pair.master,
                stop,
                buffer,
            },
        );
        Ok(session)
    }

    /// Captured scrollback for a session (to prime the terminal on (re)open).
    pub fn buffer(&self, id: &str) -> TerminalBuffer {
        let map = self.sessions.lock().unwrap();
        map.get(id)
            .map(|r| r.buffer.lock().unwrap().clone())
            .unwrap_or_default()
    }

    pub fn write(&self, id: &str, data: &str) -> AppResult<()> {
        let mut map = self.sessions.lock().unwrap();
        let r = map
            .get_mut(id)
            .ok_or_else(|| AppError::Msg("no such terminal".into()))?;
        r.writer
            .write_all(data.as_bytes())
            .map_err(|e| AppError::Msg(format!("write: {e}")))?;
        let _ = r.writer.flush();
        Ok(())
    }

    pub fn resize(&self, id: &str, rows: u16, cols: u16) -> AppResult<()> {
        let map = self.sessions.lock().unwrap();
        if let Some(r) = map.get(id) {
            r.master
                .resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| AppError::Msg(format!("resize: {e}")))?;
        }
        Ok(())
    }

    pub fn kill(&self, id: &str) -> AppResult<()> {
        if let Some(mut r) = self.sessions.lock().unwrap().remove(id) {
            r.stop.store(true, Ordering::Relaxed);
            let _ = r.child.kill();
        }
        Ok(())
    }

    pub fn list(&self) -> Vec<TermSession> {
        #[cfg(windows)]
        let processes = process_snapshot();
        let map = self.sessions.lock().unwrap();
        let mut sessions: Vec<_> = map
            .values()
            .map(|running| {
                let session = running.session.clone();
                #[cfg(windows)]
                let session = {
                    let mut session = session;
                    if !running.stop.load(Ordering::Relaxed) {
                        session.process = running
                            .child
                            .process_id()
                            .and_then(|pid| terminal_process(&processes, pid))
                            .map(str::to_owned);
                    }
                    session
                };
                session
            })
            .collect();
        sessions.sort_by(|left, right| left.id.cmp(&right.id));
        sessions
    }
}

#[cfg(any(windows, test))]
#[derive(Default)]
struct ProcessSnapshot {
    children: HashMap<u32, Vec<(u32, String)>>,
}

#[cfg(any(windows, test))]
fn terminal_process(snapshot: &ProcessSnapshot, shell: u32) -> Option<&str> {
    let mut pending = vec![(shell, 0usize)];
    let mut seen = std::collections::HashSet::new();
    let mut best = None;
    while let Some((parent, depth)) = pending.pop() {
        if !seen.insert(parent) {
            continue;
        }
        if let Some(children) = snapshot.children.get(&parent) {
            for (id, name) in children {
                if name.is_empty()
                    || matches!(
                        name.to_ascii_lowercase().as_str(),
                        "conhost" | "openconsole" | "winpty-agent"
                    )
                {
                    continue;
                }
                pending.push((*id, depth + 1));
                if name.eq_ignore_ascii_case("git-bash") {
                    continue;
                }
                let candidate = (depth + 1, *id, name.as_str());
                best = Some(best.map_or(candidate, |previous| std::cmp::max(previous, candidate)));
            }
        }
    }
    best.map(|(_, _, name)| name)
}

#[cfg(windows)]
fn process_snapshot() -> ProcessSnapshot {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut snapshot = ProcessSnapshot::default();
    // The snapshot owns one Win32 handle. The entry is initialized with its
    // required ABI size before passing it to the process enumeration functions.
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return snapshot;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut valid = Process32FirstW(handle, &mut entry);
        while valid != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|&value| value == 0)
                .unwrap_or(entry.szExeFile.len());
            let mut name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if name.to_ascii_lowercase().ends_with(".exe") {
                name.truncate(name.len() - 4);
            }
            snapshot
                .children
                .entry(entry.th32ParentProcessID)
                .or_default()
                .push((entry.th32ProcessID, name));
            valid = Process32NextW(handle, &mut entry);
        }
        CloseHandle(handle);
    }
    snapshot
}

#[cfg(test)]
mod tests {
    #[test]
    fn scrollback_keeps_its_sequence_and_starts_at_a_utf8_boundary() {
        let mut buffer = super::TerminalBuffer::default();
        assert_eq!(buffer.append("€".as_bytes()), 1);
        assert_eq!(buffer.append(&vec![b'x'; super::BUFFER_CAP - 1]), 2);
        assert_eq!(buffer.data.len(), super::BUFFER_CAP - 1);
        assert_eq!(std::str::from_utf8(&buffer.data).unwrap().as_bytes()[0], b'x');
    }

    use super::*;

    #[test]
    fn picks_a_terminal_child_without_using_console_helper_or_other_processes() {
        let snapshot = ProcessSnapshot {
            children: HashMap::from([
                (2, vec![(4, "bash".into()), (70, "OpenConsole".into())]),
                (4, vec![(5, "node".into())]),
                (70, vec![(71, "other".into())]),
                (30, vec![(31, "independent".into())]),
            ]),
        };
        assert_eq!(terminal_process(&snapshot, 2), Some("node"));
        assert_eq!(terminal_process(&snapshot, 4), Some("node"));
        assert_eq!(terminal_process(&snapshot, 5), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_snapshot_reports_a_live_child_without_the_exe_suffix() {
        use std::process::{Command, Stdio};

        let mut child = Command::new("cmd.exe")
            .args(["/d", "/c", "pause"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let snapshot = process_snapshot();
        let child_id = child.id();
        let reported_name = snapshot.children.get(&std::process::id()).and_then(|children| {
            children.iter().find(|(pid, _)| *pid == child_id).map(|(_, name)| name.as_str())
        });
        let _ = child.kill();
        child.wait().unwrap();
        assert!(reported_name.is_some_and(|name| name.eq_ignore_ascii_case("cmd")));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires GITMAGE_GIT_BASH_FIXTURE pointing to bundled bash.exe"]
    fn windows_git_bash_reports_the_process_running_inside_the_shell() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let bash = std::env::var_os("GITMAGE_GIT_BASH_FIXTURE").unwrap();
        let mut shell = Command::new(bash)
            .args(["--noprofile", "--norc", "-c", "/usr/bin/sleep 10 & wait"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut observed = std::collections::BTreeSet::new();
        let mut found = false;
        while Instant::now() < deadline {
            let snapshot = process_snapshot();
            let process = terminal_process(&snapshot, shell.id());
            observed.insert(process.map(str::to_owned));
            if process == Some("sleep") {
                found = true;
                break;
            }
            if shell.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(shell.wait().unwrap().success());
        assert!(found, "Expected sleep.exe in Git Bash, observed {observed:?}");
    }
}
