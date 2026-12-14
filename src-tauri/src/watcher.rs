//! Filesystem watcher (SPEC §5.1). Watches a repo's working tree and emits
//! `repo:fs-change` so the UI can refresh status live. One watcher per repo path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use tauri::{AppHandle, Emitter};

use crate::error::{AppError, AppResult};
use crate::git::cmd::repo_git_command;

fn git_directory(root: &Path, flag: &str) -> AppResult<PathBuf> {
    let output = repo_git_command(root)
        .args(["rev-parse", "--path-format=absolute", flag])
        .output()?;
    if !output.status.success() {
        return Err(AppError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    let path = String::from_utf8_lossy(&output.stdout);
    Ok(Path::new(path.trim_end_matches(['\r', '\n'])).canonicalize()?)
}

fn changes_git_metadata(path: &Path, git_dir: &Path, common_dir: &Path) -> bool {
    if path.extension().is_some_and(|ext| ext == "lock") {
        return false;
    }
    path == git_dir.join("HEAD")
        || path.strip_prefix(common_dir).is_ok_and(|relative| {
            relative.starts_with("refs")
                || relative.starts_with("reftable")
                || relative == Path::new("packed-refs")
                || relative == Path::new("HEAD")
                || changes_worktree_registration(relative)
        })
}

fn changes_worktree_registration(relative: &Path) -> bool {
    let Ok(registration) = relative.strip_prefix("worktrees") else {
        return false;
    };
    let mut parts = registration.iter();
    parts.next();
    match (parts.next(), parts.next()) {
        (None, None) => true,
        (Some(file), None) => file == "HEAD" || file == "gitdir" || file == "locked",
        _ => false,
    }
}

#[derive(Default)]
pub struct Watchers(Mutex<HashMap<String, WatchEntry>>);

struct WatchEntry {
    _watcher: RecommendedWatcher,
    healthy: Arc<AtomicBool>,
}

pub fn watch(app: &AppHandle, watchers: &Watchers, path: &str) -> AppResult<()> {
    let mut map = watchers.0.lock().unwrap();
    if map
        .get(path)
        .is_some_and(|entry| entry.healthy.load(Ordering::Acquire))
    {
        return Ok(());
    }

    let root = Path::new(path).canonicalize()?;
    let git_dir = git_directory(Path::new(path), "--absolute-git-dir")?;
    let common_dir = git_directory(Path::new(path), "--git-common-dir")?;
    let callback_root = root.clone();
    let callback_git_dir = git_dir.clone();
    let callback_common_dir = common_dir.clone();
    let app = app.clone();
    let emit_path = path.to_string();
    let healthy = Arc::new(AtomicBool::new(true));
    let callback_health = healthy.clone();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let (problem, restart) = match res {
            Ok(event) if event.need_rescan() => {
                let _ = app.emit("repo:fs-change", (&emit_path, true));
                (
                    "The system reported missed file events. Repository refresh requested."
                        .to_owned(),
                    false,
                )
            }
            Ok(event) => {
                if matches!(event.kind, notify::EventKind::Access(_)) {
                    return;
                }
                let metadata_changed = event.paths.iter().any(|path| {
                    changes_git_metadata(path, &callback_git_dir, &callback_common_dir)
                });
                if metadata_changed
                    || event.paths.is_empty()
                    || event.paths.iter().any(|path| {
                        (path.starts_with(&callback_root) || path.starts_with(&callback_git_dir))
                            && !path.starts_with(callback_common_dir.join("objects"))
                    })
                {
                    let _ = app.emit("repo:fs-change", (&emit_path, metadata_changed));
                }
                return;
            }
            Err(error) => {
                if !callback_health.swap(false, Ordering::AcqRel) {
                    return;
                }
                let _ = app.emit("repo:fs-change", (&emit_path, true));
                (
                    format!("File monitoring stopped reporting changes: {error}"),
                    true,
                )
            }
        };
        let _ = app.emit("repo:fs-error", (&emit_path, problem, restart));
    })
    .map_err(|e| AppError::Msg(format!("watcher init: {e}")))?;

    let mut directories = vec![&root];
    if !common_dir.starts_with(&root) {
        directories.push(&common_dir);
    }
    if !git_dir.starts_with(&root) && !git_dir.starts_with(&common_dir) {
        directories.push(&git_dir);
    }
    for directory in directories {
        watcher
            .watch(directory, RecursiveMode::Recursive)
            .map_err(|e| AppError::Msg(format!("watch: {e}")))?;
    }
    if !healthy.load(Ordering::Acquire) {
        return Err(AppError::Msg("File monitoring failed to start".into()));
    }

    map.insert(
        path.to_string(),
        WatchEntry {
            _watcher: watcher,
            healthy,
        },
    );
    Ok(())
}

pub fn unwatch(watchers: &Watchers, path: &str) {
    watchers.0.lock().unwrap().remove(path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn observes_external_refs_and_registrations_from_linked_worktree() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let linked = temp.path().join("linked");
        std::fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let output = repo_git_command(&repo).args(args).output().unwrap();
            assert!(output.status.success(), "{args:?}: {:?}", output);
        };
        git(&["init"]);
        git(&[
            "-c",
            "user.name=Watcher",
            "-c",
            "user.email=watcher@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "Initial",
        ]);
        git(&["worktree", "add", "--detach", linked.to_str().unwrap()]);
        let git_dir = git_directory(&linked, "--absolute-git-dir").unwrap();
        let common_dir = git_directory(&linked, "--git-common-dir").unwrap();
        assert_ne!(git_dir, common_dir);

        let (send, receive) = mpsc::channel();
        let (send_registration, receive_registration) = mpsc::channel();
        let branch = common_dir.join("refs/heads/external");
        let registration = common_dir.join("worktrees/another-tree");
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let Ok(event) = event {
                    if event.paths.iter().any(|path| {
                        path == &branch && changes_git_metadata(path, &git_dir, &common_dir)
                    }) {
                        let _ = send.send(branch.exists());
                    }
                    if event.paths.iter().any(|path| {
                        path.starts_with(&registration)
                            && changes_git_metadata(path, &git_dir, &common_dir)
                    }) {
                        let _ = send_registration.send(());
                    }
                }
            })
            .unwrap();
        watcher
            .watch(
                &git_directory(&linked, "--git-common-dir").unwrap(),
                RecursiveMode::Recursive,
            )
            .unwrap();
        git(&["branch", "external"]);
        assert!(receive.recv_timeout(Duration::from_secs(8)).unwrap());
        git(&["branch", "-D", "external"]);
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while receive
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .unwrap()
        {}
        let another = temp.path().join("another-tree");
        git(&["worktree", "add", "--detach", another.to_str().unwrap()]);
        receive_registration
            .recv_timeout(Duration::from_secs(8))
            .unwrap();
    }
}
