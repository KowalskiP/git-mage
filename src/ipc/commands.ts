// Typed wrappers around Tauri commands (src-tauri/src/ipc/commands.rs).
import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  AgentInfo,
  AgentSession,
  CommitDetail,
  DiffSides,
  GraphPage,
  Hunk,
  BlameLine,
  FileLog,
  RebaseCommit,
  RepoMeta,
  RepoStatus,
  BranchList,
  ForgeInfo,
  ForgeIssue,
  ForgePull,
  ConnectionInfo,
  GeneratedKey,
  PullRepository,
  GitflowConfig,
  LfsStatus,
  Profile,
  Remote,
  SigningConfig,
  StashEntry,
  Submodule,
  TermSession,
  Worktree,
} from "../types/git";

export const listRepos = () => invoke<RepoMeta[]>("list_repos");

export const openRepo = (path: string, confirmedPath?: string) =>
  invoke<RepoMeta | { trustPath: string }>("open_repo", { path, confirmedPath });

export const removeRepo = (id: number) => invoke<void>("remove_repo", { id });

export const setFavorite = (id: number, favorite: boolean) =>
  invoke<void>("set_favorite", { id, favorite });

export const repoStatus = (path: string) => invoke<RepoStatus>("repo_status", { path });

export const graphLoad = (path: string, limit?: number, refs?: string[]) =>
  invoke<GraphPage>("graph_load", { path, limit, refs });

/** Ranked ref set for the default "compact" graph (issue #2); passed back as `refs`. */
export const graphDefaultRefs = (path: string) =>
  invoke<string[]>("graph_default_refs", { path });
export const graphReachable = (path: string, commits: string[]) =>
  invoke<string[]>("graph_reachable", { path, commits });

export const graphMore = (
  path: string,
  skip: number,
  limit: number,
  lanes: (string | null)[],
  refs?: string[],
) => invoke<GraphPage>("graph_more", { path, skip, limit, lanes, refs });

export const commitDetail = (path: string, sha: string) =>
  invoke<CommitDetail>("commit_detail", { path, sha });

export const rangePatch = (path: string, commits: string[], workingTree: boolean) =>
  invoke<number[]>("range_patch", { path, commits, workingTree });
export const applyLocalPatch = (path: string, file: string, message?: string) =>
  invoke<void>("apply_local_patch", { path, file, ...(message === undefined ? {} : { message }) });
export interface CloudPatchDraft {
  title: string;
  description: string | null;
  patches: { id: string; baseBranchName: string | null; baseCommitSha: string; gitRepositoryId: string }[];
}
export interface CloudPatchListItem {
  id: string;
  title: string;
  description: string | null;
  role: string | null;
  updatedAt: string | null;
}
export const listCloudPatches = (token: string) =>
  invoke<CloudPatchListItem[]>("list_cloud_patches", { token });
export const gitKrakenHasCredential = () => invoke<boolean>("gitkraken_has_credential");
export const gitKrakenSaveCredential = (token: string) => invoke<void>("gitkraken_save_credential", { token });
export const gitKrakenClearCredential = () => invoke<void>("gitkraken_clear_credential");
export const readCloudPatchDraft = (link: string, token: string) =>
  invoke<CloudPatchDraft>("read_cloud_patch_draft", { link, token });
export const downloadCloudPatch = (id: string, token: string) =>
  invoke<number[]>("download_cloud_patch", { id, token });
export type CloudPatchVisibility = "public" | "private" | "invite_only";
export type CloudPatchCollaboratorRole = "admin" | "editor" | "viewer";
export interface CloudPatchAccess {
  draft: { title: string; visibility: string; role: string | null; organizationId: string | null };
  users: { userId: string; role: string }[];
  members: { id: string; name: string; email: string }[] | null;
}
export type CloudPatchAccessChange =
  | { kind: "visibility"; visibility: CloudPatchVisibility }
  | { kind: "add"; userId: string; role: CloudPatchCollaboratorRole }
  | { kind: "remove"; userId: string }
  | { kind: "delete" };
export const readCloudPatchAccess = (link: string, token: string) =>
  invoke<CloudPatchAccess>("read_cloud_patch_access", { link, token });
export const changeCloudPatchAccess = (link: string, token: string, change: CloudPatchAccessChange) =>
  invoke<void>("change_cloud_patch_access", { link, token, change });
