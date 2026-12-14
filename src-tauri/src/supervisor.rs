//! Agent supervisor (SPEC §10.6): spawns a coding-agent CLI inside a worktree
//! in a pty, streams its output to the UI, accepts input, resizes, and kills.
//! Process exit and optional hook reports update session status independently
//! of terminal output.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::error::{AppError, AppResult};
use crate::terminal::{OutputEvent, TerminalBuffer};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentSession {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub branch: String,
    pub worktree_path: String,
    pub status: String, // "running" | "exited"
}

type AgentChild = Box<dyn portable_pty::Child + Send + Sync>;

struct Running {
    session: AgentSession,
    child: Arc<Mutex<AgentChild>>,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<String>>,
    /// Recent raw output (capped) so reopening a session shows scrollback.
    buffer: Arc<Mutex<TerminalBuffer>>,
    permission_session: Option<(std::path::PathBuf, ring::signature::Ed25519KeyPair)>,
    copilot_notice_directory: Option<std::path::PathBuf>,
    // The setup script must exist until the child has had a chance to open it.
    runtime_directory: Option<tempfile::TempDir>,
}

fn watch_agent_status(
    child: &Mutex<AgentChild>,
    stop: &AtomicBool,
    status: &Mutex<String>,
    status_file: Option<&str>,
    emit: impl Fn(String),
) {
    while !stop.load(Ordering::Acquire) {
        if matches!(child.lock().unwrap().try_wait(), Ok(Some(_))) {
            stop.store(true, Ordering::Release);
            emit("exited".into());
            return;
        }
        if let Some(value) = status_file.and_then(|file| std::fs::read_to_string(file).ok()) {
            let value = value.trim();
            if matches!(value, "working" | "waiting" | "tool" | "needs-input") {
                let mut previous = status.lock().unwrap();
                if *previous != value {
                    *previous = value.to_owned();
                    emit(value.to_owned());
                }
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[derive(Default)]
pub struct Supervisor {
    sessions: Mutex<HashMap<String, Running>>,
}

#[derive(Serialize, Clone)]
struct StatusEvent {
    id: String,
    status: String,
}

pub const CLAUDE_STATUS_SETTING: &str = "agent.status.claude";
pub const CODEX_STATUS_SETTING: &str = "agent.status.codex";
pub const COPILOT_PERMISSION_SETTING: &str = "agent.status.copilotPermission";
pub const OPENCODE_STATUS_SETTING: &str = "agent.status.opencode";
pub const COPILOT_STATUS_SETTING: &str = "agent.status.copilot";

fn shell_status_hook(status: &str) -> String {
    format!(
        r#"if [ -n "$GITMAGE_AGENT_STATUS_FILE" ]; then printf '%s\n' '{status}' > "$GITMAGE_AGENT_STATUS_FILE"; fi; exit 0"#
    )
}

fn powershell_status_hook(status: &str, then: &str) -> String {
    format!(
        r#"if ($env:GITMAGE_AGENT_STATUS_FILE) {{ try {{ [IO.File]::WriteAllText($env:GITMAGE_AGENT_STATUS_FILE, '{status}') }} catch {{}} }}; {then}"#
    )
}

/// A session-scoped plugin loaded by Copilot CLI with `--plugin-dir`.
pub fn write_copilot_status_plugin(directory: &std::path::Path, permission_actions: bool) -> AppResult<()> {
    let mut hooks = [
        ("sessionStart", "waiting", None),
        ("userPromptSubmitted", "working", None),
        ("preToolUse", "tool", None),
        ("postToolUse", "working", None),
        ("postToolUseFailure", "working", None),
        ("notification", "needs-input", Some("permission_prompt|elicitation_dialog")),
        ("agentStop", "waiting", None),
    ].into_iter().map(|(event, status, matcher)| {
        let mut bash = shell_status_hook(status);
        let mut powershell = powershell_status_hook(status, "exit 0");
        if event == "notification" {
            bash = format!(r#"if [ -n "$GITMAGE_PERMISSION_HELPER" ]; then "$GITMAGE_PERMISSION_HELPER" --agent-prompt-notice; fi; {bash}"#);
            powershell = format!(r#"if ($env:GITMAGE_PERMISSION_HELPER) {{ & $env:GITMAGE_PERMISSION_HELPER --agent-prompt-notice }}; {powershell}"#);
        }
        let mut hook = serde_json::json!({
            "type": "command",
            "bash": bash,
            "powershell": powershell,
            "timeoutSec": 3,
        });
        if let Some(matcher) = matcher {
            hook["matcher"] = serde_json::json!(matcher);
        }
        (event.to_owned(), serde_json::json!([hook]))
    }).collect::<serde_json::Map<_, _>>();
    if permission_actions {
        hooks.insert("permissionRequest".into(), serde_json::json!([{
            "type": "command",
            "bash": r#"exec "$GITMAGE_PERMISSION_HELPER" --copilot-permission-hook"#,
            "powershell": r#"[Console]::In.ReadToEnd() | & $env:GITMAGE_PERMISSION_HELPER --copilot-permission-hook"#,
            "timeoutSec": 100,
        }]));
    }
    std::fs::write(directory.join("plugin.json"), serde_json::json!({
        "name": "gitmage-session-status",
        "description": "Reports Copilot CLI lifecycle status to GitMage.",
        "version": "1.0.0",
    }).to_string())?;
    std::fs::write(directory.join("hooks.json"), serde_json::json!({
        "version": 1,
        "hooks": hooks,
    }).to_string())?;
    Ok(())
}

pub fn opencode_status_config(directory: &std::path::Path, inline: Option<&str>, major: u32) -> AppResult<String> {
    let path = directory.join("opencode-status.js");
    let (key, url) = if major == 1 {
        ("plugin", reqwest::Url::from_file_path(&path))
    } else {
        ("plugins", reqwest::Url::from_directory_path(directory))
    };
    let url = url
        .map_err(|_| AppError::Msg("Could not construct the OpenCode status plugin URL".into()))?;
    let mut config: serde_json::Map<String, serde_json::Value> = match inline {
        Some(content) if !content.trim().is_empty() => serde_json::from_str(content)
            .map_err(|_| AppError::Msg("OpenCode live status requires OPENCODE_CONFIG_CONTENT to be a JSON object".into()))?,
        _ => serde_json::Map::new(),
    };
    let plugins = config.entry(key).or_insert_with(|| serde_json::json!([]));
    let plugins = plugins.as_array_mut()
        .ok_or_else(|| AppError::Msg("OpenCode inline plugin configuration must be an array".into()))?;
    plugins.push(serde_json::json!(url.as_str()));
    std::fs::write(path, include_str!("agent_plugins/opencode.mjs"))?;
    if major == 2 {
        std::fs::write(directory.join("package.json"), r#"{"type":"module"}"#)?;
        std::fs::write(directory.join("server.js"), include_str!("agent_plugins/opencode-v2.js"))?;
    }
    Ok(serde_json::Value::Object(config).to_string())
}

/// Session-scoped CLI hook overrides. The commands contain no per-session data,
/// so the hook definition stays stable when Codex asks the user to trust it.
pub fn codex_status_args(permission_actions: bool) -> Vec<String> {
    codex_status_args_for_platform(permission_actions, cfg!(windows))
}

fn codex_status_args_for_platform(permission_actions: bool, windows: bool) -> Vec<String> {
    let mut args = Vec::new();
    for (event, status) in [
        ("SessionStart", "waiting"),
        ("UserPromptSubmit", "working"),
        ("PreToolUse", "tool"),
        ("PermissionRequest", "needs-input"),
        ("PostToolUse", "working"),
        ("Stop", "waiting"),
        ("Interrupt", "waiting"),
    ] {
        let approval = permission_actions && event == "PermissionRequest";
        let command = if windows {
            codex_windows_hook(status, approval)
        } else if approval {
            r#"if [ -n "$GITMAGE_AGENT_STATUS_FILE" ]; then printf '%s\n' needs-input > "$GITMAGE_AGENT_STATUS_FILE"; fi; exec "$GITMAGE_PERMISSION_HELPER" --agent-permission-hook"#.to_owned()
        } else {
            shell_status_hook(status)
        };
        let timeout = if approval { 100 } else { 3 };
        let quoted = serde_json::to_string(&command).expect("a string serializes as JSON");
        args.push("-c".into());
        args.push(format!(
            r#"hooks.{event}=[{{hooks=[{{type="command",command={quoted},timeout={timeout}}}]}}]"#
        ));
    }
    args
}

fn codex_windows_hook(status: &str, approval: bool) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};

    // Codex can invoke hooks with cmd.exe or the environment's PowerShell.
    // A single encoded command has the same argument boundaries in both.
    let then = if approval {
        r#"if (!$env:GITMAGE_PERMISSION_HELPER) { exit 0 }; [Console]::InputEncoding = [Text.UTF8Encoding]::new($false); $OutputEncoding = [Text.UTF8Encoding]::new($false); [Console]::In.ReadToEnd() | & $env:GITMAGE_PERMISSION_HELPER --agent-permission-hook; exit $LASTEXITCODE"#
    } else {
        "exit 0"
    };
    let script = powershell_status_hook(status, then);
    let utf16_le: Vec<_> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!("powershell.exe -NoLogo -NoProfile -NonInteractive -EncodedCommand {}", STANDARD.encode(utf16_le))
}

/// Claude Code `--settings` JSON for the current session.
pub fn claude_hooks_settings() -> serde_json::Value {
    claude_hooks_for_platform(cfg!(windows))
}

fn claude_hooks_for_platform(windows: bool) -> serde_json::Value {
    let hooks = [
        ("SessionStart", "waiting"),
        ("UserPromptSubmit", "working"),
        ("PreToolUse", "tool"),
        ("PostToolUse", "working"),
        ("Notification", "needs-input"),
        ("Stop", "waiting"),
    ].into_iter().map(|(event, status)| {
        let hook = if windows {
            serde_json::json!({
                "type": "command", "shell": "powershell", "command": powershell_status_hook(status, "exit 0")
            })
        } else {
            serde_json::json!({ "type": "command", "command": shell_status_hook(status) })
        };
        (event.to_owned(), serde_json::json!([{ "hooks": [hook] }]))
    }).collect::<serde_json::Map<_, _>>();
    serde_json::json!({ "hooks": hooks })
}

impl Supervisor {
    /// Spawn `command` in a pty with cwd=`worktree_path`, streaming output via the
    /// `agent:output` event and an `agent:exited` event on EOF.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        app: &AppHandle,
        agent_id: &str,
        agent_name: &str,
        command: &str,
        args: &[String],
        branch: &str,
        worktree_path: &str,
        status_file: Option<&str>,
        permission_actions: bool,
        opencode_config: Option<String>,
        hook_directory: Option<tempfile::TempDir>,
    ) -> AppResult<AgentSession> {
        let pair = native_pty_system()
            .openpty(PtySize { rows: 30, cols: 100, pixel_width: 0, pixel_height: 0 })
            .map_err(|e| AppError::Msg(format!("openpty: {e}")))?;

        let mut cmd = CommandBuilder::new(command);
        for a in args {
            cmd.arg(a);
        }
        cmd.cwd(worktree_path);
        // portable-pty starts with an empty env; inherit ours so the agent finds
        // HOME/PATH/etc., and advertise a real terminal.
        for (k, v) in std::env::vars() {
            cmd.env(k, v);
        }
        cmd.env("TERM", "xterm-256color");
        if let Some(status_file) = status_file {
            cmd.env("GITMAGE_AGENT_STATUS_FILE", status_file);
        }
        if let Some(config) = opencode_config {
            cmd.env("OPENCODE_CONFIG_CONTENT", config);
        }
        let permission_directory = if permission_actions {
            hook_directory.as_ref().map(|directory| directory.path().to_path_buf())
        } else {
            None
        };
        let permission_session = permission_directory.map(|directory| {
            crate::agent_permissions::signing_key().map(|key| (directory, key))
        }).transpose()?;
        if let Some((directory, key)) = &permission_session {
            cmd.env(crate::agent_permissions::DIRECTORY_ENV, directory);
            cmd.env(crate::agent_permissions::KEY_ENV, crate::agent_permissions::public_key(key));
            cmd.env("GITMAGE_PERMISSION_HELPER", std::env::current_exe()?);
        }
        let copilot_notice_directory = if agent_id == "copilot" {
            hook_directory.as_ref().map(|directory| directory.path().to_path_buf())
        } else {
            None
        };
        if let Some(directory) = &copilot_notice_directory {
            cmd.env(crate::agent_permissions::DIRECTORY_ENV, directory);
            cmd.env("GITMAGE_PERMISSION_HELPER", std::env::current_exe()?);
        }

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| AppError::Msg(format!("reader: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| AppError::Msg(format!("writer: {e}")))?;

        let id = format!(
            "s{}",
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        );
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new("running".to_owned()));
        let buffer = Arc::new(Mutex::new(TerminalBuffer::default()));

        // Start draining before spawning a command that might print and exit immediately.
        // On spawn failure dropping the slave closes this reader too.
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
                        let sequence = buffer2.lock().unwrap().append(&buf[..n]);
                        let _ = app2.emit("agent:output", OutputEvent {
                            id: id2.clone(),
                            sequence,
                            data: buf[..n].to_vec(),
                        });
                    }
                }
            }
            buffer2.lock().unwrap().exited = true;
            stop2.store(true, Ordering::Relaxed);
            let _ = app2.emit("agent:exited", id2.clone());
        });

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::Msg(format!("spawn {command}: {e}")))?;
        drop(pair.slave);

        let child = Arc::new(Mutex::new(child));
        let watched_child = child.clone();
        let watched_stop = stop.clone();
        let watched_status = status.clone();
        let status_file = status_file.map(str::to_owned);
        let status_app = app.clone();
        let status_id = id.clone();
        std::thread::spawn(move || {
            watch_agent_status(&watched_child, &watched_stop, &watched_status, status_file.as_deref(), |status| {
                let _ = status_app.emit("agent:status", StatusEvent { id: status_id.clone(), status });
            });
        });

        let session = AgentSession {
            id: id.clone(),
            agent_id: agent_id.to_string(),
            agent_name: agent_name.to_string(),
            branch: branch.to_string(),
            worktree_path: worktree_path.to_string(),
            status: "running".into(),
        };
        self.sessions.lock().unwrap().insert(
            id,
            Running {
                session: session.clone(),
                child,
                writer,
                master: pair.master,
                stop,
                status,
                buffer,
                permission_session,
                copilot_notice_directory,
                runtime_directory: hook_directory,
            },
        );
        Ok(session)
    }

    pub fn pending_permissions(&self) -> Vec<crate::agent_permissions::PermissionRequest> {
        let sessions = self.sessions.lock().unwrap();
        sessions.values().filter(|running| !running.stop.load(Ordering::Relaxed))
            .flat_map(|running| {
                if let Some((path, key)) = &running.permission_session {
                    let pending = crate::agent_permissions::pending(path, &running.session.id, key);
                    if !pending.is_empty() {
                        return pending;
                    }
                }
                if let Some(path) = &running.copilot_notice_directory {
                    if *running.status.lock().unwrap() == "needs-input" {
                        return crate::agent_permissions::copilot_notice(path, &running.session.id)
                            .into_iter().collect();
                    }
                    Vec::new()
                } else {
                    Vec::new()
                }
            }).collect()
    }

    pub fn respond_permission(&self, session_id: &str, request_id: &str, fingerprint: &str, decision: crate::agent_permissions::PermissionDecision) -> AppResult<()> {
        let sessions = self.sessions.lock().unwrap();
        let (directory, key) = sessions.get(session_id)
            .filter(|running| !running.stop.load(Ordering::Relaxed))
            .and_then(|running| running.permission_session.as_ref())
            .ok_or_else(|| AppError::Msg("This agent session is no longer active".into()))?;
        crate::agent_permissions::respond(directory, request_id, fingerprint, decision, key)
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
        let r = map.get_mut(id).ok_or_else(|| AppError::Msg("no such session".into()))?;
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
                .resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
                .map_err(|e| AppError::Msg(format!("resize: {e}")))?;
        }
        Ok(())
    }

    pub fn kill(&self, id: &str) -> AppResult<()> {
        if let Some(r) = self.sessions.lock().unwrap().remove(id) {
            r.stop.store(true, Ordering::Relaxed);
            let _ = r.child.lock().unwrap().kill();
        }
        Ok(())
    }

    pub fn list(&self) -> Vec<AgentSession> {
        let mut map = self.sessions.lock().unwrap();
        map.values_mut()
            .map(|r| {
                let exited = matches!(r.child.lock().unwrap().try_wait(), Ok(Some(_)));
                if exited {
                    r.runtime_directory.take();
                }
                r.session.status = if exited || r.stop.load(Ordering::Relaxed) {
                    "exited".into()
                } else {
                    r.status.lock().unwrap().clone()
                };
                r.session.clone()
            })
            .collect()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn reports_agent_exit_without_waiting_for_pty_eof_or_a_status_hook() {
        let pair = native_pty_system().openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        }).unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "exit 0"]);
        let child = Mutex::new(pair.slave.spawn_command(command).unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let watched_stop = stop.clone();
        let (send, receive) = std::sync::mpsc::channel();
        let monitor = std::thread::spawn(move || {
            watch_agent_status(&child, &watched_stop, &Mutex::new("running".into()), None, |status| {
                let _ = send.send(status);
            });
        });

        // The slave is still open, so a reader could not use EOF to detect this exit.
        let result = receive.recv_timeout(Duration::from_secs(5));
        stop.store(true, Ordering::Release);
        monitor.join().unwrap();
        assert_eq!(result.unwrap(), "exited");
        drop(pair);
    }

    #[test]
    fn claude_status_hooks_accept_paths_with_apostrophes() {
        let settings = claude_hooks_settings();
        let hook = &settings["hooks"]["PostToolUse"][0]["hooks"][0];
        let fixture = tempfile::tempdir().unwrap();
        let file = fixture.path().join("agent's status");
        let completed = std::process::Command::new("sh")
            .args(["-c", hook["command"].as_str().unwrap()])
            .env("GITMAGE_AGENT_STATUS_FILE", &file)
            .output()
            .unwrap();
        assert!(completed.status.success() && completed.stdout.is_empty());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "working\n");
    }

    #[test]
    fn claude_windows_hooks_use_powershell_and_read_the_session_path_from_the_environment() {
        let settings = claude_hooks_for_platform(true);
        let hook = &settings["hooks"]["PostToolUse"][0]["hooks"][0];
        assert_eq!(hook["shell"], "powershell");
        let command = hook["command"].as_str().unwrap();
        assert!(command.contains("[IO.File]::WriteAllText($env:GITMAGE_AGENT_STATUS_FILE, 'working')"));
        assert!(command.ends_with("exit 0"));
    }

    #[test]
    fn codex_windows_permission_hook_uses_the_same_command_in_cmd_and_powershell() {
        use base64::{engine::general_purpose::STANDARD, Engine};

        let args = codex_status_args_for_platform(true, true);
        let permission = args.iter().find(|arg| arg.starts_with("hooks.PermissionRequest=")).unwrap();
        let encoded = permission
            .split_once("-EncodedCommand ").unwrap().1.split('"').next().unwrap();
        let bytes = STANDARD.decode(encoded).unwrap();
        let script = String::from_utf16(&bytes.as_chunks::<2>().0.iter()
            .map(|&pair| u16::from_le_bytes(pair)).collect::<Vec<_>>()).unwrap();

        assert!(script.contains("[IO.File]::WriteAllText($env:GITMAGE_AGENT_STATUS_FILE, 'needs-input')"));
        assert!(script.contains("[Console]::In.ReadToEnd() | & $env:GITMAGE_PERMISSION_HELPER --agent-permission-hook"));
        assert!(script.ends_with("exit $LASTEXITCODE"));
        assert!(permission.contains("timeout=100"));
    }

    #[test]
    fn opencode_status_plugin_keeps_inline_settings() {
        let fixture = tempfile::Builder::new().prefix("agent status # ").tempdir().unwrap();
        let existing = r#"{"model":"provider/model","plugin":[["existing-plugin",{"enabled":true}]]}"#;
        let config = opencode_status_config(fixture.path(), Some(existing), 1).unwrap();
        let config: serde_json::Value = serde_json::from_str(&config).unwrap();
        assert_eq!(config["model"], "provider/model");
        assert_eq!(config["plugin"][0], serde_json::json!(["existing-plugin", {"enabled": true}]));
        let url = reqwest::Url::parse(config["plugin"][1].as_str().unwrap()).unwrap();
        assert_eq!(url.to_file_path().unwrap(), fixture.path().join("opencode-status.js"));
        assert!(url.to_file_path().unwrap().is_file());
    }

    #[test]
    fn opencode_v2_registers_a_server_plugin_directory() {
        let fixture = tempfile::tempdir().unwrap();
        let config = opencode_status_config(fixture.path(), Some(r#"{"plugins":["existing"]}"#), 2).unwrap();
        let config: serde_json::Value = serde_json::from_str(&config).unwrap();
        assert_eq!(config["plugins"][0], "existing");
        assert!(config.get("plugin").is_none());
        let url = reqwest::Url::parse(config["plugins"][1].as_str().unwrap()).unwrap();
        assert!(url.to_file_path().unwrap().join("server.js").is_file());
    }

    #[test]
    fn copilot_status_plugin_reports_actual_prompt_notifications() {
        let fixture = tempfile::tempdir().unwrap();
        write_copilot_status_plugin(fixture.path(), false).unwrap();
        let hooks: serde_json::Value = serde_json::from_slice(
            &std::fs::read(fixture.path().join("hooks.json")).unwrap(),
        ).unwrap();
        assert!(hooks.pointer("/hooks/permissionRequest").is_none());
        let notification = &hooks["hooks"]["notification"][0];
        assert_eq!(notification["matcher"], "permission_prompt|elicitation_dialog");
        let file = fixture.path().join("agent status");
        let completed = std::process::Command::new("bash")
            .args(["-c", notification["bash"].as_str().unwrap()])
            .env("GITMAGE_AGENT_STATUS_FILE", &file)
            .output()
            .unwrap();
        assert!(completed.status.success() && completed.stdout.is_empty());
        assert_eq!(std::fs::read_to_string(file).unwrap().trim(), "needs-input");
    }

    #[test]
    fn copilot_permission_plugin_loads_the_helper_only_when_enabled() {
        let fixture = tempfile::tempdir().unwrap();
        write_copilot_status_plugin(fixture.path(), true).unwrap();
        let hooks: serde_json::Value = serde_json::from_slice(
            &std::fs::read(fixture.path().join("hooks.json")).unwrap(),
        ).unwrap();
        let approval = &hooks["hooks"]["permissionRequest"][0];
        assert_eq!(approval["type"], "command");
        assert_eq!(approval["timeoutSec"], 100);
        for shell in ["bash", "powershell"] {
            assert!(approval[shell].as_str().unwrap().contains("--copilot-permission-hook"));
        }
    }

    #[test]
    fn permission_hook_only_writes_a_status_token() {
        let args = codex_status_args(false);
        let definition = args.iter().find(|arg| arg.starts_with("hooks.PermissionRequest=")).unwrap();
        let quoted = definition.split_once("command=").unwrap().1
            .rsplit_once(",timeout=").unwrap().0;
        let command = serde_json::from_str::<String>(quoted).unwrap();
        let fixture = tempfile::tempdir().unwrap();
        let file = fixture.path().join("status with spaces");
        let exit = std::process::Command::new("sh")
            .args(["-c", &command])
            .env("GITMAGE_AGENT_STATUS_FILE", &file)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(exit.status.success());
        assert!(exit.stdout.is_empty());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "needs-input\n");
    }
}
