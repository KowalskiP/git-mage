use serde::{Deserialize, Serialize};

/// A reusable git identity (SPEC #6 profiles): name/email plus optional signing
/// key and SSH key, applied to a repo's local config in one click.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub user_name: String,
    pub user_email: String,
    /// GPG key id or SSH pubkey path; empty disables signing config.
    pub signing_key: String,
    /// "openpgp" | "ssh" | "" (unset).
    pub signing_format: String,
    /// Path to an SSH private key; empty leaves core.sshCommand untouched.
    pub ssh_key_path: String,
}

/// A freshly generated key (SSH or GPG), returned to the profile UI so it can
/// wire the key into a profile. No private material or passphrase is included.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedKey {
    /// "ssh" | "gpg".
    pub kind: String,
    /// SSH: absolute path to the new private key (for `core.sshCommand` /
    /// `ssh_key_path`). GPG: empty.
    pub path: String,
    /// SSH: the public-key line (to copy to the forge). GPG: the key
    /// fingerprint (for `user.signingkey`).
    pub public: String,
}

/// One commit in a file's history (SPEC: file history).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileLog {
    pub sha: String,
    pub file: String,
    pub deleted: bool,
    pub summary: String,
    pub author: String,
    /// Author time, unix epoch seconds.
    pub time: i64,
}

/// One annotated line of `git blame` output.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BlameLine {
    pub line: u32,
    /// Short (8-char) commit sha that last touched the line.
    pub sha: String,
    pub author: String,
    /// Author time, unix epoch seconds.
    pub time: i64,
    pub content: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RepoMeta {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub alias: Option<String>,
    pub favorite: bool,
    pub last_opened: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct FileEntry {
    pub path: String,
    #[serde(rename = "oldPath", skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    /// Short git status code: "M", "A", "D", "R", "??", …
    pub status: String,
    pub staged: bool,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RepoStatus {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<FileEntry>,
    pub unstaged: Vec<FileEntry>,
    pub untracked: Vec<FileEntry>,
    pub conflicted: Vec<FileEntry>,
    /// True when a merge is in progress (MERGE_HEAD present).
    pub merge_in_progress: bool,
    /// True when a rebase is in progress (rebase-merge/rebase-apply present).
    pub rebase_in_progress: bool,
    pub rebase_abort_only: bool,
    /// In-progress sequencer op: "cherry-pick" | "revert" | "" (none).
    pub sequencer: String,
    pub sequencer_stageable_submodules: Vec<String>,
}

/// One line segment in the commit graph, drawn from this row toward the next.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdge {
    pub from: u32,
    pub to: u32,
    pub color: u32,
}

/// One commit, with its computed lane/column position and outgoing edges.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GraphRow {
    pub sha: String,
    pub summary: String,
    pub author: String,
    /// Author time, unix epoch seconds.
    pub time: i64,
    /// Decoration names pointing at this commit (branches, tags, HEAD).
    pub refs: Vec<String>,
    pub column: u32,
    pub color: u32,
    pub edges: Vec<GraphEdge>,
    /// True for the synthetic "working directory" node at the top of the graph.
    pub wip: bool,
}

/// One page of the commit graph, plus the cursor needed to fetch the next page.
///
/// The lane layout is a stateful sweep from newest to oldest, so an append-only
/// scroll can't just fetch "the next N commits" — it must resume the sweep with
/// the lane state left behind by the previous page. `lanes` is that opaque
/// cursor (each entry is the sha a column is routing toward, or null for an
/// empty column); callers pass it straight back to `graph_more`.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GraphPage {
    pub rows: Vec<GraphRow>,
    pub lanes: Vec<Option<String>>,
    /// True when fewer commits than requested were available (history is done).
    pub at_end: bool,
}

/// A local branch with its tracking state, for the sidebar tree (SPEC §6.4).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LocalBranch {
    pub name: String,
    pub current: bool,
    pub ahead: u32,
    pub behind: u32,
}

/// Local + remote branches for the sidebar explorer.
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct BranchList {
    pub local: Vec<LocalBranch>,
    /// Remote-tracking branches, full short names like "origin/main".
    pub remote: Vec<String>,
}

/// A configured git remote (SPEC §6.4).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    pub name: String,
    pub url: String,
    pub push_urls: Vec<String>,
}

/// A git submodule and its working state (SPEC §6.8).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Submodule {
    pub path: String,
    pub sha: String,
    /// "ok" | "modified" | "uninitialized" | "conflict"
    pub status: String,
    /// The `(heads/main)`-style description, parens stripped.
    pub describe: String,
}

/// A Git LFS-tracked file (`git lfs ls-files`).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LfsFile {
    pub path: String,
    pub oid: String,
    /// True when the object is present locally (ls-files `*` marker); false for
    /// a not-yet-downloaded pointer (`-`).
    pub downloaded: bool,
    /// Lock owner when this path is locked on the remote, else empty.
    pub lock_owner: String,
}

/// Aggregate Git LFS state for a repo (SPEC §M5).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LfsStatus {
    /// Whether the `git lfs` extension is installed.
    pub installed: bool,
    /// `git lfs version` string (empty if not installed).
    pub version: String,
    /// True when this repo actually uses LFS (has tracked patterns or files).
    pub used: bool,
    /// Tracked patterns from `.gitattributes` (e.g. `*.psd`).
    pub patterns: Vec<String>,
    pub files: Vec<LfsFile>,
}

