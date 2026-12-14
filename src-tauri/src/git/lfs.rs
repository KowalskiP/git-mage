//! Git LFS operations (SPEC §M5): detect git-lfs, list tracked patterns and
//! files with download/lock state, pull objects, track new patterns, and
//! lock/unlock files.
//!
//! All shelling out to `git lfs` — LFS has no gitoxide equivalent. Locks need a
//! configured remote LFS server; without one `git lfs locks` errors, which we
//! treat as "no locks" rather than failing the whole status.

use std::collections::HashMap;
use crate::git::cmd::repo_git_command;

use crate::error::{AppError, AppResult};
use crate::model::{LfsFile, LfsStatus};

fn output(path: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
    repo_git_command(path).args(args).output()
}

/// Aggregate LFS state for the repo. Never errors on a healthy repo — if
/// git-lfs is missing it returns `installed: false` and empty collections.
pub fn lfs_status(path: &str) -> AppResult<LfsStatus> {
    let ver = output(path, &["lfs", "version"]);
    let (installed, version) = match ver {
        Ok(o) if o.status.success() => {
            (true, String::from_utf8_lossy(&o.stdout).trim().to_string())
        }
        _ => (false, String::new()),
    };
    if !installed {
        return Ok(LfsStatus {
            installed: false,
            version: String::new(),
            used: false,
            patterns: vec![],
            files: vec![],
        });
    }

    let patterns = tracked_patterns(path);
    let locks = locks_map(path);
    let files = ls_files(path, &locks);
    let used = !patterns.is_empty() || !files.is_empty();

    Ok(LfsStatus { installed: true, version, used, patterns, files })
}

/// Patterns from `git lfs track` (the "Listing tracked patterns" section).
fn tracked_patterns(path: &str) -> Vec<String> {
    let out = match output(path, &["lfs", "track"]) {
        Ok(o) if o.status.success() => o,
        _ => return vec![],
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut patterns = Vec::new();
    let mut in_tracked = false;
    for line in text.lines() {
        let t = line.trim_start();
        if line.starts_with("Listing tracked") {
            in_tracked = true;
            continue;
        }
        if line.starts_with("Listing excluded") {
            in_tracked = false;
            continue;
        }
        if in_tracked && line.starts_with(' ') && !t.is_empty() {
            // "    *.psd (.gitattributes)" → "*.psd"
            let pat = t.split(" (").next().unwrap_or(t).trim();
            if !pat.is_empty() {
                patterns.push(pat.to_string());
            }
        }
    }
    patterns
}

/// Files from `git lfs ls-files`: `<oid> <*|-> <path>`.
fn ls_files(path: &str, locks: &HashMap<String, String>) -> Vec<LfsFile> {
    let out = match output(path, &["lfs", "ls-files"]) {
        Ok(o) if o.status.success() => o,
        _ => return vec![],
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut files = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, ' ');
        let oid = parts.next().unwrap_or("").to_string();
        let marker = parts.next().unwrap_or("");
        let p = parts.next().unwrap_or("").trim().to_string();
        if p.is_empty() {
            continue;
        }
        files.push(LfsFile {
            lock_owner: locks.get(&p).cloned().unwrap_or_default(),
            path: p,
            oid,
            downloaded: marker == "*",
        });
    }
    files
}

/// Map of locked path → owner name, via `git lfs locks --json`. Empty when no
/// remote LFS server is configured (the common offline case).
fn locks_map(path: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let out = match output(path, &["lfs", "locks", "--json"]) {
        Ok(o) if o.status.success() => o,
        _ => return map,
    };
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
        if let Some(arr) = val.as_array() {
            for lock in arr {
                let p = lock.get("path").and_then(|v| v.as_str()).unwrap_or("");
                let owner = lock
                    .get("owner")
                    .and_then(|o| o.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !p.is_empty() {
                    map.insert(p.to_string(), owner.to_string());
                }
            }
        }
    }
    map
}