export type MergePatchTarget = { branch: string; remote: string };
export const previewCloudPatch = (path: string, commit: string | null, mergeTarget?: MergePatchTarget) =>
  invoke<{ text: string; fingerprint: string }>("preview_cloud_patch", { path, commit, ...(mergeTarget && { mergeTarget }) });
export const publishCloudPatch = ({ title, description, visibility, ...args }: {
  path: string; commit: string | null; fingerprint: string; mergeTarget?: MergePatchTarget;
  title: string; description: string; visibility: CloudPatchVisibility; token: string;
}) => invoke<string>("publish_cloud_patch", { ...args, publication: { title, description, visibility } });
export const applyCloudPatch = (path: string, branch: string, patch: number[], message: string | null, base: string) =>
  invoke<"applied" | "conflicted">("apply_cloud_patch", { path, branch, patch, message, base });
export const writePatchFile = (path: string, patch: number[]) =>
  invoke<void>("write_patch_file", { path, patch });

export const commitDiff = (path: string, sha: string, file: string) =>
  invoke<string>("commit_diff", { path, sha, file });

export const wipDiff = (path: string, file: string) =>
  invoke<string>("wip_diff", { path, file });

export const diffSides = (path: string, sha: string, file: string, oldPath?: string) =>
  invoke<DiffSides>("diff_sides", { path, sha, file, oldPath });

export const fileHunks = (path: string, file: string, staged: boolean) =>
  invoke<Hunk[]>("file_hunks", { path, file, staged });
export const discardAll = (path: string) => invoke<void>("discard_all", { path });
export const discardStaged = (path: string, files: string[]) =>
  invoke<void>("discard_staged", { path, files });
export const hasStagedDiscard = (path: string) => invoke<boolean>("has_staged_discard", { path });
export const undoStagedDiscard = (path: string) => invoke<void>("undo_staged_discard", { path });
export const discardHunk = (path: string, file: string, patch: string, lines?: number[]) =>
  invoke<void>("discard_hunk", { path, file, patch, lines });
export const applyHunk = (path: string, patch: string, reverse: boolean) =>
  invoke<void>("apply_hunk", { path, patch, reverse });

export const stage = (path: string, files: string[]) => invoke<void>("stage", { path, files });
export const unstage = (path: string, files: string[]) => invoke<void>("unstage", { path, files });
export const ignoreAndUntrack = (path: string, files: string[]) =>
  invoke<void>("ignore_and_untrack", { path, files });
export const stageAll = (path: string) => invoke<void>("stage_all", { path });
export const unstageAll = (path: string) => invoke<void>("unstage_all", { path });
export const commit = (path: string, message: string, amend: boolean) =>
  invoke<void>("commit", { path, message, amend });

export const listBranches = (path: string) => invoke<string[]>("list_branches", { path });
export const branchList = (path: string) => invoke<BranchList>("branch_list", { path });
export interface CheckoutSubmoduleChange {
  path: string;
  current: string;
  indexed: string;
  target: string | null;
  preserveName?: string | null;
}

export const checkout = (path: string, refname: string, confirmed?: CheckoutSubmoduleChange[], remoteBranch?: string, stageSubmodules?: boolean) =>
  invoke<CheckoutSubmoduleChange[]>("checkout", {
    path, refname, confirmed, ...(remoteBranch ? { remoteBranch } : {}), ...(stageSubmodules ? { stageSubmodules } : {}),
  });
export const createBranch = (path: string, name: string, checkout: boolean) =>
  invoke<void>("create_branch", { path, name, checkout });
export const fetch = (path: string, remote?: string) => invoke<void>("fetch", { path, remote });
export const pull = (path: string, confirmed?: AutostashSubmodule[]) =>
  invoke<AutostashSubmodule[]>("pull", { path, ...(confirmed ? { confirmed } : {}) });
export const push = (path: string) => invoke<void>("push", { path });

export interface AutostashSubmodule { path: string; current: string; indexed: string }
export const merge = (path: string, refname: string, fastForward?: boolean, confirmed?: AutostashSubmodule[]) =>
  invoke<AutostashSubmodule[]>("merge", { path, refname, ...(fastForward ? { fastForward } : {}),
    ...(confirmed ? { confirmed } : {}) });
