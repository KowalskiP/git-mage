//! Coding-agent auto-detection (SPEC §10.2). The base for agent sessions:
//! detect which agent CLIs are installed so the user can launch one in a worktree.

use crate::model::AgentInfo;

/// Known agents: (id, display name, command).
const AGENTS: &[(&str, &str, &str)] = &[
    ("claude", "Claude Code", "claude"),
    ("codex", "Codex CLI", "codex"),
    ("opencode", "OpenCode", "opencode"),
    ("copilot", "Copilot CLI", "copilot"),
    ("cursor", "Cursor CLI", "cursor-agent"),
    ("gemini", "Gemini CLI", "gemini"),
];

/// Detect installed agent CLIs by scanning PATH plus the usual user bin dirs
/// (a GUI .app gets a minimal PATH, so we augment it).
pub fn detect_agents() -> Vec<AgentInfo> {
    let dirs = search_dirs();
    AGENTS
        .iter()
        .map(|(id, name, command)| {
            let path = resolve(command, &dirs);
            AgentInfo {
                id: id.to_string(),
                name: name.to_string(),
                command: command.to_string(),
                available: path.is_some(),
                path,
            }
        })
        .collect()
}

fn search_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        for sub in [
            ".local/bin",
            ".cargo/bin",
            ".bun/bin",
            ".deno/bin",
            ".npm-global/bin",
        ] {
            dirs.push(home.join(sub));
        }
    }
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        dirs.push(std::path::PathBuf::from(d));
    }
    dirs
}

fn resolve(command: &str, dirs: &[std::path::PathBuf]) -> Option<String> {
    for dir in dirs {
        let candidate = dir.join(command);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
        #[cfg(windows)]
        for ext in ["exe", "cmd", "bat"] {
            let c = dir.join(format!("{command}.{ext}"));
            if c.is_file() {
                return Some(c.to_string_lossy().into_owned());
            }
        }
    }
    None
}

pub const SHELL_AGENT_ID: &str = "shell";

pub fn shell_agent() -> AgentInfo {
    AgentInfo {
        id: SHELL_AGENT_ID.into(),
        name: "Terminal".into(),
        command: crate::terminal::default_shell(),
        available: true,
        path: None,
    }
}

#[cfg(windows)]
fn setup_shell() -> String {
    if let Ok(output) = crate::git::cmd::git_command().arg("--exec-path").output() {
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout);
            for ancestor in std::path::Path::new(path.trim()).ancestors() {
                let shell = ancestor.join("usr").join("bin").join("sh.exe");
                if shell.is_file() {
                    return shell.to_string_lossy().into_owned();
                }
            }
        }
    }
    "sh.exe".into()
}

#[cfg(not(windows))]
fn setup_shell() -> String {
    "/bin/sh".into()
}

pub fn with_setup(
    command: String,
    args: Vec<String>,
    setup: &str,
    temp: &mut Option<tempfile::TempDir>,
) -> crate::error::AppResult<(String, Vec<String>)> {
    if !setup
        .lines()
        .map(str::trim)
        .any(|line| !line.is_empty() && !line.starts_with('#'))
    {
        return Ok((command, args));
    }
    if temp.is_none() {
        *temp = Some(
            tempfile::Builder::new()
                .prefix("gitmage-agent-")
                .tempdir()?,
        );
    }
    let script = temp
        .as_ref()
        .expect("setup directory")
        .path()
        .join("setup.sh");
    let body = format!(
        "#!/bin/sh\nset -e\n{}\nexec \"$@\"\n",
        setup.replace("\r\n", "\n")
    );
    std::fs::write(&script, body)?;
    let mut wrapped = vec![script.to_string_lossy().into_owned(), command];
    wrapped.extend(args);
    Ok((setup_shell(), wrapped))
}

pub fn opencode_major_version(executable: &str) -> crate::error::AppResult<u32> {
    use std::{io::{Read, Seek, SeekFrom}, process::{Command, Stdio}, time::{Duration, Instant}};

    let mut output = tempfile::tempfile()?;
    let mut command = Command::new(executable);
    command.arg("--version").stdin(Stdio::null()).stderr(Stdio::null())
        .stdout(Stdio::from(output.try_clone()?));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                output.seek(SeekFrom::Start(0))?;
                let mut version = String::new();
                output.take(256).read_to_string(&mut version)?;
                if let Some(major) = parse_opencode_major_version(&version) {
                    return Ok(major);
                }
            }
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(crate::error::AppError::Msg("Live status requires OpenCode v1 or v2".into()))
}

