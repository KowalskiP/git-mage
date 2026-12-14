//! Console-window suppression for subprocesses on Windows.
//!
//! GitMage shells out to the `git` CLI constantly (status, graph, branch
//! listing, …) and the filesystem watcher re-runs those on every change. On
//! Windows each console subprocess pops a visible console window unless the
//! `CREATE_NO_WINDOW` creation flag is set — so without this the screen fills
//! with console windows flickering in and out when you open a repository
//! (issue #1). This trait applies the flag on Windows and is a no-op elsewhere.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{OnceLock, RwLock};

use crate::error::{AppError, AppResult};

pub const GIT_EXECUTABLE_SETTING: &str = "git.executable";
static GIT_EXECUTABLE: RwLock<Option<String>> = RwLock::new(None);
static BUNDLED_TOOLS: OnceLock<PathBuf> = OnceLock::new();
#[cfg(target_os = "linux")]
static BUNDLED_GIT_TRUST: OnceLock<PathBuf> = OnceLock::new();

#[cfg(target_os = "linux")]
pub fn prepare_bundled_git_trust() -> std::io::Result<Option<tempfile::TempDir>> {
    let Some(tools) = BUNDLED_TOOLS.get() else {
        return Ok(None);
    };

    let trust = tempfile::Builder::new().prefix("gitmage-trust-").tempdir()?;
    let bundle = trust.path().join("ca.pem");
    let empty_dir = trust.path().join("empty");
    std::fs::create_dir(&empty_dir)?;
    crate::http::write_git_ca_bundle(std::fs::File::create(&bundle)?)?;

    configure_git_ca_defaults(&tools.join("git"), trust.path(), &bundle, &empty_dir)?;
    Ok(BUNDLED_GIT_TRUST.set(trust.path().to_path_buf()).ok().map(|()| trust))
}

#[cfg(target_os = "linux")]
fn configure_git_ca_defaults(
    git: &Path,
    trust: &Path,
    bundle: &Path,
    empty_dir: &Path,
) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;

    let config = trust.join("gitconfig");
    let write = |key: &str, value: &Path| {
        let output = Command::new(git)
            .args(["config", "--file"])
            .arg(&config)
            .args(["--add", key])
            .arg(value)
            .output()?;
        if output.status.success() {
            Ok(())
        } else {
            let detail = String::from_utf8_lossy(&output.stderr);
            Err(std::io::Error::other(format!(
                "Git could not configure {key} ({}): {}",
                output.status,
                detail.trim(),
            )))
        }
    };
    write("http.sslCAInfo", bundle)?;
    write("http.sslCAPath", empty_dir)?;

    // Load the original system configuration after the fallback values.
    // User and repository configuration are read by Git at their normal scope.
    let output = Command::new(git).args(["var", "GIT_CONFIG_SYSTEM"]).output()?;
    if output.status.success() {
        let path = Path::new(std::ffi::OsStr::from_bytes(
            output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout),
        ));
        if !path.as_os_str().is_empty() {
            write("include.path", &std::path::absolute(path)?)?;
        }
    }
    Ok(())
}

pub fn set_bundled_tools(directory: PathBuf) {
    if directory.join(tool_name("git")).is_file() {
        let _ = BUNDLED_TOOLS.set(directory);
    }
}