export type RemoteMergeRelation = "contained" | "fastForward" | "diverged";
export interface MergePreview { conflicts: boolean; files: string[] }
export const previewRemoteMerge = (path: string, remote: string, into: string, automatic?: true) =>
  invoke<MergePreview>("preview_remote_merge", automatic ? { path, remote, into, automatic } : { path, remote, into });
export const remoteMergeRelation = (path: string, remote: string, into?: string) =>
  invoke<RemoteMergeRelation>("remote_merge_relation", { path, remote, into });
export interface TeamMergeConflict {
  remote: string;
  authors: string[];
  files: string[];
}
export const previewTeamMergeConflicts = (path: string, target: string, into: string, team: string[], branches: string[]) =>
  invoke<TeamMergeConflict[]>("preview_team_merge_conflicts", { path, target, into, team, branches });
export interface CloudTeamConflict { userId: string; branch: string; files: string[] }
export const cloudTeamConflicts = (path: string, target: string, branch: string, organization: string, token: string) =>
  invoke<CloudTeamConflict[]>("cloud_team_conflicts", { path, target, branch, organization, token });
export const inviteConflictAuthor = (organization: string, email: string, token: string) =>
  invoke<void>("invite_conflict_author", { organization, email, token });
export const withdrawTeamActivity = (path: string, organization: string, token: string) =>
  invoke<void>("withdraw_team_activity", { path, organization, token });
export const syncTeamActivity = (path: string, target: string, branch: string, organization: string, previous: string | null) =>
  invoke<string>("sync_team_activity", { path, target, branch, organization, previous });
export const publishTeamActivity = (path: string, target: string, branch: string, organization: string, token: string) =>
  invoke<void>("publish_team_activity", { path, target, branch, organization, token });
export const gitKrakenOrganizations = (token: string) =>
  invoke<{ id: string; name: string }[]>("gitkraken_organizations", { token });
export const gitKrakenOrganizationMembers = (org: string, token: string) =>
  invoke<{ id: string; name: string; email: string }[]>("gitkraken_organization_members", { org, token });
export const createBranchAt = (path: string, name: string, at: string, checkout: boolean) =>
  invoke<void>("create_branch_at", { path, name, at, checkout });
export const branchDelete = (path: string, name: string, force: boolean) =>
  invoke<void>("branch_delete", { path, name, force });
export const branchDeleteRemote = (path: string, remote: string, branch: string, localOnly: boolean) =>
  invoke<void>("branch_delete_remote", { path, remote, branch, localOnly });
export const tagList = (path: string) => invoke<string[]>("tag_list", { path });
export const branchRename = (path: string, oldName: string, newName: string) =>
  invoke<void>("branch_rename", { path, old: oldName, new: newName });
export const tagCreate = (path: string, name: string, at: string) =>
  invoke<void>("tag_create", { path, name, at });
export const tagDelete = (path: string, name: string) =>
  invoke<void>("tag_delete", { path, name });

export type FileStatus = Pick<RepoStatus, "staged" | "unstaged" | "untracked" | "conflicted">;
export const markConflictResolved = (path: string, file: string) =>
  invoke<FileStatus | null>("mark_conflict_resolved", { path, file });
export const resolveConflict = (path: string, file: string, ours: boolean) =>
  invoke<FileStatus | null>("resolve_conflict", { path, file, ours });
export const launchDifftool = (path: string, file: string, staged = false) =>
  invoke<void>("launch_difftool", { path, file, staged });
export const launchMergetool = (path: string, file: string) =>
  invoke<void>("launch_mergetool", { path, file });
export const conflictContent = (path: string, file: string) =>
  invoke<string>("conflict_content", { path, file });
export const writeResolution = (path: string, file: string, content: string, expected?: string) =>
  invoke<FileStatus | null>("write_resolution", { path, file, content, expected });
export const mergeContinue = (path: string) => invoke<void>("merge_continue", { path });
export const mergeAbort = (path: string) => invoke<void>("merge_abort", { path });
export const remoteList = (path: string) => invoke<Remote[]>("remote_list", { path });
export const remoteAdd = (path: string, name: string, url: string) =>
  invoke<void>("remote_add", { path, name, url });
export const remoteRemove = (path: string, name: string) =>
  invoke<void>("remote_remove", { path, name });