fn parse_opencode_major_version(output: &str) -> Option<u32> {
    let output = output.trim();
    let version = output.strip_prefix("opencode ").unwrap_or(output);
    let (major, remainder) = version.strip_prefix('v').unwrap_or(version).split_once('.')?;
    if !remainder.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    match major {
        "1" => Some(1),
        "2" => Some(2),
        _ => None,
    }
}

pub fn initial_prompt_args(
    agent: &str,
    prompt: Option<String>,
) -> crate::error::AppResult<Vec<String>> {
    let Some(prompt) = prompt.filter(|prompt| !prompt.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    if prompt.len() > 8_000
        || prompt
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(crate::error::AppError::Msg(
            "The initial message is too long or contains unsupported control characters".into(),
        ));
    }
    let args = match agent {
        "claude" | "codex" | "cursor" => vec!["--".to_owned(), prompt],
        "copilot" => vec![format!("--interactive={prompt}")],
        "gemini" => vec![format!("--prompt-interactive={prompt}")],
        "opencode" => vec![format!("--prompt={prompt}")],
        _ => {
            return Err(crate::error::AppError::Msg(
                "This agent does not support an initial message".into(),
            ))
        }
    };
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_version_output_from_both_opencode_clis() {
        assert_eq!(parse_opencode_major_version("1.19.6\n"), Some(1));
        assert_eq!(parse_opencode_major_version("opencode v2.5.1\n"), Some(2));
        assert_eq!(parse_opencode_major_version("opencode v3.0.0"), None);
        assert_eq!(parse_opencode_major_version("opencode 2.invalid"), None);
    }

    #[cfg(unix)]
    #[test]
    fn runs_setup_before_starting_a_terminal_and_preserves_script_whitespace() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        use std::io::Read;

        let directory = tempfile::tempdir().unwrap();
        let mut script_directory = None;
        let (command, args) = with_setup(
            "/bin/sh".into(),
            vec!["-c".into(), "cat ready.txt; printf 'shell ready\n'; sleep 0.1".into()],
            "# Setup\ncat > ready.txt <<'END'\n  preserved indentation\nEND\n",
            &mut script_directory,
        )
        .unwrap();
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut shell = CommandBuilder::new(command);
        shell.args(args);
        shell.cwd(directory.path());
        let mut reader = pair.master.try_clone_reader().unwrap();
        let capture = std::thread::spawn(move || {
            let mut output = String::new();
            reader.read_to_string(&mut output).unwrap();
            output
        });
        let mut child = pair.slave.spawn_command(shell).unwrap();
        drop(pair.slave);

        // Startup takes place before any UI subscriber is attached.
        assert!(child.wait().unwrap().success());
        let output = capture.join().unwrap();
        assert_eq!(output.replace("\r\n", "\n"), "  preserved indentation\nshell ready\n");
        assert_eq!(
            std::fs::read(directory.path().join("ready.txt")).unwrap(),
            b"  preserved indentation\n"
        );

        let (command, args) = with_setup(
            "/bin/sh".into(),
            vec!["-c".into(), "printf unexpected".into()],
            "false",
            &mut script_directory,
        )
        .unwrap();
        let output = std::process::Command::new(command)
            .args(args)
            .current_dir(directory.path())
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }

    #[test]
    fn keeps_initial_prompts_in_a_single_cli_argument() {
        let prompt = "--option \nquoted text; $(command)".to_owned();
        assert_eq!(
            initial_prompt_args("claude", Some(prompt.clone())).unwrap(),
            vec!["--".to_owned(), prompt.clone()]
        );
        assert_eq!(
            initial_prompt_args("copilot", Some(prompt.clone())).unwrap(),
            vec![format!("--interactive={prompt}")]
        );
        assert!(initial_prompt_args("gemini", Some("x\0y".into())).is_err());
        assert!(initial_prompt_args("cursor", None).unwrap().is_empty());
    }

    #[test]
    fn detects_known_agents_list() {
        let agents = detect_agents();
        // Always returns the full catalogue with availability flags.
        assert_eq!(agents.len(), AGENTS.len());
        assert!(agents.iter().any(|a| a.id == "claude"));
        // Availability ⇒ a resolved path.
        for a in &agents {
            assert_eq!(a.available, a.path.is_some());
        }
    }
}