fn run(path: &str, args: &[&str], network: bool) -> AppResult<()> {
    let mut cmd = repo_git_command(path);
    cmd.args(args);
    if network {
        cmd.env("GIT_TERMINAL_PROMPT", "0");
    }
    let out = cmd.output().map_err(|e| AppError::Git(format!("git: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let outp = String::from_utf8_lossy(&out.stdout);
        return Err(AppError::Git(
            format!("{}\n{}", err.trim(), outp.trim()).trim().to_string(),
        ));
    }
    Ok(())
}

const MAX_POINTER_BYTES: usize = 1024;
const POINTER_VERSION: &[u8] = b"version https://git-lfs.github.com/spec/v1";

fn pointer_lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

fn small_pointer(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_POINTER_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take((MAX_POINTER_BYTES + 1) as u64).read_to_end(&mut bytes).ok()?;
    let valid = {
        let mut lines = pointer_lines(&bytes);
        bytes.len() <= MAX_POINTER_BYTES && lines.next() == Some(POINTER_VERSION)
            && lines.any(|line| {
                line.strip_prefix(b"oid sha256:").is_some_and(|oid| {
                    oid.len() == 64 && oid.iter().all(u8::is_ascii_hexdigit)
                })
            })
    };
    valid.then_some(bytes)
}

fn with_input(path: &str, args: &[&str], input: &[u8]) -> AppResult<std::process::Output> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = repo_git_command(path)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let result = std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(input));
        let result = child.wait_with_output();
        let write = writer.join().expect("Git input writer");
        result.and_then(|output| {
            if output.status.success() {
                write?;
            }
            Ok(output)
        })
    })?;
    Ok(result)
}

fn checked_pointers<'a>(
    path: &str,
    candidates: &'a [(&'a str, Vec<u8>)],
) -> AppResult<Vec<(&'a str, &'a [u8])>> {
    let inputs: Vec<u8> = candidates
        .iter()
        .flat_map(|(file, _)| file.bytes().chain([0]))
        .collect();
    let attrs = with_input(path, &["check-attr", "-z", "--stdin", "filter"], &inputs)?;
    if !attrs.status.success() {
        return Ok(Vec::new());
    }
    let filters: std::collections::HashSet<_> = attrs
        .stdout
        .split(|byte| *byte == 0)
        .collect::<Vec<_>>()
        .as_chunks::<3>().0
        .iter()
        .filter_map(|fields| (fields[1] == b"filter" && fields[2] == b"lfs").then_some(fields[0]))
        .collect();
    let candidates: Vec<_> = candidates
        .iter()
        .filter(|(file, _)| filters.contains(file.as_bytes()))
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec!["--literal-pathspecs", "ls-files", "--stage", "-z", "--"];
    args.extend(candidates.iter().map(|(file, _)| *file));
    let stage = output(path, &args)?;
    if !stage.status.success() {
        return Ok(Vec::new());
    }
    let entries: HashMap<_, _> = stage
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let (fields, file) = std::str::from_utf8(entry).ok()?.split_once('\t')?;
            let mut fields = fields.split_ascii_whitespace();
            if !matches!(fields.next()?, "100644" | "100755") {
                return None;
            }
            let oid = fields.next()?;
            (fields.next()? == "0").then_some((file, oid))
        })
        .collect();

    // Resolve immutable blob IDs before reading content. Large staged blobs
    // never enter the batch output, even if the working file looks like a pointer.
    let objects: Vec<_> = candidates
        .iter()
        .filter_map(|(file, bytes)| entries.get(file).map(|oid| (*file, bytes.as_slice(), *oid)))
        .collect();
    if objects.is_empty() {
        return Ok(Vec::new());
    }
    let queries: String = objects
        .iter()
        .map(|(_, _, oid)| format!("{oid}\n"))
        .collect();
    let sizes = with_input(
        path,
        &["cat-file", "--batch-check=%(objectsize)"],
        queries.as_bytes(),
    )?;
    if !sizes.status.success() {
        return Ok(Vec::new());
    }
    let sizes = String::from_utf8_lossy(&sizes.stdout);
    let mut verified = Vec::new();
    for ((file, pointer, oid), size) in objects.into_iter().zip(sizes.lines()) {
        if let Ok(size) = size.parse::<usize>() {
            if size <= MAX_POINTER_BYTES {
                verified.push((file, pointer, oid, size));
            }
        }
    }
    if verified.is_empty() {
        return Ok(Vec::new());
    }
    let queries: String = verified
        .iter()
        .map(|(_, _, oid, _)| format!("{oid}\n"))
        .collect();
    let blobs = with_input(path, &["cat-file", "--batch"], queries.as_bytes())?;
    if !blobs.status.success() {
        return Ok(Vec::new());
    }
    let mut data = blobs.stdout.as_slice();
    let mut matching = Vec::new();
    for (file, pointer, oid, size) in verified {
        let header = format!("{oid} blob {size}\n");
        let Some(rest) = data.strip_prefix(header.as_bytes()) else {
            break;
        };
        let Some((blob, rest)) = rest.split_at_checked(size) else {
            break;
        };
        let Some(rest) = rest.strip_prefix(b"\n") else {
            break;
        };
        data = rest;
        if pointer_lines(blob).eq(pointer_lines(pointer)) {
            matching.push((file, pointer));
        }
    }
    Ok(matching)
}