export const remoteRename = (path: string, oldName: string, newName: string) =>
  invoke<void>("remote_rename", { path, old: oldName, new: newName });
export const remoteSetUrl = (path: string, name: string, url: string, expected?: string, push?: boolean) =>
  invoke<void>("remote_set_url", { path, name, url, expected, ...(push ? { push } : {}) });

export const cherryPick = (path: string, sha: string, noCommit?: boolean) =>
  invoke<void>("cherry_pick", { path, sha, ...(noCommit ? { noCommit } : {}) });
export const revert = (path: string, sha: string, noCommit?: boolean) =>
  invoke<void>("revert", { path, sha, ...(noCommit ? { noCommit } : {}) });
export const reset = (path: string, target: string, mode: string) =>
  invoke<void>("reset", { path, target, mode });
export const sequencerContinue = (path: string, kind: string, stageSubmodules?: string[]) =>
  invoke<void>("sequencer_continue", { path, kind, ...(stageSubmodules ? { stageSubmodules } : {}) });
export const sequencerAbort = (path: string, kind: string) =>
  invoke<void>("sequencer_abort", { path, kind });
export const rebase = (path: string, onto: string, confirmed?: AutostashSubmodule[]) =>
  invoke<AutostashSubmodule[]>("rebase", { path, onto, ...(confirmed ? { confirmed } : {}) });
export const rebaseContinue = (path: string) => invoke<void>("rebase_continue", { path });
export const rebaseAbort = (path: string) => invoke<void>("rebase_abort", { path });
export interface StackBranchUpdate {
  branch: string;
  before: string;
  after: string;
  remoteHead?: string | null;
}

export interface StackReceipt {
  updates: StackBranchUpdate[];
  published: boolean;
}

export const rebaseStack = (path: string, base: string, branches: string[], parents: string[], pulls: number[], remoteHeads: (string | null)[]) =>
  invoke<boolean>("rebase_stack", { path, base, branches, parents, pulls, remoteHeads });
export const stackReceipt = (path: string, pull: number) =>
  invoke<StackReceipt | null>("stack_receipt", { path, pull });
export const pushStack = (path: string, pull: number) =>
  invoke<void>("push_stack", { path, pull });
export const undoStackRebase = (path: string, pull: number) =>
  invoke<void>("undo_stack_rebase", { path, pull });
export const rebaseTodoCommits = (path: string, base: string) =>
  invoke<RebaseCommit[]>("rebase_todo_commits", { path, base });
export const rebaseInteractive = (path: string, base: string, todo: string) =>
  invoke<void>("rebase_interactive", { path, base, todo });

export const getSetting = (key: string) => invoke<string | null>("get_setting", { key });
export const setSetting = (key: string, value: string) =>
  invoke<void>("set_setting", { key, value });

export const detectAgents = () => invoke<AgentInfo[]>("detect_agents");

export type AgentBranchValidation = "available" | "invalid" | "exists" | "occupied";
export const validateAgentBranch = (path: string, branch: string) =>
  invoke<AgentBranchValidation>("validate_agent_branch", { path, branch });
export const agentSessionInWorktree = (path: string, worktreePath: string, agentId: string) =>
  invoke<AgentSession>("agent_session_in_worktree", { path, worktreePath, agentId });
export const newAgentSession = (path: string, agentId: string, branch: string, base?: string, prompt?: string) =>
  invoke<AgentSession>("new_agent_session", { path, agentId, branch, base, ...(prompt ? { prompt } : {}) });
export const agentSessions = () => invoke<AgentSession[]>("agent_sessions");
export const agentWrite = (id: string, data: string) => invoke<void>("agent_write", { id, data });

export interface AgentPermissionRequest {
  sessionId: string;
  id: string;
  toolName: string;
  toolInput: unknown;
  fingerprint: string | null;
}

export type AgentPermissionDecision = "allow" | "deny" | "dismiss";

export const agentPendingPermissions = () =>
  invoke<AgentPermissionRequest[]>("agent_pending_permissions");
export const agentRespondPermission = (sessionId: string, requestId: string, fingerprint: string, decision: AgentPermissionDecision) =>
  invoke<void>("agent_respond_permission", { sessionId, requestId, fingerprint, decision });