/// A coding agent CLI that can run inside a worktree (SPEC §10.2).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub id: String,
    pub name: String,
    pub command: String,
    pub available: bool,
    /// Resolved absolute path when available.
    pub path: Option<String>,
}

/// A git worktree (the base unit for agent sessions, SPEC §6.7 / §10).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub path: String,
    /// Short branch name, or None when detached.
    pub branch: Option<String>,
    pub head: String,
    pub locked: bool,
    /// The primary worktree (the original repo checkout).
    pub is_main: bool,
    pub ahead: u32,
    pub behind: u32,
    /// Count of uncommitted changes in this worktree.
    pub changes: u32,
}

/// One commit in a rebase todo range (base..HEAD), oldest first.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RebaseCommit {
    pub sha: String,
    pub subject: String,
}

/// One stash entry.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StashEntry {
    /// Stash ref, e.g. "stash@{0}".
    pub id: String,
    pub message: String,
}

/// One hunk of a file's diff, plus a self-contained patch that stages/unstages it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    /// The `@@ -a,b +c,d @@ …` header line.
    pub header: String,
    /// Body lines (each prefixed with ` `, `+`, or `-`).
    pub lines: Vec<String>,
    /// Full applyable patch (file header + this hunk) for `git apply --cached`.
    pub patch: String,
    pub lfs_pointer: bool,
}

/// Old and new contents of a file, for a side-by-side diff view.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DiffSides {
    pub old_text: String,
    pub new_text: String,
    pub binary: bool,
}

/// Full detail of a single commit, for the detail sidebar.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CommitDetail {
    pub sha: String,
    pub summary: String,
    pub body: String,
    pub author: String,
    pub email: String,
    pub time: i64,
    pub parents: Vec<String>,
    pub files: Vec<FileEntry>,
    /// Signature state mapped from git's `%G?`: "good" | "bad" | "unknown" |
    /// "expired" | "revoked" | "" (none/uncheckable).
    pub signature: String,
    /// Signer identity from `%GS` (empty when unsigned).
    pub signer: String,
}

/// Detected code-hosting provider for a repo's remote (SPEC §M6).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ForgeInfo {
    /// "github" | "gitlab" | "bitbucket" | "" (unknown/no remote).
    pub provider: String,
    pub host: String,
    pub remote_name: String,
    pub owner: String,
    pub repo: String,
    /// Whether a token for this provider is stored in the keychain.
    pub has_token: bool,
}

/// A repo's network connection + stored-credential state, for the credentials
/// UI (enter passwords for SSH/HTTPS). No secrets are included — only whether
/// one is stored and, for HTTPS, the (non-secret) username.
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInfo {
    /// Remote host (e.g. "github.com"), or empty when there's no remote.
    pub host: String,
    /// "https" | "ssh" | "" (unknown/no remote).
    pub scheme: String,
    /// Configured SSH key path (`core.sshCommand -i`), for SSH remotes.
    pub ssh_key: String,
    /// Whether an HTTPS username/password is stored for this host.
    pub has_https_cred: bool,
    /// Stored HTTPS username (empty when none).
    pub https_username: String,
    /// Whether a passphrase is stored for the configured SSH key.
    pub has_ssh_passphrase: bool,
}

/// A pull/merge request from a forge API (SPEC §M6).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ForgePull {
    pub number: i64,
    pub title: String,
    pub author: String,
    /// "open" | "merged" | "closed" | "declined".
    pub state: String,
    pub draft: bool,
    pub url: String,
    pub source: String,
    pub head_sha: Option<String>,
    pub base_sha: Option<String>,
    pub head_repository: Option<String>,
    pub base_repository: Option<String>,
    pub target: String,
    pub updated: String,
}

/// An issue from a forge API (SPEC §M6).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ForgeIssue {
    pub number: i64,
    pub title: String,
    pub description: String,
    pub author: String,
    pub state: String,
    pub url: String,
    pub comments: i64,
    pub updated: String,
}

/// Gitflow branching state for a repo (SPEC §M5).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GitflowConfig {
    /// Whether a develop branch exists (treated as "gitflow initialised").
    pub initialized: bool,
    pub update_submodules: bool,
    /// Production branch (gitflow.branch.master or detected main/master).
    pub main: String,
    /// Integration branch (gitflow.branch.develop, default "develop").
    pub develop: String,
    pub feature_prefix: String,
    pub release_prefix: String,
    pub hotfix_prefix: String,
    /// Current branch name.
    pub current: String,
    /// Flow kind of the current branch: "feature" | "release" | "hotfix" | "".
    pub current_kind: String,
    /// Name part of the current flow branch (after its prefix).
    pub current_name: String,
}

/// Commit-signing configuration for a repo (SPEC §M5).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SigningConfig {
    /// `commit.gpgsign` — sign new commits by default.
    pub sign: bool,
    /// `gpg.format` — "openpgp" (GPG) or "ssh".
    pub format: String,
    /// `user.signingkey` — key id (GPG) or public-key path (SSH).
    pub key: String,
}