pub(super) fn refresh_between_trees(path: &str, before: &str, after: &str) -> AppResult<()> {
    refresh_between_trees_with_credentials(path, before, after, &super::NetworkCredentials::default())
}

fn download_pointer(path: &str, file: &str, pointer: &[u8], credentials: &super::NetworkCredentials) -> AppResult<()> {
    use std::{io::Write, process::Stdio};

    // Smudge honors the configured remote and LFS path exclusions.
    let mut child = super::ops::git_command_with_credentials(path, true, credentials)?
        .args(["lfs", "smudge", "--", file])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let write = child.stdin.take().expect("piped stdin").write_all(pointer);
    let result = child.wait_with_output()?;
    if !result.status.success() {
        return Err(AppError::Git(String::from_utf8_lossy(&result.stderr).trim().into()));
    }
    write?;
    Ok(())
}

pub(super) fn refresh_between_trees_with_credentials(
    path: &str,
    before: &str,
    after: &str,
    credentials: &super::NetworkCredentials,
) -> AppResult<()> {
    if std::env::var("GIT_LFS_SKIP_SMUDGE")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        return Ok(());
    }
    let diff = output(
        path,
        &[
            "diff",
            "--no-ext-diff",
            "--name-only",
            "--diff-filter=ACMRT",
            "-z",
            before,
            after,
            "--",
        ],
    )?;
    if !diff.status.success() {
        return Ok(());
    }
    let root = std::path::Path::new(path);
    let candidates: Vec<_> = diff
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .filter_map(|file| {
            let file = std::str::from_utf8(file).ok()?;
            small_pointer(&root.join(file)).map(|pointer| (file, pointer))
        })
        .collect();
    if candidates.is_empty() || !output(path, &["lfs", "version"])?.status.success() {
        return Ok(());
    }
    let checkout = |patterns: &[&str]| {
        let mut args = vec!["lfs", "checkout", "--"];
        args.extend_from_slice(patterns);
        run(path, &args, false)
    };
    let mut failed = 0;
    let mut first_failure = None;
    for group in candidates.chunks(64) {
        let files: Vec<_> = checked_pointers(path, group)?.into_iter().map(|(file, pointer)| {
            let mut pattern = String::from("/");
            for ch in file.chars() {
                if matches!(ch, '\\' | '*' | '?' | '[' | ']') {
                    pattern.push('\\');
                }
                pattern.push(ch);
            }
            (file, pointer, pattern)
        }).collect();
        if files.is_empty() {
            continue;
        }

        // Checkout reads the local LFS cache without downloading. This also
        // hydrates cached files before a missing object can fail the refresh.
        let patterns: Vec<_> = files.iter().map(|(_, _, pattern)| pattern.as_str()).collect();
        checkout(&patterns)?;
        let mut downloaded = Vec::new();
        for (file, pointer, pattern) in &files {
            let Some(current) = small_pointer(&root.join(file)) else {
                continue;
            };
            if !pointer_lines(&current).eq(pointer_lines(pointer)) {
                continue;
            }
            match download_pointer(path, file, &current, credentials) {
                Ok(()) => downloaded.push(pattern.as_str()),
                Err(error) => {
                    failed += 1;
                    first_failure.get_or_insert_with(|| format!("{file}: {error}"));
                }
            }
        }
        if !downloaded.is_empty() {
            checkout(&downloaded)?;
        }
    }
    if let Some(first) = first_failure {
        return Err(AppError::Git(format!("Could not download {failed} changed LFS file(s). {first}")));
    }
    Ok(())
}