export const agentResize = (id: string, rows: number, cols: number) =>
  invoke<void>("agent_resize", { id, rows, cols });
export const agentKill = (id: string) => invoke<void>("agent_kill", { id });
type TerminalBuffer = { sequence: number; data: number[]; exited: boolean };
export const agentBuffer = (id: string) => invoke<TerminalBuffer>("agent_buffer", { id });

export const terminalOpen = (cwd: string, title: string) =>
  invoke<TermSession>("terminal_open", { cwd, title });
export const terminalList = () => invoke<TermSession[]>("terminal_list");
export const terminalWrite = (id: string, data: string) =>
  invoke<void>("terminal_write", { id, data });
export const terminalResize = (id: string, rows: number, cols: number) =>
  invoke<void>("terminal_resize", { id, rows, cols });
export const terminalKill = (id: string) => invoke<void>("terminal_kill", { id });
export const terminalBuffer = (id: string) => invoke<TerminalBuffer>("terminal_buffer", { id });

export const submoduleList = (path: string) => invoke<Submodule[]>("submodule_list", { path });
export const submoduleUpdate = (path: string, sub: string | null, init: boolean) =>
  invoke<void>("submodule_update", { path, sub, init });
export const submoduleSync = (path: string) => invoke<void>("submodule_sync", { path });

export const lfsStatus = (path: string) => invoke<LfsStatus>("lfs_status", { path });
export const lfsPull = (path: string) => invoke<void>("lfs_pull", { path });
export const lfsTrack = (path: string, pattern: string) =>
  invoke<void>("lfs_track", { path, pattern });
export const lfsLock = (path: string, file: string) => invoke<void>("lfs_lock", { path, file });
export const lfsUnlock = (path: string, file: string) =>
  invoke<void>("lfs_unlock", { path, file });

export const signingConfig = (path: string) =>
  invoke<SigningConfig>("signing_config", { path });
export const setSigning = (path: string, sign: boolean, format: string, key: string) =>
  invoke<void>("set_signing", { path, sign, format, key });

export const gitflowStatus = (path: string) =>
  invoke<GitflowConfig>("gitflow_status", { path });
export const gitflowInit = (path: string) => invoke<void>("gitflow_init", { path });
export const gitflowStart = (path: string, kind: string, name: string) =>
  invoke<void>("gitflow_start", { path, kind, name });
export const gitflowSetUpdateSubmodules = (path: string, enabled: boolean) =>
  invoke<void>("gitflow_set_update_submodules", { path, enabled });
export const gitflowFinish = (path: string, kind: string, name: string, rebase = false) =>
  invoke<void>("gitflow_finish", { path, kind, name, rebase });

export type JiraDeployment = "cloud" | "dataCenter";
export interface JiraConnection { site: string; email: string; deployment: JiraDeployment }
export interface JiraProject { id: string; key: string; name: string }
export interface JiraIssue { key: string; summary: string; description?: string; status: string; url: string }
export interface JiraIssuePage { issues: JiraIssue[]; nextPageToken: string | null }

export const jiraConnection = () => invoke<JiraConnection | null>("jira_connection");
export const jiraConnect = (site: string, email: string, token: string, deployment: JiraDeployment) =>
  invoke<JiraConnection>("jira_connect", { site, email, token, deployment });
export const jiraDisconnect = () => invoke<void>("jira_disconnect");
export const jiraProjects = () => invoke<JiraProject[]>("jira_projects");
export const jiraIssues = (project: string, nextPageToken?: string) =>
  invoke<JiraIssuePage>("jira_issues", { project, nextPageToken });

export const forgeDetect = (path: string) => invoke<ForgeInfo>("forge_detect", { path });
export const bitbucketPersonalConnected = () => invoke<boolean>("bitbucket_personal_connected");
export const bitbucketPersonalConnect = (token: string) => invoke<void>("bitbucket_personal_connect", { token });
export const bitbucketPersonalDisconnect = () => invoke<void>("bitbucket_personal_disconnect");
export const bitbucketMyPulls = () => invoke<{ pulls: ForgePull[]; errors: string[] }>("bitbucket_my_pulls");
export const forgeSetToken = (path: string, provider: string, host: string, token: string) =>
  invoke<void>("forge_set_token", { path, provider, host, token });

