use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::RwLock;

use crate::error::{AppError, AppResult};
use crate::git::cmd::HideConsole;

pub const IDENTITY_SETTING: &str = "bitbucket.sshIdentity";
static IDENTITY: RwLock<Option<PathBuf>> = RwLock::new(None);

// Git adds the SSH destination and remote Git command as its last two arguments.
const SSH_COMMAND: &str = r#"f() {
    destination= previous=
    for argument do destination="$previous"; previous="$argument"; done
    case "$destination" in
        ssh.bitbucket.org|git@ssh.bitbucket.org)
            exec ssh -o HostName=ssh.bitbucket.org -o IdentitiesOnly=yes -i "$GITMAGE_BITBUCKET_IDENTITY" "$@";;
        *) exec ssh "$@";;
    esac
}; f"#;

pub fn validate_identity(path: &str) -> AppResult<()> {
    if path.is_empty() {
        return Ok(());
    }
    let path = Path::new(path);
    if !path.is_absolute()
        || !path.is_file()
        || path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pub"))
    {
        return Err(AppError::Msg(
            "Choose the absolute path to a private SSH key".into(),
        ));
    }
    Ok(())
}

pub fn set_identity(path: &str) {
    let mut identity = IDENTITY.write().unwrap_or_else(|error| error.into_inner());
    *identity = (!path.is_empty()).then(|| PathBuf::from(path));
}

pub fn configure(command: &mut Command, repository: Option<&str>) {
    let identity = IDENTITY
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    let Some(identity) = identity else { return };
    if ["GIT_SSH", "GIT_SSH_COMMAND", "GIT_SSH_VARIANT"]
        .iter()
        .any(|key| std::env::var_os(key).is_some())
    {
        return;
    }
    let uses_custom_ssh = ["core.sshCommand", "ssh.variant"].iter().any(|key| {
        let mut config = Command::new(command.get_program());
        config.hide_console().envs(
            command
                .get_envs()
                .filter_map(|(name, value)| value.map(|value| (name, value))),
        );
        if let Some(repository) = repository {
            config.current_dir(repository);
        }
        config
            .args(["config", "--get", key])
            .output()
            .is_ok_and(|output| output.status.success())
    });
    if !uses_custom_ssh {
        command
            .env("GIT_SSH_COMMAND", SSH_COMMAND)
            .env("GIT_SSH_VARIANT", "ssh")
            .env("GITMAGE_BITBUCKET_IDENTITY", identity);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn passes_the_key_as_one_argument_only_for_the_bitbucket_cloud_ssh_host() {
        let directory = tempfile::tempdir().unwrap();
        let ssh = directory.path().join("ssh");
        std::fs::write(&ssh, "#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = "/home/user/.ssh/Bitbucket team's key";
        for (host, uses_key) in [
            ("git@ssh.bitbucket.org", true),
            ("ssh.bitbucket.org", true),
            ("git@ssh.bitbucket.org.example", false),
            ("git@bitbucket.org", false),
            ("git@github.com", false),
        ] {
            let output = Command::new("/bin/sh")
                .arg("-c")
                .arg(format!(r#"{SSH_COMMAND} "$@""#))
                .arg("git-ssh")
                .args(["-p", "443", host, "git-upload-pack 'workspace/repo.git'"])
                .env("PATH", directory.path())
                .env("GITMAGE_BITBUCKET_IDENTITY", path)
                .output()
                .unwrap();
            assert!(output.status.success());
            let args = String::from_utf8(output.stdout).unwrap();
            assert_eq!(args.lines().any(|arg| arg == path), uses_key);
            assert!(args.lines().any(|arg| arg == host));
        }
    }
}