fn tool_name(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

pub fn git_command() -> Command {
    let executable = GIT_EXECUTABLE.read().unwrap_or_else(|error| error.into_inner());
    build_git_command(executable.as_deref(), BUNDLED_TOOLS.get().map(PathBuf::as_path))
}

fn build_git_command(executable: Option<&str>, bundled: Option<&Path>) -> Command {
    let bundled = bundled.filter(|_| executable.is_none());
    let program = executable.map(PathBuf::from)
        .or_else(|| bundled.map(|directory| directory.join(tool_name("git"))))
        .unwrap_or_else(|| PathBuf::from("git"));
    let mut command = Command::new(program);
    if let Some(directory) = bundled {
        #[cfg(target_os = "linux")]
        if let Some(trust) = BUNDLED_GIT_TRUST.get() {
            let bundle = trust.join("ca.pem");
            let empty_dir = trust.join("empty");
            // Git reads fallback values at system scope; Go also uses these
            // paths for requests whose trust comes from its system root pool.
            command
                .env_remove("GIT_CONFIG_NOSYSTEM")
                .env("GIT_CONFIG_SYSTEM", trust.join("gitconfig"))
                .env("SSL_CERT_FILE", &bundle)
                .env("SSL_CERT_DIR", &empty_dir);
        }
        let inherited_path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![directory.to_path_buf()];
        #[cfg(windows)]
        if let Some(root) = directory.parent() {
            paths.extend([root.join("ucrt64/bin"), root.join("usr/bin")]);
        }
        paths.extend(std::env::split_paths(&inherited_path));
        if let Ok(path) = std::env::join_paths(paths) {
            command.env("PATH", path);
        }
    }
    command.hide_console();
    command
}

/// Pin the monitor configuration for this command and its Git subprocesses.
pub fn repo_git_command(path: impl AsRef<Path>) -> Command {
    let path = path.as_ref();
    let mut command = git_command();
    command.current_dir(path);
    let read = |args: &[&str]| {
        let mut probe = Command::new(command.get_program());
        probe.envs(command.get_envs().filter_map(|(key, value)| value.map(|value| (key, value))));
        probe.hide_console().current_dir(path).args(args).output().ok()
            .filter(|output| output.status.success())
    };
    let effective = read(&[
        "config", "--show-scope", "--null", "--get", "core.fsmonitor",
    ]);
    let scope_and_value = effective.as_ref().and_then(|output| {
        let output = std::str::from_utf8(&output.stdout).ok()?;
        let (scope, value) = output.split_once('\0')?;
        Some((scope, value.strip_suffix('\0')?))
    });
    let mut value = scope_and_value.and_then(|(scope, value)| monitor_value(scope, value));
    if value.is_none() && scope_and_value.is_some() {
        let global = read(&["config", "--global", "--includes", "--null", "--get", "core.fsmonitor"]);
        value = global.as_ref().and_then(|output| {
            let value = std::str::from_utf8(&output.stdout).ok()?.strip_suffix('\0')?;
            monitor_value("global", value)
        });
    }

    let mut value = value.unwrap_or_default();
    if value == "true" {
        let supported = read(&["--version"]).is_some_and(|output| {
            let text = String::from_utf8_lossy(&output.stdout);
            let mut numbers = text.trim_start_matches("git version ").split('.');
            let major = numbers.next().and_then(|number| number.parse::<u32>().ok());
            let minor = numbers.next().and_then(|number| number.parse::<u32>().ok());
            matches!((major, minor), (Some(2), Some(36..)) | (Some(3..), _))
        });
        if !supported {
            value = Default::default();
        }
    }
    command.arg("-c").arg(format!("core.fsmonitor={value}"));
    command
}

fn monitor_value(scope: &str, value: &str) -> Option<String> {
    if ["true", "yes", "on", "1"].iter().any(|entry| value.eq_ignore_ascii_case(entry)) {
        return Some("true".into());
    }
    if value.is_empty() || ["false", "no", "off", "0"].iter().any(|entry| value.eq_ignore_ascii_case(entry)) {
        return Some("".into());
    }
    if scope != "global" {
        return None;
    }
    let path = if let Some(relative) = value.strip_prefix("~/") {
        std::env::home_dir()?.join(relative)
    } else {
        PathBuf::from(value)
    };
    if !path.is_absolute() {
        return None;
    }
    let path = path.to_str()?;
    #[cfg(windows)]
    let path = path.replace('\\', "/");
    // Git uses a shell for fsmonitor commands containing metacharacters.
    // Pass the trusted pathname literally, including spaces and apostrophes.
    Some(format!("'{}'", path.replace('\'', "'\\''")))
}

pub fn set_git_executable(executable: &str) {
    let mut configured = GIT_EXECUTABLE.write().unwrap_or_else(|error| error.into_inner());
    *configured = (!executable.is_empty()).then(|| executable.to_owned());
}

pub fn validate_git_executable(executable: &str) -> AppResult<()> {
    if executable.is_empty() {
        return Ok(());
    }
    let path = std::path::Path::new(executable);
    if !path.is_absolute() || !path.is_file() {
        return Err(AppError::Git("Choose an absolute path to the Git executable".into()));
    }
    let output = Command::new(path).hide_console().arg("--version").output()
        .map_err(|error| AppError::Git(format!("Could not run Git: {error}")))?;
    if !output.status.success() || !output.stdout.starts_with(b"git version ") {
        return Err(AppError::Git("The selected executable did not report a Git version".into()));
    }
    Ok(())
}

/// Extension on [`Command`] to hide the Windows console window.
pub trait HideConsole {
    /// Suppress the console window this subprocess would otherwise pop on
    /// Windows. No-op on other platforms. Returns `&mut Self` for chaining.
    fn hide_console(&mut self) -> &mut Self;
}

impl HideConsole for Command {
    fn hide_console(&mut self) -> &mut Self {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            // winbase.h CREATE_NO_WINDOW — run the child without a console.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            self.creation_flags(CREATE_NO_WINDOW);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn bundled_git_ca_defaults_allow_a_url_specific_custom_bundle() {
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("git-tools/bin/git");
        let git = if bundled.is_file() { bundled.as_path() } else { Path::new("git") };
        let trust = tempfile::tempdir().unwrap();
        let bundle = trust.path().join("filtered.pem");
        let directory = trust.path().join("empty");
        configure_git_ca_defaults(git, trust.path(), &bundle, &directory).unwrap();
        let global = trust.path().join("global.conf");
        std::fs::write(&global, "[http \"https://forge.example.test/\"]\nsslCAInfo = /custom.pem\n")
            .unwrap();
        let for_url = |url: &str| {
            let output = Command::new(git)
                .current_dir(trust.path())
                .env_remove("GIT_CONFIG_NOSYSTEM")
                .env("GIT_CONFIG_SYSTEM", trust.path().join("gitconfig"))
                .env("GIT_CONFIG_GLOBAL", &global)
                .args(["config", "--get-urlmatch", "http.sslCAInfo", url])
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap().trim_end().to_owned()
        };
        assert_eq!(for_url("https://forge.example.test/repo"), "/custom.pem");
        assert_eq!(for_url("https://elsewhere.example.test/repo"), bundle.to_str().unwrap());
    }

    #[test]
    fn bundled_git_and_its_helpers_are_used_when_no_override_is_set() {
        let root = std::env::temp_dir().join("GitMage Tools");
        let directory = root.join("bin");
        let command = build_git_command(None, Some(&directory));
        assert_eq!(command.get_program(), directory.join(tool_name("git")));
        let (_, path) = command.get_envs().find(|(key, _)| *key == "PATH").unwrap();
        let mut paths = std::env::split_paths(path.unwrap());
        assert_eq!(paths.next(), Some(directory.clone()));
        #[cfg(windows)]
        {
            assert_eq!(paths.next(), Some(root.join("ucrt64/bin")));
            assert_eq!(paths.next(), Some(root.join("usr/bin")));
        }

        let custom = std::env::temp_dir().join("custom").join(tool_name("git"));
        let command = build_git_command(custom.to_str(), Some(&directory));
        assert_eq!(command.get_program(), custom);
        assert_eq!(command.get_envs().len(), 0);

        assert_eq!(build_git_command(None, None).get_program(), "git");
    }

    #[cfg(unix)]
    #[test]
    fn runs_the_literal_global_monitor_and_ignores_the_local_one() {
        use std::os::unix::fs::PermissionsExt;

        const FIXTURE: &str = "GITMAGE_FSMONITOR_TEST_DIRECTORY";
        if let Some(directory) = std::env::var_os(FIXTURE) {
            let directory = PathBuf::from(directory);
            let root = directory.join("repo");
            std::fs::create_dir(&root).unwrap();
            let global = directory.join("global team's monitor");
            let local = directory.join("local-monitor");
            for script in [&global, &local] {
                std::fs::write(script, r#"#!/bin/sh
printf 'called\n' > "$0.called"
printf 'fixture-token\0'
"#).unwrap();
                std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
            let run = |mut command: Command, args: &[&str]| {
                let output = command.args(args).output().unwrap();
                assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
            };
            let raw = || {
                let mut command = git_command();
                command.current_dir(&root);
                command
            };
            run(raw(), &["init", "-q"]);
            std::fs::write(root.join("tracked"), "tracked").unwrap();
            run(raw(), &["add", "--", "tracked"]);
            run(raw(), &["config", "core.fsmonitor", local.to_str().unwrap()]);
            run(repo_git_command(&root), &["status", "--porcelain"]);
            assert!(!local.with_extension("called").exists());

            run(raw(), &["config", "--global", "core.fsmonitor", global.to_str().unwrap()]);
            run(repo_git_command(&root), &["status", "--porcelain"]);
            assert!(global.with_extension("called").exists());
            assert!(!local.with_extension("called").exists());
            return;
        }

        let temp = tempfile::tempdir().unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "git::cmd::tests::runs_the_literal_global_monitor_and_ignores_the_local_one"])
            .env(FIXTURE, temp.path())
            .env("GIT_CONFIG_GLOBAL", temp.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status().unwrap();
        assert!(status.success());
        assert!(temp.path().join("global team's monitor.called").exists());
    }

    #[test]
    fn only_global_config_can_enable_an_external_monitor() {
        let absolute = std::env::temp_dir().join("monitor");
        let absolute = absolute.to_str().unwrap();
        for scope in ["local", "worktree", "command", "system"] {
            assert_eq!(monitor_value(scope, absolute), None);
            assert_eq!(monitor_value(scope, "~/bin/monitor"), None);
        }
        assert!(monitor_value("global", absolute).is_some());
        if let Some(home) = std::env::home_dir() {
            let path = home.join("bin/monitor");
            assert_eq!(monitor_value("global", "~/bin/monitor"), monitor_value("global", path.to_str().unwrap()));
        }
        assert_eq!(monitor_value("global", "./monitor"), None);
        assert_eq!(monitor_value("local", "true").as_deref(), Some("true"));
        assert_eq!(monitor_value("local", "false").as_deref(), Some(""));
    }
}