export const forgeGitLabOAuthConnect = (path: string, clientId: string) =>
  invoke<void>("forge_gitlab_oauth_connect", { path, clientId });
export interface DevicePrompt { id: string; userCode: string }
export const forgeGitHubDeviceBegin = (path: string, clientId: string) =>
  invoke<DevicePrompt>("forge_github_device_begin", { path, clientId });
export const forgeGitHubDevicePoll = (id: string) => invoke<boolean>("forge_github_device_poll", { id });
export const forgeGitHubDeviceCancel = (id: string) => invoke<void>("forge_github_device_cancel", { id });
export const azureDevOpsConnected = () => invoke<boolean>("azure_devops_connected");
export const azureDevOpsBegin = (clientId: string) =>
  invoke<DevicePrompt>("azure_devops_begin", { clientId });
export const azureDevOpsPoll = (id: string) => invoke<boolean>("azure_devops_poll", { id });
export const azureDevOpsCancel = (id: string) => invoke<void>("azure_devops_cancel", { id });
export const azureDevOpsDisconnect = () => invoke<void>("azure_devops_disconnect");
export const azureDevOpsOrganizations = () => invoke<string[]>("azure_devops_organizations");
export interface AzureDevOpsRepository { id: string; name: string; remoteUrl: string }
export const azureDevOpsRepositories = (organization: string) =>
  invoke<AzureDevOpsRepository[]>("azure_devops_repositories", { organization });

export type AzurePullStatus = "active" | "completed" | "abandoned" | "all";
export interface AzurePullRequest {
  pullRequestId: number;
  title: string;
  status: string;
  isDraft: boolean;
  sourceRefName: string;
  targetRefName: string;
  createdBy: { displayName: string };
}
export interface AzureFileChange {
  changeType: string;
  originalPath: string | null;
  item: { path: string };
}
export interface AzurePullDetails {
  description: string;
  webUrl: string;
  iteration: number;
  files: AzureFileChange[];
}
export const azureDevOpsPullRequests = (organization: string, repository: string, status: AzurePullStatus, skip: number) =>
  invoke<{ pulls: AzurePullRequest[]; nextSkip: number | null }>("azure_devops_pull_requests", { organization, repository, status, skip });
export const azureDevOpsPullDetails = (organization: string, repository: string, number: number) =>
  invoke<AzurePullDetails>("azure_devops_pull_details", { organization, repository, number });

export interface AzureFileDiff { text: string; binary: boolean }
export const azureDevOpsFileDiff = (
  organization: string, repository: string, number: number, iteration: number, change: AzureFileChange,
) => invoke<AzureFileDiff>("azure_devops_file_diff", { organization, repository, number, iteration, change });

export const forgeClearToken = (path: string, host: string) =>
  invoke<void>("forge_clear_token", { path, host });
export interface PullDraft { title: string; body: string }
export type CloudAiProvider = "openai" | "azure" | "anthropic" | "gemini";
export const aiAzureResource = () => invoke<{ endpoint: string; deployment: string } | null>("ai_azure_resource");
export const aiSaveAzureResource = (endpoint: string, deployment: string, key: string) =>
  invoke<void>("ai_save_azure_resource", { endpoint, deployment, key });
export const aiCloudModels = (provider: CloudAiProvider) => invoke<string[]>("ai_cloud_models", { provider });
export const aiKeyConfigured = (provider: CloudAiProvider) => invoke<boolean>("ai_key_configured", { provider });
export const aiKeyManaged = (provider: CloudAiProvider) => invoke<boolean>("ai_key_managed", { provider });
export const aiSaveKey = (provider: CloudAiProvider, key: string) => invoke<void>("ai_save_key", { provider, key });
export const aiClearKey = (provider: CloudAiProvider) => invoke<void>("ai_clear_key", { provider });
export const aiModels = () => invoke<string[]>("ai_models");
export interface CommitPlan {
  history: string[] | null;
  indexTree: string;
  head: string | null;
  branchRef: string | null;
  changes: { id: number; status: string; paths: string[] }[];
  groups: { message: string; changeIds: number[] }[];
}
export type CommitPlanProgress =
  | { stage: "collecting" | "validating" | "retrying" }
  | { stage: "generating"; files: number; hunks: number; commits: number };

