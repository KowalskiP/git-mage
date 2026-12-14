//! Remote management (SPEC §6.4): list / add / rename / remove / set-url.
//! Pure local git config edits — no network.

use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::Remote;

fn run(path: &str, args: &[&str]) -> AppResult<()> {
    let out = repo_git_command(path)
        .args(args)
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

/// Configured remotes with their fetch URL (`git remote -v`).
pub fn remote_list(path: &str) -> AppResult<Vec<Remote>> {
    let out = repo_git_command(path)
        .args(["remote", "-v"])
        .output()
        .map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    let push_config = repo_git_command(path)
        .args(["config", "--null", "--get-regexp", r"^remote\..*\.pushurl$"])
        .output()?;
    if !push_config.status.success() && push_config.status.code() != Some(1) {
        return Err(AppError::Git(String::from_utf8_lossy(&push_config.stderr).trim().to_owned()));
    }
    let push_config = String::from_utf8_lossy(&push_config.stdout);
    let mut push_urls = std::collections::HashMap::<&str, Vec<String>>::new();
    for (key, url) in push_config.split_terminator('\0').filter_map(|record| record.split_once('\n')) {
        if let Some(name) = key.strip_prefix("remote.").and_then(|key| key.strip_suffix(".pushurl")) {
            push_urls.entry(name).or_default().push(url.to_owned());
        }
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut remotes: Vec<Remote> = Vec::new();
    for line in text.lines() {
        // "<name>\t<url> (fetch|push)"
        if !line.ends_with("(fetch)") {
            continue;
        }
        let mut it = line.split_whitespace();
        let name = it.next().unwrap_or("").to_string();
        let url = it.next().unwrap_or("").to_string();
        if !name.is_empty() {
            let push_urls = push_urls.remove(name.as_str()).unwrap_or_default();
            remotes.push(Remote { name, url, push_urls });
        }
    }
    Ok(remotes)
}

pub fn remote_add(path: &str, name: &str, url: &str) -> AppResult<()> {
    if name.is_empty() || url.is_empty() {
        return Err(AppError::Msg("remote name and URL are required".into()));
    }
    run(path, &["remote", "add", name, url])
}

pub fn remote_remove(path: &str, name: &str) -> AppResult<()> {
    run(path, &["remote", "remove", name])
}

pub fn remote_rename(path: &str, old: &str, new: &str) -> AppResult<()> {
    run(path, &["remote", "rename", old, new])
}

pub fn remote_set_url(path: &str, name: &str, url: &str, expected: Option<&str>, push: bool) -> AppResult<()> {
    let mut args = vec!["remote", "set-url"];
    if push {
        args.push("--push");
    }
    args.extend(["--", name, url]);
    let mut pattern = String::new();
    if let Some(expected) = expected {
        pattern.push('^');
        for character in expected.chars() {
            if ".^$[]()|*+?{}\\".contains(character) {
                pattern.push('\\');
            }
            pattern.push(character);
        }
        pattern.push('$');
        args.push(&pattern);
    }
    run(path, &args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn g(dir: &Path, args: &[&str]) {
        assert!(
            repo_git_command(dir).args(args).output().unwrap().status.success(),
            "git {args:?}"
        );
    }

    #[test]
    fn add_list_rename_seturl_remove() {
        let dir = std::env::temp_dir().join(format!("gitmage-remote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        g(&dir, &["init", "-q"]);

        assert!(remote_list(p).unwrap().is_empty(), "no remotes initially");

        remote_add(p, "origin", "https://example.com/a.git").unwrap();
        let list = remote_list(p).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "origin");
        assert_eq!(list[0].url, "https://example.com/a.git");

        assert!(remote_set_url(p, "origin", "https://example.com/b.git", Some("https://example.com/aXgit"), false).is_err());
        remote_set_url(p, "origin", "https://example.com/b.git", Some("https://example.com/a.git"), false).unwrap();
        assert_eq!(remote_list(p).unwrap()[0].url, "https://example.com/b.git");

        let legacy = "git@bitbucket.org:team/repo.git";
        let backup = "git@example.com:team/repo.git";
        let migrated = "git@ssh.bitbucket.org:team/repo.git";
        g(&dir, &["remote", "set-url", "--add", "--push", "origin", legacy]);
        g(&dir, &["remote", "set-url", "--add", "--push", "origin", backup]);
        assert_eq!(remote_list(p).unwrap()[0].push_urls, [legacy, backup]);
        remote_set_url(p, "origin", migrated, Some(legacy), true).unwrap();
        let list = remote_list(p).unwrap();
        assert_eq!(list[0].url, "https://example.com/b.git");
        assert_eq!(list[0].push_urls, [migrated, backup]);

        remote_rename(p, "origin", "upstream").unwrap();
        assert_eq!(remote_list(p).unwrap()[0].name, "upstream");

        remote_remove(p, "upstream").unwrap();
        assert!(remote_list(p).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