/// Download all LFS objects for the current ref (`git lfs pull`).
pub fn lfs_pull(path: &str, credentials: &super::NetworkCredentials) -> AppResult<()> {
    super::ops::run_with_credentials(path, &["lfs", "pull"], true, credentials)
}

/// Track a new pattern, writing it into `.gitattributes`.
pub fn lfs_track(path: &str, pattern: &str) -> AppResult<()> {
    run(path, &["lfs", "track", pattern], false)
}

/// Lock a file on the remote (`git lfs lock`).
pub fn lfs_lock(path: &str, file: &str) -> AppResult<()> {
    run(path, &["lfs", "lock", file], true)
}

/// Release a lock (`git lfs unlock`).
pub fn lfs_unlock(path: &str, file: &str) -> AppResult<()> {
    run(path, &["lfs", "unlock", file], true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn batches_literal_paths_and_skips_locally_edited_or_untracked_pointers() {
        let fixture = tempfile::tempdir().unwrap();
        let dir = fixture.path();
        let path = dir.to_str().unwrap();
        g(dir, &["init", "-q"]);
        std::fs::write(dir.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
        g(dir, &["config", "filter.lfs.clean", "cat"]);
        let pointer = format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 100\n",
            "a".repeat(64)
        );
        let local = pointer.replace(&"a".repeat(64), &"b".repeat(64));
        for file in ["match [1].bin", "large.bin", "edited.bin"] {
            std::fs::write(dir.join(file), pointer.as_bytes()).unwrap();
        }
        std::fs::write(dir.join("large.bin"), vec![b'x'; 2000]).unwrap();
        g(
            dir,
            &[
                "add",
                "--",
                ".gitattributes",
                "match [1].bin",
                "large.bin",
                "edited.bin",
            ],
        );
        let candidates = [
            ("large.bin", pointer.clone().into_bytes()),
            ("edited.bin", local.into_bytes()),
            ("untracked.bin", pointer.clone().into_bytes()),
            ("match [1].bin", pointer.clone().into_bytes()),
        ];
        assert_eq!(
            checked_pointers(path, &candidates).unwrap(),
            vec![("match [1].bin", pointer.as_bytes())]
        );
    }

    fn g(dir: &Path, args: &[&str]) {
        assert!(
            repo_git_command(dir).args(args).output().unwrap().status.success(),
            "git {args:?}"
        );
    }

    fn lfs_available() -> bool {
        crate::git::cmd::git_command()
            .args(["lfs", "version"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    #[test]
    fn status_lists_patterns_and_files() {
        if !lfs_available() {
            eprintln!("git-lfs not installed; skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("gitmage-lfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "t@t"]);
        g(&dir, &["config", "user.name", "t"]);
        g(&dir, &["lfs", "install", "--local"]);
        g(&dir, &["lfs", "track", "*.bin"]);
        std::fs::write(dir.join("data.bin"), vec![0u8; 1024]).unwrap();
        std::fs::write(dir.join("readme.txt"), "plain\n").unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-q", "-m", "lfs"]);

        let st = lfs_status(p).unwrap();
        assert!(st.installed);
        assert!(st.used, "repo uses LFS");
        assert!(st.patterns.iter().any(|p| p == "*.bin"), "patterns: {:?}", st.patterns);
        assert_eq!(st.files.len(), 1, "one tracked file");
        assert_eq!(st.files[0].path, "data.bin");
        assert!(st.files[0].downloaded, "object present locally");

        std::fs::write(dir.join("data.bin"), vec![1u8; 1024]).unwrap();
        let hunks = super::super::file_hunks(p, "data.bin", false).unwrap();
        assert_eq!(hunks.len(), 1);
        super::super::discard_hunk(p, "data.bin", &hunks[0].patch, None).unwrap();
        assert_eq!(std::fs::read(dir.join("data.bin")).unwrap(), vec![0u8; 1024]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_lfs_repo_reports_unused() {
        if !lfs_available() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("gitmage-lfs-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        g(&dir, &["init", "-q"]);
        let st = lfs_status(dir.to_str().unwrap()).unwrap();
        assert!(st.installed);
        assert!(!st.used);
        assert!(st.files.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn applying_a_patch_hydrates_only_its_lfs_changes() {
        if !lfs_available() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("checkout");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.to_str().unwrap();
        g(&dir, &["init", "-q"]);
        g(&dir, &["config", "user.email", "test@example.com"]);
        g(&dir, &["config", "user.name", "Test"]);
        g(&dir, &["lfs", "install", "--local"]);
        g(&dir, &["lfs", "track", "*.bin"]);
        std::fs::write(dir.join("other.bin"), [7; 2048]).unwrap();
        g(&dir, &["add", "."]);
        g(&dir, &["commit", "-qm", "base"]);
        let text = |args: &[&str]| {
            let result = output(path, args).unwrap();
            assert!(result.status.success(), "git {args:?}");
            String::from_utf8_lossy(&result.stdout).trim_end().to_owned()
        };
        let base = text(&["rev-parse", "HEAD"]);
        let file = "target [1].bin";
        std::fs::write(dir.join(file), [8; 2048]).unwrap();
        g(&dir, &["add", "--", file]);
        let patch = output(path, &["diff", "--cached", "--binary"]).unwrap();
        assert!(patch.status.success());
        let patch_file = temp.path().join("changes [1].patch");
        std::fs::write(&patch_file, patch.stdout).unwrap();
        g(&dir, &["commit", "-qm", "add object"]);
        let pointer = text(&["show", &format!("HEAD:{file}")]);
        let oid = pointer.lines().find_map(|line| line.strip_prefix("oid sha256:")).unwrap();
        let object = dir.join(".git/lfs/objects").join(&oid[..2]).join(&oid[2..4]).join(oid);
        let remote = temp.path().join("remote.git");
        g(&dir, &["init", "--bare", remote.to_str().unwrap()]);
        g(&dir, &["remote", "add", "origin", remote.to_str().unwrap()]);
        g(&dir, &["push", "origin", "HEAD"]);
        g(&dir, &["reset", "--hard", &base]);
        std::fs::remove_file(&object).unwrap();
        let other_pointer = output(path, &["show", ":other.bin"]).unwrap().stdout;
        std::fs::write(dir.join("other.bin"), &other_pointer).unwrap();
        g(&dir, &["config", "filter.lfs.process", "git-lfs filter-process --skip"]);

        super::super::ops::apply_local_patch(path, patch_file.to_str().unwrap(), None).unwrap();

        assert!(object.exists());
        assert_eq!(std::fs::read(dir.join(file)).unwrap(), vec![8; 2048]);
        assert_eq!(std::fs::read(dir.join("other.bin")).unwrap(), other_pointer);
        assert_eq!(text(&["rev-parse", "HEAD"]), base);
        assert_eq!(text(&["diff", "--cached", "--name-only"]), file);
    }

    #[test]
    fn refresh_only_checks_out_changed_pointers() {
        if !lfs_available() {
            return;
        }
        let fixture = tempfile::tempdir().unwrap();
        let dir = fixture.path();
        let path = dir.to_str().unwrap();
        g(dir, &["init", "-q"]);
        g(dir, &["config", "user.email", "test@example.com"]);
        g(dir, &["config", "user.name", "Test"]);
        g(dir, &["lfs", "install", "--local"]);
        g(dir, &["lfs", "track", "*.bin"]);
        std::fs::write(dir.join("unrelated.bin"), [7; 2048]).unwrap();
        g(dir, &["add", "."]);
        g(dir, &["commit", "-qm", "base"]);
        let before = output(path, &["rev-parse", "HEAD"]).unwrap();
        let file = "data [1], v2.bin";
        std::fs::write(dir.join(file), [8; 2048]).unwrap();
        let cached = "zz cached.bin";
        std::fs::write(dir.join(cached), [9; 2048]).unwrap();
        let later = "zy downloadable.bin";
        std::fs::write(dir.join(later), [10; 2048]).unwrap();
        g(dir, &["add", "--", file, cached, later]);
        g(dir, &["commit", "-qm", "add object"]);
        let remote = dir.join(".git").join("fixture-lfs.git");
        g(dir, &["init", "--bare", remote.to_str().unwrap()]);
        g(dir, &["remote", "add", "origin", remote.to_str().unwrap()]);
        g(dir, &["push", "origin", "HEAD"]);
        for name in [file, cached, later, "unrelated.bin"] {
            let pointer = output(path, &["cat-file", "blob", &format!(":{name}")]).unwrap();
            assert!(pointer.status.success());
            let bytes = if name == file {
                std::str::from_utf8(&pointer.stdout).unwrap().replace('\n', "\r\n").into_bytes()
            } else {
                pointer.stdout
            };
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        let pointer = std::fs::read_to_string(dir.join(file)).unwrap();
        let oid_path = |pointer: &str| {
            let oid = pointer.lines().find_map(|line| line.strip_prefix("oid sha256:")).unwrap();
            std::path::PathBuf::from(&oid[..2]).join(&oid[2..4]).join(oid)
        };
        let object = dir.join(".git/lfs/objects").join(oid_path(&pointer));
        std::fs::remove_file(&object).unwrap();

        let before = String::from_utf8_lossy(&before.stdout);
        refresh_between_trees(path, before.trim(), "HEAD").unwrap();

        assert!(object.exists());
        assert_eq!(std::fs::read(dir.join(file)).unwrap(), vec![8; 2048]);
        assert!(small_pointer(&dir.join("unrelated.bin")).is_some());
        let cached_pointer = output(path, &["cat-file", "blob", &format!(":{cached}")]).unwrap();
        assert!(cached_pointer.status.success());
        std::fs::write(dir.join(cached), cached_pointer.stdout).unwrap();
        let later_pointer = output(path, &["cat-file", "blob", &format!(":{later}")]).unwrap();
        assert!(later_pointer.status.success());
        let later_path = oid_path(std::str::from_utf8(&later_pointer.stdout).unwrap());
        std::fs::write(dir.join(later), later_pointer.stdout).unwrap();
        std::fs::remove_file(dir.join(".git/lfs/objects").join(later_path)).unwrap();
        std::fs::remove_file(remote.join("lfs/objects").join(oid_path(&pointer))).unwrap();
        std::fs::write(dir.join(file), pointer).unwrap();
        std::fs::remove_file(&object).unwrap();

        let error = refresh_between_trees(path, before.trim(), "HEAD").unwrap_err().to_string();
        assert!(error.contains("Could not download 1 changed LFS file"), "{error}");
        assert!(error.contains(file), "{error}");
        assert_eq!(std::fs::read(dir.join(cached)).unwrap(), vec![9; 2048]);
        assert_eq!(std::fs::read(dir.join(later)).unwrap(), vec![10; 2048]);
        assert!(small_pointer(&dir.join(file)).is_some());
        assert!(small_pointer(&dir.join("unrelated.bin")).is_some());
    }
}