export const aiCommitPlan = (path: string, model: string, onProgress: (stage: CommitPlanProgress) => void) =>
  invoke<CommitPlan>("ai_commit_plan", { path, model, progress: new Channel(onProgress) });
export const aiHistoryPlan = (path: string, model: string, commits: string[], onProgress: (stage: CommitPlanProgress) => void) =>
  invoke<CommitPlan>("ai_history_plan", { path, model, commits, progress: new Channel(onProgress) });
export const applyCommitPlan = (path: string, { history, indexTree, head, branchRef, groups }: CommitPlan) =>
  invoke<string[]>("apply_commit_plan", { path, approval: { history, indexTree, head, branchRef, groups } });
export const aiCommitDraft = (path: string, model: string) =>
  invoke<string>("ai_commit_draft", { path, model });
export interface ConflictBlock { ours: string[]; theirs: string[]; base: string[] | null }
export const aiConflictDraft = (block: ConflictBlock, model: string) =>
  invoke<string[]>("ai_conflict_draft", { block, model });

export const aiPullDraft = (path: string, source: string, target: string, model: string) =>
  invoke<PullDraft>("ai_pull_draft", { path, source, target, model });

export type PullMergeMethod = "merge" | "squash" | "rebase";
export interface PullMergeTarget { host: string; repository: string; base: string; baseSha: string; sha: string }
export interface PullMergeOptions { target: PullMergeTarget; methods: PullMergeMethod[] }
export const forgePullMergeOptions = (path: string, number: number) =>
  invoke<PullMergeOptions>("forge_pull_merge_options", { path, number });
export const forgeMergePull = (path: string, number: number, expected: PullMergeTarget, method: PullMergeMethod) =>
  invoke<void>("forge_merge_pull", { path, number, expected, method });

export interface GitHubSshKey { privatePath: string; publicKey: string; fingerprint: string }
export const githubGenerateSshKey = () => invoke<GitHubSshKey>("github_generate_ssh_key");
export const githubUploadSshKey = (title: string, publicKey: string) =>
  invoke<void>("github_upload_ssh_key", { title, publicKey });

export const forgePulls = (path: string) => invoke<ForgePull[]>("forge_pulls", { path });
export const githubFetchPullHead = (path: string, repository: string, number: number, sha: string) =>
  invoke<void>("github_fetch_pull_head", { path, repository, number, sha });
export const githubCheckoutPullHead = (
  path: string, repository: string, number: number, sha: string, branch: string,
  confirmed?: CheckoutSubmoduleChange[], stageSubmodules?: boolean,
) => invoke<CheckoutSubmoduleChange[]>("github_checkout_pull_head", {
  path, repository, number, sha, branch, confirmed, ...(stageSubmodules ? { stageSubmodules } : {}),
});

export const forgePullDiff = (path: string, number: number) =>
  invoke<{ text: string; pull: ForgePull }>("forge_pull_diff", { path, number });
export interface PullFieldOption {
  id: string;
  label: string;
}

export interface PullFields {
  reviewers: PullFieldOption[];
  reviewerTeams: PullFieldOption[];
  assignees: PullFieldOption[];
  labels: PullFieldOption[];
  milestone: PullFieldOption | null;
}

export type PullField = "reviewers" | "assignees" | "labels" | "milestone";

export const forgePullFields = (path: string, number: number) =>
  invoke<PullFields>("forge_pull_fields", { path, number });
export const forgePullFieldOptions = (path: string, field: PullField) =>
  invoke<PullFieldOption[]>("forge_pull_field_options", { path, field });
export const forgeChangePullField = (path: string, number: number, field: PullField, value: string, add: boolean) =>
  invoke<void>("forge_change_pull_field", { path, number, field, value, add });
export const forgeIssues = (path: string) => invoke<ForgeIssue[]>("forge_issues", { path });
export const forgeCreatePull = (
  path: string,
  title: string,
  body: string,
  source: string,
  target: string,
  expectedRepository?: PullRepository,
) => invoke<string>("forge_create_pull", {
  path, title, body, source, target, ...(expectedRepository && { expectedRepository }),
});
export const openExternal = (url: string) => invoke<void>("open_external", { url });
export const openIn = (kind: "editor" | "zed" | "terminal" | "finder", path: string) =>
  invoke<void>("open_in", { kind, path });
export type HostedCloneProvider = "github" | "gitlab";
export type CloneProvider = HostedCloneProvider | "bitbucket" | "azureDevOps";
export const hostedCloneRepositories = (provider: HostedCloneProvider) =>
  invoke<{ fullName: string; url: string }[] | null>(`${provider}_list_clone_repositories`);
export const cloneRepo = (url: string, dir: string, provider?: CloneProvider) =>
  invoke<RepoMeta>("clone_repo", { url, dir, provider });

export interface BitbucketCloneRepository { fullName: string; url: string }
export const bitbucketCloneRepositories = () =>
  invoke<{ repositories: BitbucketCloneRepository[]; errors: string[] }>("bitbucket_clone_repositories");
export const initRepo = (dir: string) => invoke<RepoMeta>("init_repo", { dir });

export const profilesList = () => invoke<Profile[]>("profiles_list");
export const profileSave = (profile: Profile) => invoke<Profile>("profile_save", { profile });
export const profileDelete = (id: number) => invoke<void>("profile_delete", { id });
export const profileApply = (path: string, profile: Profile, global: boolean) =>
  invoke<void>("profile_apply", { path, profile, global });
export const sshKeygen = (name: string, keyType: string, passphrase: string, comment: string) =>
  invoke<GeneratedKey>("ssh_keygen", { name, keyType, passphrase, comment });
export const gpgKeygen = (name: string, email: string, passphrase: string, algo: string) =>
  invoke<GeneratedKey>("gpg_keygen", { name, email, passphrase, algo });

// Connection credentials (enter passwords for SSH/HTTPS).
export const connectionInfo = (path: string) =>
  invoke<ConnectionInfo>("connection_info", { path });
export const credSetHttps = (host: string, username: string, password: string) =>
  invoke<void>("cred_set_https", { host, username, password });
export const credClearHttps = (host: string) => invoke<void>("cred_clear_https", { host });
export const credSetSsh = (keyPath: string, passphrase: string) =>
  invoke<void>("cred_set_ssh", { keyPath, passphrase });
export const credClearSsh = (keyPath: string) => invoke<void>("cred_clear_ssh", { keyPath });
export const repoIdentity = (path: string) => invoke<[string, string]>("repo_identity", { path });
type HeadDropResult =
  | { kind: "unavailable" }
  | { kind: "needsStash"; head: string; reference: string; target: string }
  | { kind: "done"; message: string };

export const headDrop = (path: string, action: "drop" | "undo" | "redo", expected?: string, expectedRef?: string, expectedTarget?: string) =>
  invoke<HeadDropResult>("head_drop", { path, action, expected, expectedRef, expectedTarget });

export const undo = (path: string) => invoke<string>("undo", { path });
export const redo = (path: string) => invoke<string>("redo", { path });
export const lastAction = (path: string) => invoke<string | null>("last_action", { path });
export const fileHistory = (path: string, file: string, rev: string, limit = 100) =>
  invoke<FileLog[]>("file_history", { path, file, rev, limit });
export const blame = (path: string, file: string, rev: string, oldPath?: string) =>
  invoke<BlameLine[]>("blame", { path, file, rev, ...(oldPath ? { oldPath } : {}) });

export const worktreeList = (path: string) => invoke<Worktree[]>("worktree_list", { path });
export const worktreeAdd = (path: string, name: string, create: boolean, base?: string) =>
  invoke<string>("worktree_add", { path, name, create, ...(base ? { base } : {}) });
export const worktreeRemove = (path: string, wtPath: string, force: boolean) =>
  invoke<void>("worktree_remove", { path, wtPath, force });

export const stashList = (path: string) => invoke<StashEntry[]>("stash_list", { path });
export const stashSave = (path: string, message: string | null, untracked: boolean) =>
  invoke<void>("stash_save", { path, message, untracked });
export const stashApply = (path: string, id: string) =>
  invoke<void>("stash_apply", { path, id });
export const stashPop = (path: string, id: string) => invoke<void>("stash_pop", { path, id });
export const stashDrop = (path: string, id: string) => invoke<void>("stash_drop", { path, id });

export const watchRepo = (path: string) => invoke<void>("watch_repo", { path });

export const unwatchRepo = (path: string) => invoke<void>("unwatch_repo", { path });
