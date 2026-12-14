import { agentStatusOptions, type AgentStatusOption } from "../lib/agentStatus";
import { rebasePlan } from "../features/forge/pullStack";
import { ask, message, open } from "@tauri-apps/plugin-dialog";
import { translate } from "../i18n/dict";
import { create } from "zustand";
import type {
  AgentInfo,
  AgentSession,
  ForgeInfo,
  ForgeIssue,
  ForgePull,
  PullRepository,
  GitflowConfig,
  BranchList,
  GraphRow,
  LfsStatus,
  Profile,
  Remote,
  RepoMeta,
  RepoStatus,
  SigningConfig,
  StashEntry,
  Submodule,
  Worktree,
} from "../types/git";
import * as api from "../ipc/commands";
import { effectiveBindings } from "../lib/keymap";
import { isLang, type Lang } from "../i18n/dict";
import {
  type Appearance,
  type IconTheme,
  type ThemeMode,
  type ThemeVar,
  DEFAULT_APPEARANCE,
  applyAppearance,
} from "../theme";

const APPEARANCE_SETTING = "appearance";
const PROFILE_MAP_SETTING = "profile.byRepo";
/** Commits fetched per graph page (initial cap + each scroll-driven load). */
const GRAPH_PAGE = 2000;

const KEYMAP_SETTING = "keymap.overrides";
const LANG_SETTING = "locale";
const DEFAULT_AGENT_SETTING = "agent.default";

interface ReposState {
  repos: RepoMeta[];
  selected: RepoMeta | null;
  status: RepoStatus | null;
  graph: GraphRow[];
  graphLoading: boolean;
  graphAtEnd: boolean;
  /** Opaque lane cursor from the last page, resumed by `loadMoreGraph`. */
  graphCursor: (string | null)[];
  /**
   * GitKraken-style graph filter: branch/ref names the graph is narrowed to
   * (solo/pin). Empty → show every branch (`--all`). Keeps a many-branch repo's
   * graph readable instead of a wall of parallel lanes.
   */
  pinnedRefs: string[];
  /**
   * Graph scope when no pins are set (issue #2):
   * - "compact" (default): walk only `graphDefaultRefs` — the current branch's
   *   context plus the most active branches — so a many-branch repo opens as a
   *   handful of lanes instead of a wall.
   * - "all": walk every ref (`--all`).
   * Explicit pins (`pinnedRefs`) always override the scope.
   */
  graphScope: "compact" | "all";
  /** Cached compact-scope ref set from the backend; frozen per page-1 load so
   * `loadMoreGraph` pages line up. */
  graphDefaultRefs: string[];
  selectedSha: string | null;
  branches: string[];
  branchTree: BranchList;
  tags: string[];
  remotes: Remote[];
  stashes: StashEntry[];
  worktrees: Worktree[];
  submodules: Submodule[];
  lfs: LfsStatus | null;
  signing: SigningConfig | null;
  gitflow: GitflowConfig | null;
  forge: ForgeInfo | null;
  pulls: ForgePull[];
  issues: ForgeIssue[];
  forgeLists: Record<ForgeList, ForgeListStatus>;
  showForge: boolean;
  agents: AgentInfo[];
  defaultAgent: string;
  agentStatusOptions: Partial<Record<AgentStatusOption, boolean>>;
  agentStatusPending: boolean;
  agentStatusError: string;
  loadAgentStatusOptions: () => Promise<void>;
  saveAgentStatusOption: (id: AgentStatusOption, enabled: boolean) => Promise<void>;
  sessions: AgentSession[];
  agentSessionView: { query: string; sort: "recent" | "branch"; filter: "all" | "active" | "exited" };
  setAgentSessionView: (change: Partial<ReposState["agentSessionView"]>) => void;
  openSessionId: string | null;
  busy: string | null;
  loading: boolean;
  error: string | null;
  watchFailure: string | null;
  retryWatch: () => Promise<void>;
  remoteFailure: { path: string; message: string; pushing?: boolean } | null;
  info: string | null;
  showTerminal: boolean;
  reposDrawerOpen: boolean;
  cloneOpen: boolean;
  prOpen: boolean;
  prTarget: string | null;
  remoteMergePreview: { path: string; remote: string; into: string; teamTarget?: string } | null;
  pullDiff: { path: string; number: number; title: string } | null;
  pullGraphSelection: { base: string; head: string } | null;
  blameView: { file: string; rev: string; oldPath?: string } | null;
  historyView: { file: string; rev: string; oldPath?: string } | null;
  profilesOpen: boolean;
  profiles: Profile[];
  /** repo path → profile id last applied there (auto-applied on open). */
  profileByRepo: Record<string, number>;
  paletteOpen: boolean;
  shortcutsOpen: boolean;
  settingsOpen: boolean;
  settingsSection: "externalTools" | undefined;
  /** id → chord overrides for the keymap (empty chord = unbound). */
  keymap: Record<string, string>;
  lang: Lang;
  appearance: Appearance;

  toggleTerminal: () => void;
  toggleReposDrawer: (open?: boolean) => void;
  setClone: (open: boolean) => void;
  setBlameView: (t: { file: string; rev: string; oldPath?: string } | null) => void;
  setHistoryView: (t: { file: string; rev: string; oldPath?: string } | null) => void;
  cloneRepo: (url: string, dir: string, provider?: api.CloneProvider) => Promise<void>;
  initRepo: (dir: string) => Promise<void>;
  setProfilesOpen: (open: boolean) => void;
  loadProfiles: () => Promise<void>;
  saveProfile: (p: Profile) => Promise<void>;
  deleteProfile: (id: number) => Promise<void>;
  applyProfile: (p: Profile, global?: boolean) => Promise<void>;
  dropHead: (sha: string) => Promise<void>;
  undo: (direction?: "undo" | "redo") => Promise<void>;
  setInfo: (msg: string | null) => void;
  dismissInfo: () => void;
  setPalette: (open: boolean) => void;
  setShortcuts: (open: boolean) => void;
  setSettings: (open: boolean, section?: "externalTools") => void;
  dismissError: () => void;
  loadKeymap: () => Promise<void>;
  setBinding: (id: string, binding: string) => Promise<void>;
  resetBinding: (id: string) => Promise<void>;
  resetAllBindings: () => Promise<void>;
  runShortcut: (id: string) => void;
  loadLang: () => Promise<void>;
  setLang: (lang: Lang) => Promise<void>;
  loadAppearance: () => Promise<void>;
  setThemeMode: (mode: ThemeMode) => void;
  setThemeVar: (v: ThemeVar, value: string) => void;
  resetTheme: () => void;
  setUiScale: (scale: number) => void;
  setIconTheme: (t: IconTheme) => void;
  setWorktreeTabs: (visible: boolean) => void;
  loadRepos: () => Promise<void>;
  openRepo: (path: string) => Promise<void>;
  select: (repo: RepoMeta) => Promise<void>;
  refreshStatus: () => Promise<void>;
  loadGraph: () => Promise<void>;
  loadMoreGraph: () => Promise<void>;
  /** Pin/unpin a branch in the graph filter (reloads the graph). */
  togglePin: (ref: string) => Promise<void>;
  /** Show only this branch in the graph (replace the filter with just it). */
  soloBranch: (ref: string) => Promise<void>;
  /** Clear the graph filter — show every branch again. */
  clearGraphFilter: () => Promise<void>;
  /** Switch the default graph scope between "compact" and "all" (reloads). */
  setGraphScope: (scope: "compact" | "all") => Promise<void>;
  selectNode: (sha: string) => void;
  stage: (files: string[]) => Promise<void>;
  unstage: (files: string[]) => Promise<void>;
  stageAll: () => Promise<void>;
  unstageAll: () => Promise<void>;
  commit: (message: string, amend: boolean) => Promise<void>;
  stageHunk: (patch: string) => Promise<void>;
  unstageHunk: (patch: string) => Promise<void>;
  loadBranches: () => Promise<void>;
  loadRemotes: () => Promise<void>;
  addRemote: (name: string, url: string) => Promise<void>;
  removeRemote: (name: string) => Promise<void>;
  renameRemote: (oldName: string, newName: string) => Promise<void>;
  setRemoteUrl: (name: string, url: string, expected?: string, push?: boolean) => Promise<void>;
  checkoutPull: (path: string, repository: string, number: number, sha: string, branch: string) => Promise<boolean>;
  checkout: (refname: string, remoteBranch?: string) => Promise<void>;
  createBranch: (name: string, checkout: boolean) => Promise<void>;
  applyPatch: (message?: string) => Promise<void>;
  fetch: (remote?: string) => Promise<void>;
  pull: () => Promise<void>;
  push: () => Promise<void>;
  merge: (refname: string, fastForward?: boolean) => Promise<void>;
  mergeBranches: (from: string, into: string) => Promise<void>;
  rebaseBranchOnto: (branch: string, onto: string) => Promise<void>;
  resetBranchTo: (branch: string, sha: string, mode: string) => Promise<void>;
  cherryPickOnto: (branch: string, sha: string) => Promise<void>;
  createBranchAt: (name: string, at: string, checkout: boolean) => Promise<boolean>;
  branchDelete: (name: string, force: boolean) => Promise<void>;
  deleteRemoteBranch: (remote: string, branch: string, localOnly: boolean) => Promise<void>;
  branchRename: (oldName: string, newName: string) => Promise<void>;
  loadTags: () => Promise<void>;
  tagCreate: (name: string, at: string) => Promise<void>;
  tagDelete: (name: string) => Promise<void>;
  loadAgents: () => Promise<void>;
  setDefaultAgent: (id: string) => Promise<void>;
  loadSessions: () => Promise<void>;
  startAgentInWorktree: (path: string, agentId: string) => Promise<boolean>;
  newSession: (agentId: string, branch: string, base?: string, prompt?: string) => Promise<boolean>;
  killSession: (id: string) => Promise<void>;
  openSession: (id: string | null) => void;
  setSessionStatus: (id: string, status: string) => void;
  loadWorktrees: () => Promise<void>;
  addWorktree: (name: string, create: boolean, base?: string) => Promise<void>;
  removeWorktree: (wtPath: string, force: boolean, deleteBranch?: string) => Promise<void>;
  loadSubmodules: () => Promise<void>;
  updateSubmodule: (sub: string | null, init: boolean) => Promise<void>;
  syncSubmodules: () => Promise<void>;
  loadLfs: () => Promise<void>;
  lfsPull: () => Promise<void>;
  lfsTrack: (pattern: string) => Promise<void>;
  lfsLock: (file: string, lock: boolean) => Promise<void>;
  loadSigning: () => Promise<void>;
  saveSigning: (sign: boolean, format: string, key: string) => Promise<void>;
  loadGitflow: () => Promise<void>;
  gitflowSetUpdateSubmodules: (enabled: boolean) => Promise<void>;
  gitflowInit: () => Promise<void>;
  gitflowStart: (kind: string, name: string) => Promise<void>;
  gitflowFinish: (kind: string, name: string, rebase?: boolean) => Promise<void>;
  toggleForge: (open?: boolean) => void;
  loadForge: () => Promise<void>;
  setForgeToken: (token: string, enterpriseHost?: string) => Promise<boolean>;
  clearForgeToken: () => Promise<void>;
  loadPulls: () => Promise<void>;
  loadIssues: () => Promise<void>;
  setPrOpen: (open: boolean, target?: string) => void;
  rebasePullStack: (path: string, number: number, reveal?: boolean) => Promise<boolean | null>;
  setRemoteMergePreview: (request: ReposState["remoteMergePreview"]) => void;
  viewPullDiff: (pull: Pick<ForgePull, "number" | "title"> | null) => void;
  createPull: (title: string, body: string, source: string, target: string, expectedRepository?: PullRepository) => Promise<void>;
  loadStashes: () => Promise<void>;
  stashSave: (message: string | null, untracked: boolean) => Promise<void>;
  stashApply: (id: string) => Promise<void>;
  stashPop: (id: string) => Promise<void>;
  stashDrop: (id: string) => Promise<void>;
  resolveConflict: (file: string, ours: boolean) => Promise<void>;
  markConflictResolved: (file: string) => Promise<void>;
  saveResolution: (file: string, content: string, expected?: string) => Promise<boolean>;
  openDifftool: (file: string, staged?: boolean) => Promise<void>;
  openMergetool: (file: string) => Promise<void>;
  mergeContinue: () => Promise<void>;
  mergeAbort: () => Promise<void>;
  cherryPick: (sha: string, noCommit?: boolean) => Promise<void>;
  revert: (sha: string, noCommit?: boolean) => Promise<void>;
  reset: (target: string, mode: string) => Promise<void>;
  sequencerContinue: (stageSubmodules?: string[]) => Promise<void>;
  sequencerAbort: () => Promise<void>;
  rebase: (onto: string) => Promise<void>;
  rebaseContinue: () => Promise<void>;
  rebaseAbort: () => Promise<void>;
  rebaseInteractive: (base: string, todo: string) => Promise<void>;
  remove: (id: number) => Promise<void>;
  closeRepo: () => Promise<void>;
  toggleFavorite: (repo: RepoMeta) => Promise<void>;
}

/** Merge an appearance patch, persist it, and apply it to the document. */
function saveAppearance(
  get: () => ReposState,
  set: (partial: Partial<ReposState>) => void,
  patch: Partial<Appearance>,
) {
  const next: Appearance = { ...get().appearance, ...patch };
  set({ appearance: next });
  applyAppearance(next);
  api.setSetting(APPEARANCE_SETTING, JSON.stringify(next)).catch(() => {});
}

async function performHeadDrop(path: string, action: "drop" | "undo" | "redo", sha?: string) {
  let result = await api.headDrop(path, action, sha);
  if (result.kind === "needsStash") {
    const lang = useRepos.getState().lang;
    const confirmed = await ask(translate(lang, "headDrop.stash"), {
      title: translate(lang, "headDrop.title"),
      kind: "warning",
    });
    if (!confirmed || useRepos.getState().selected?.path !== path) return;
    result = await api.headDrop(path, action, result.head, result.reference, result.target);
  }
  if (result.kind === "unavailable" && action !== "drop") return api[action](path);
  if (result.kind === "done") return result.message;
}

/** Cleared per-repo slice shared by select() and closeRepo(). */
type ForgeList = "pulls" | "issues";
type ForgeListStatus = { loading: boolean; loaded: boolean; error: string | null };
const idleForgeList: ForgeListStatus = { loading: false, loaded: false, error: null };
const emptyForgeLists = { pulls: idleForgeList, issues: idleForgeList };

const EMPTY_REPO_STATE = {
  watchFailure: null,
  remoteFailure: null,
  remoteMergePreview: null,
  blameView: null,
  historyView: null,
  graphLoading: false,
  status: null,
  graph: [],
  graphAtEnd: false,
  graphCursor: [],
  pinnedRefs: [] as string[],
  graphDefaultRefs: [] as string[],
  selectedSha: null,
  branches: [],
  branchTree: { local: [], remote: [] } as BranchList,
  tags: [],
  remotes: [],
  stashes: [],
  worktrees: [],
  submodules: [],
  lfs: null,
  signing: null,
  gitflow: null,
  forge: null,
  forgeLists: emptyForgeLists,
  pulls: [],
  issues: [],
  prOpen: false,
  prTarget: null,
  pullDiff: null,
  pullGraphSelection: null,
};

let repoSelection = 0;
let profileLoad: Promise<void> | null = null;
let openRepoRequest = 0;
let worktreeRequest = 0;
let graphRequest = 0;
let statusRequest = 0;
let sessionRequest = 0;
let forgeDetectionRequest = 0;
const forgeRequests = new Map<ForgeList, { selection: number; repo: RepoMeta; done: Promise<void> }>();

const changeLists = ["staged", "unstaged", "untracked", "conflicted"] as const;

/** Ignore repository reads that finish after the user switches worktrees. */
async function loadSelectedRepo(read: (path: string) => Promise<Partial<ReposState>>) {
  const { selected } = useRepos.getState();
  if (!selected) return;
  const selection = repoSelection;
  const isCurrent = () => selection === repoSelection && useRepos.getState().selected === selected;
  try {
    const result = await read(selected.path);
    if (isCurrent()) useRepos.setState(result);
  } catch (e) {
    if (isCurrent()) useRepos.setState({ error: String(e) });
  }
}

function loadForgeList(kind: ForgeList, read: (path: string) => Promise<Partial<ReposState>>): Promise<void> {
  const { selected } = useRepos.getState();
  if (!selected) return Promise.resolve();
  const pending = forgeRequests.get(kind);
  if (pending?.selection === repoSelection && pending.repo === selected) return pending.done;
  const request = { selection: repoSelection, repo: selected, done: Promise.resolve() };
  forgeRequests.set(kind, request);
  const isCurrent = () => request.selection === repoSelection &&
    useRepos.getState().selected === selected && forgeRequests.get(kind) === request;
  request.done = (async () => {
    useRepos.setState((state) => ({
      forgeLists: { ...state.forgeLists, [kind]: { ...state.forgeLists[kind], loading: true, error: null } },
    }));
    try {
      const result = await read(selected.path);
      if (isCurrent()) useRepos.setState((state) => ({
        ...result,
        forgeLists: { ...state.forgeLists, [kind]: { loading: false, loaded: true, error: null } },
      }));
    } catch (e) {
      if (isCurrent()) useRepos.setState((state) => ({
        forgeLists: { ...state.forgeLists, [kind]: { ...state.forgeLists[kind], loading: false, error: String(e) } },
      }));
    } finally {
      if (forgeRequests.get(kind) === request) forgeRequests.delete(kind);
    }
  })();
  return request.done;
}

async function updateResolvedFile(path: string, file: string, affected: api.FileStatus | null | undefined) {
  const state = useRepos.getState();
  if (state.selected?.path !== path) return;
  const previous = state.status;
  if (!previous || !affected) {
    await Promise.all([state.refreshStatus(), state.loadGraph()]);
    return;
  }

  // An older full refresh must not restore the conflict after this result.
  ++statusRequest;
  const status = { ...previous };
  for (const list of changeLists) {
    status[list] = previous[list].filter((entry) => entry.path !== file).concat(affected[list]);
  }
  useRepos.setState({ status });
  if (status.sequencer && status.conflicted.length > 0) await state.refreshStatus();
  const dirty = changeLists.some((list) => status[list].length > 0);
  if (state.graph.some((row) => row.wip) !== dirty) await state.loadGraph();
}

async function resolveFile(file: string, operation: (path: string) => Promise<api.FileStatus | null>) {
  const { selected, busy } = useRepos.getState();
  if (!selected || busy) return false;
  useRepos.setState({ busy: `Resolving ${file}…`, error: null });
  try {
    const affected = await operation(selected.path);
    await updateResolvedFile(selected.path, file, affected);
    return true;
  } catch (failure) {
    useRepos.setState({ error: String(failure) });
    if (useRepos.getState().selected?.path === selected.path) {
      await useRepos.getState().refreshStatus();
    }
    return false;
  } finally {
    useRepos.setState({ busy: null });
  }
}

async function checkoutWithSubmoduleConfirmation(
  path: string, run: (confirmed?: api.CheckoutSubmoduleChange[], stageSubmodules?: boolean) => Promise<api.CheckoutSubmoduleChange[]>,
) {
  const selection = repoSelection;
  const isCurrent = () => selection === repoSelection && useRepos.getState().selected?.path === path;
  let changes = await run();
  while (changes?.length && isCurrent()) {
    const { lang } = useRepos.getState();
    const paths = changes.map(({ path, current, target }) =>
      `${path}: ${current.slice(0, 7)} → ${target?.slice(0, 7) ?? "—"}`
    ).join("\n");
    const warning = `${translate(lang, "submodule.checkoutWarning")}\n\n${paths}`;
    const options = {
      title: translate(lang, "submodule.checkoutTitle"),
      kind: "warning" as const,
    };
    let stageSubmodules = false;
    let proceed;
    if (changes.every(({ preserveName }) => !!preserveName)) {
      const stage = translate(lang, "op.stageContinue");
      const continueLabel = translate(lang, "submodule.checkoutContinue");
      const choice = await message(warning, {
        ...options,
        buttons: { yes: stage, no: continueLabel, cancel: translate(lang, "common.cancel") },
      });
      stageSubmodules = choice === stage;
      proceed = stageSubmodules || choice === continueLabel;
    } else {
      proceed = await ask(warning, options);
    }
    if (!proceed || !isCurrent()) return false;
    changes = await run(changes, stageSubmodules);
  }
  return !changes?.length;
}

async function confirmAutostash(
  path: string, run: (confirmed?: api.AutostashSubmodule[]) => Promise<api.AutostashSubmodule[]>,
) {
  const selection = repoSelection;
  const isCurrent = () => selection === repoSelection && useRepos.getState().selected?.path === path;
  let changes = await run();
  while (changes?.length && isCurrent()) {
    const { lang } = useRepos.getState();
    const paths = changes.map(({ path, current }) => `${path}: ${current.slice(0, 7)}`).join("\n");
    const accepted = await ask(`${translate(lang, "submodule.autostashWarning")}\n\n${paths}`, {
      title: translate(lang, "submodule.checkoutTitle"),
      kind: "warning",
    });
    if (!accepted || !isCurrent()) return;
    changes = await run(changes);
  }
}

export const useRepos = create<ReposState>((set, get) => ({
  repos: [],
  selected: null,
  status: null,
  graph: [],
  graphLoading: false,
  graphAtEnd: false,
  graphCursor: [],
  pinnedRefs: [],
  graphScope: "compact",
  graphDefaultRefs: [],
  selectedSha: null,
  branches: [],
  branchTree: { local: [], remote: [] },
  tags: [],
  remotes: [],
  stashes: [],
  worktrees: [],
  submodules: [],
  lfs: null,
  signing: null,
  gitflow: null,
  forge: null,
  pulls: [],
  issues: [],
  forgeLists: emptyForgeLists,
  showForge: false,
  agents: [],
  defaultAgent: "",
  agentStatusOptions: {},
  agentStatusPending: false,
  agentStatusError: "",
  loadAgentStatusOptions: async () => {
    const { agentStatusOptions: saved, agentStatusPending } = get();
    if (agentStatusPending || Object.keys(saved).length > 0) return;
    set({ agentStatusPending: true, agentStatusError: "" });
    try {
      const entries = await Promise.all(agentStatusOptions.map(async ({ id }) =>
        [id, (await api.getSetting(`agent.status.${id}`)) === "1"] as const,
      ));
      set({ agentStatusOptions: Object.fromEntries(entries) });
    } catch (error) {
      set({ agentStatusError: String(error) });
    } finally {
      set({ agentStatusPending: false });
    }
  },
  saveAgentStatusOption: async (id, enabled) => {
    if (get().agentStatusPending) return;
    set({ agentStatusPending: true, agentStatusError: "" });
    try {
      await api.setSetting(`agent.status.${id}`, enabled ? "1" : "0");
      set((state) => ({ agentStatusOptions: { ...state.agentStatusOptions, [id]: enabled } }));
    } catch (error) {
      set({ agentStatusError: String(error) });
    } finally {
      set({ agentStatusPending: false });
    }
  },
  sessions: [],
  agentSessionView: { query: "", sort: "recent", filter: "all" },
  setAgentSessionView: (change) => set((state) => ({
    agentSessionView: { ...state.agentSessionView, ...change },
  })),
  openSessionId: null,
  busy: null,
  loading: false,
  error: null,
  watchFailure: null,
  remoteFailure: null,
  info: null,
  showTerminal: false,
  reposDrawerOpen: true,
  cloneOpen: false,
  prOpen: false,
  prTarget: null,
  remoteMergePreview: null,
  setRemoteMergePreview: (request) => set({ remoteMergePreview: request }),
  pullDiff: null,
  pullGraphSelection: null,
  blameView: null,
  historyView: null,
  profilesOpen: false,
  profiles: [],
  profileByRepo: {},
  paletteOpen: false,
  shortcutsOpen: false,
  settingsOpen: false,
  settingsSection: undefined,
  keymap: {},
  lang: "en",
  appearance: DEFAULT_APPEARANCE,

  toggleTerminal: () => set((s) => ({ showTerminal: !s.showTerminal })),
  toggleReposDrawer: (open) => set((s) => ({ reposDrawerOpen: open ?? !s.reposDrawerOpen })),
  setClone: (open) => set({ cloneOpen: open }),
  setBlameView: (t) => set({ blameView: t }),
  setHistoryView: (t) => set({ historyView: t }),
  setInfo: (msg) => set({ info: msg }),
  dismissInfo: () => set({ info: null }),

  cloneRepo: async (url, dir, provider) => {
    set({ busy: "Cloning…", error: null });
    try {
      const repo = await api.cloneRepo(url, dir, provider);
      set({ cloneOpen: false });
      await get().loadRepos();
      await get().select(repo);
    } catch (e) {
      set({ error: String(e) });
    }
    set({ busy: null });
  },

  initRepo: async (dir) => {
    set({ busy: "Initializing…", error: null });
    try {
      const repo = await api.initRepo(dir);
      await get().loadRepos();
      await get().select(repo);
    } catch (e) {
      set({ error: String(e) });
    }
    set({ busy: null });
  },

  setProfilesOpen: (open) => set({ profilesOpen: open }),

  loadProfiles: () => {
    const loading = Promise.resolve().then(async () => {
      try {
        const profiles = (await api.profilesList()) ?? [];
        try {
          const raw = await api.getSetting(PROFILE_MAP_SETTING);
          const saved: unknown = raw ? JSON.parse(raw) : {};
          if (!saved || typeof saved !== "object" || Array.isArray(saved)) {
            throw new Error("Saved repository profile assignments are invalid");
          }
          const ids = new Set(profiles.map(({ id }) => id));
          const profileByRepo = Object.fromEntries(Object.entries(saved)
            .filter((entry): entry is [string, number] => typeof entry[1] === "number" && ids.has(entry[1])));
          if (profileLoad === loading) set({ profiles, profileByRepo });
        } catch (e) {
          if (profileLoad === loading) set({ profiles, profileByRepo: {}, error: String(e) });
        }
      } catch (e) {
        if (profileLoad === loading) set({ error: String(e) });
      }
    }).finally(() => {
      if (profileLoad === loading) profileLoad = null;
    });
    profileLoad = loading;
    return loading;
  },

  saveProfile: async (p) => {
    set({ error: null });
    try {
      await api.profileSave(p);
      await get().loadProfiles();
    } catch (e) {
      set({ error: String(e) });
    }
  },

  deleteProfile: async (id) => {
    set({ error: null });
    try {
      await api.profileDelete(id);
      await get().loadProfiles();
    } catch (e) {
      set({ error: String(e) });
    }
  },

  applyProfile: async (p, global = false) => {
    const sel = get().selected;
    // Global apply doesn't need an open repo; local does.
    if (!global && !sel) return;
    set({ busy: `Applying profile ${p.name}…`, error: null });
    try {
      await api.profileApply(sel?.path ?? "", p, global);
      set({
        info: global
          ? `Profile "${p.name}" set as global git identity.`
          : `Profile "${p.name}" applied to ${sel?.alias ?? sel?.name}.`,
      });
      // Remember the choice per repo so it's re-applied automatically on open.
      if (!global && sel) {
        const map = { ...get().profileByRepo, [sel.path]: p.id };
        set({ profileByRepo: map });
        api.setSetting(PROFILE_MAP_SETTING, JSON.stringify(map)).catch(() => {});
      }
    } catch (e) {
      set({ error: String(e) });
    }
    if (!global) await get().loadSigning();
    set({ busy: null });
  },

  dropHead: async (sha) => {
    const { selected, busy, lang } = get();
    if (!selected || busy) return;
    if (!await ask(translate(lang, "headDrop.confirm"), {
      title: translate(lang, "headDrop.title"), kind: "warning",
    }) || get().selected !== selected || get().busy) return;

    set({ busy: translate(lang, "headDrop.title"), error: null });
    try {
      const info = await performHeadDrop(selected.path, "drop", sha);
      if (info) set({ info });
    } catch (e) {
      set({ error: String(e) });
    } finally {
      if (get().selected === selected) {
        await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches(), get().loadStashes()]);
      }
      set({ busy: null });
    }
  },

  undo: async (direction = "undo") => {
    const sel = get().selected;
    if (!sel || get().busy) return;
    set({ busy: direction === "undo" ? "Undoing…" : "Redoing…", error: null });
    try {
      const info = await performHeadDrop(sel.path, direction);
      if (info) set({ info });
    } catch (e) {
      set({ error: String(e) });
    } finally {
      if (get().selected === sel) {
        await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches(), get().loadGitflow(), get().loadStashes()]);
      }
      set({ busy: null });
    }
  },

  setPalette: (open) => set({ paletteOpen: open }),
  setShortcuts: (open) => set({ shortcutsOpen: open }),
  setSettings: (open, section) => set({ settingsOpen: open, settingsSection: open ? section : undefined }),
  dismissError: () => set({ error: null, remoteFailure: null }),

  loadKeymap: async () => {
    try {
      const raw = await api.getSetting(KEYMAP_SETTING);
      if (raw) set({ keymap: JSON.parse(raw) });
    } catch {
      /* corrupt/absent setting — keep defaults */
    }
  },

  setBinding: async (id, binding) => {
    // Reassign: clear the chord from any other action that currently holds it.
    const next: Record<string, string> = { ...get().keymap };
    if (binding) {
      const eff = effectiveBindings(next);
      for (const [otherId, b] of Object.entries(eff)) {
        if (otherId !== id && b === binding) next[otherId] = "";
      }
    }
    next[id] = binding;
    set({ keymap: next });
    await api.setSetting(KEYMAP_SETTING, JSON.stringify(next)).catch(() => {});
  },

  resetBinding: async (id) => {
    const next = { ...get().keymap };
    delete next[id];
    set({ keymap: next });
    await api.setSetting(KEYMAP_SETTING, JSON.stringify(next)).catch(() => {});
  },

  resetAllBindings: async () => {
    set({ keymap: {} });
    await api.setSetting(KEYMAP_SETTING, JSON.stringify({})).catch(() => {});
  },

  loadLang: async () => {
    try {
      const saved = await api.getSetting(LANG_SETTING);
      if (saved && isLang(saved)) {
        set({ lang: saved });
        return;
      }
    } catch {
      /* fall through to OS detection */
    }
    // First run: follow the OS language if we support it (e.g. "de-DE" → "de").
    if (typeof navigator !== "undefined") {
      const pref = navigator.language.slice(0, 2).toLowerCase();
      if (isLang(pref)) set({ lang: pref });
    }
  },

  setLang: async (lang) => {
    set({ lang });
    await api.setSetting(LANG_SETTING, lang).catch(() => {});
  },

  loadAppearance: async () => {
    let a = DEFAULT_APPEARANCE;
    try {
      const raw = await api.getSetting(APPEARANCE_SETTING);
      if (raw) a = { ...DEFAULT_APPEARANCE, ...JSON.parse(raw) };
    } catch {
      /* corrupt/absent — use defaults */
    }
    set({ appearance: a });
    applyAppearance(a);
  },

  setThemeMode: (mode) => saveAppearance(get, set, { mode }),
  setThemeVar: (v, value) =>
    saveAppearance(get, set, { custom: { ...get().appearance.custom, [v]: value } }),
  resetTheme: () => saveAppearance(get, set, { custom: {} }),
  setUiScale: (scale) => saveAppearance(get, set, { scale }),
  setIconTheme: (iconTheme) => saveAppearance(get, set, { iconTheme }),
  setWorktreeTabs: (worktreeTabs) => saveAppearance(get, set, { worktreeTabs }),

  runShortcut: (id) => {
    const s = get();
    switch (id) {
      case "palette":
        return s.setPalette(!s.paletteOpen);
      case "shortcuts":
        return s.setShortcuts(!s.shortcutsOpen);
      case "toggleTerminal":
        return s.toggleTerminal();
      case "refresh":
        s.refreshStatus();
        s.loadGraph();
        return;
      case "fetch":
        return void s.fetch();
      case "pull":
        return void s.pull();
      case "push":
        return void s.push();
      case "stageAll":
        return void s.stageAll();
      case "stash":
        return void s.stashSave(null, false);
    }
  },

  loadRepos: async () => {
    try {
      set({ repos: await api.listRepos() });
    } catch (e) {
      set({ error: String(e) });
    }
  },

  openRepo: async (path) => {
    const request = ++openRepoRequest;
    const selection = repoSelection;
    const canOpen = () => request === openRepoRequest && selection === repoSelection;
    set({ loading: true, error: null });
    try {
      let repo = await api.openRepo(path);
      if (!canOpen()) return;
      while ("trustPath" in repo) {
        const lang = get().lang;
        const confirmed = await ask(
          `${translate(lang, "repo.trustMessage")}\n\n${repo.trustPath}`,
          { title: translate(lang, "repo.trustTitle"), kind: "warning" },
        );
        if (!confirmed || !canOpen()) return;
        repo = await api.openRepo(path, repo.trustPath);
        if (!canOpen()) return;
      }
      await Promise.all([get().select(repo), get().loadRepos()]);
    } catch (e) {
      if (canOpen()) set({ error: String(e) });
    } finally {
      if (request === openRepoRequest) set({ loading: false });
    }
  },

  select: async (repo) => {
    const { selected: prev, worktrees } = get();
    const selection = ++repoSelection;
    const retainedWorktrees = worktrees.some(({ path }) => path === repo.path) ? worktrees : [];
    set({ selected: repo, ...EMPTY_REPO_STATE, worktrees: retainedWorktrees });
    if (prev && prev.path !== repo.path) {
      await api.unwatchRepo(prev.path).catch(() => {});
    }
    if (repoSelection !== selection) return;
    await api.watchRepo(repo.path).catch((failure: unknown) => {
      if (repoSelection === selection) set({ error: String(failure), watchFailure: String(failure) });
    });
    if (repoSelection !== selection) return;
    void get().loadForge();
    await Promise.all([
      get().refreshStatus(),
      get().loadGraph(),
      get().loadBranches(),
      get().loadTags(),
      get().loadStashes(),
      get().loadWorktrees(),
      get().loadRemotes(),
      get().loadSubmodules(),
      get().loadLfs(),
      get().loadGitflow(),
    ]);
    // Re-apply this repo's remembered identity profile (silent, local config).
    while (profileLoad) await profileLoad;
    if (repoSelection !== selection) return;
    const pid = get().profileByRepo[repo.path];
    if (pid) {
      const prof = get().profiles.find((p) => p.id === pid);
      if (prof) await api.profileApply(repo.path, prof, false).catch(() => {});
    }
    if (repoSelection !== selection) return;
    await get().loadSigning();
  },

  retryWatch: async () => {
    const { selected, busy } = get();
    if (!selected || busy) return;
    set({ busy: translate(get().lang, "watch.restart") });
    try {
      await api.watchRepo(selected.path);
      if (get().selected !== selected) return;
      if (get().error === get().watchFailure) set({ error: null });
      set({ watchFailure: null });
      await Promise.all([get().refreshStatus(), get().loadGraph()]);
    } catch (failure) {
      if (get().selected === selected) set({ error: String(failure), watchFailure: String(failure) });
    } finally {
      set({ busy: null });
    }
  },

  refreshStatus: async () => {
    const sel = get().selected;
    if (!sel) return;
    const request = ++statusRequest;
    const selection = repoSelection;
    const isCurrent = () => selection === repoSelection && request === statusRequest && get().selected === sel;
    try {
      // Don't clear `error` here: a failed mutation sets it and then calls this
      // refresh — clearing on success would hide the failure. Errors clear when
      // the next user action starts.
      const status = await api.repoStatus(sel.path);
      if (isCurrent()) set({ status });
    } catch (e) {
      if (isCurrent()) set({ error: String(e) });
    }
  },

  // Load (or refresh to) the first page. Resets the scroll cursor: a mutation
  // that triggers a refresh puts the user back at the top of fresh history.
  loadGraph: async () => {
    const sel = get().selected;
    if (!sel) return;
    const pinned = get().pinnedRefs;
    const request = ++graphRequest;
    const selection = repoSelection;
    const isCurrent = () => selection === repoSelection && request === graphRequest && get().selected === sel;
    set({ graphLoading: true });
    // Effective refs: explicit pins win; else in "compact" scope narrow to the
    // backend's default ref set (refreshed and frozen here so scroll pages line
    // up); else (scope "all") walk every branch. Empty compact set → `--all`.
    let refs: string[] | undefined;
    if (pinned.length) {
      refs = pinned;
    } else if (get().graphScope === "compact") {
      let def: string[] = [];
      try {
        const r = await api.graphDefaultRefs(sel.path);
        if (Array.isArray(r)) def = r;
      } catch {
        def = [];
      }
      if (!isCurrent()) return;
      set({ graphDefaultRefs: def });
      // Empty compact set (tiny repo) → fall back to `--all`, already compact.
      refs = def.length ? def : undefined;
    }
    try {
      const page = await api.graphLoad(sel.path, GRAPH_PAGE, refs);
      if (!isCurrent()) return;
      // Keep the current selection if still present, else select the top node.
      const cur = get().selectedSha;
      const keep = cur && page.rows.some((r) => r.sha === cur) ? cur : page.rows[0]?.sha ?? null;
      set({
        graph: page.rows,
        graphCursor: page.lanes,
        graphAtEnd: page.atEnd,
        selectedSha: keep,
      });
    } catch (e) {
      if (isCurrent()) set({ error: String(e) });
    } finally {
      if (isCurrent()) set({ graphLoading: false });
    }
  },

  // Infinite scroll: fetch the next page and append it, resuming the lane
  // layout from the cursor so the seam is seamless (O(page), not O(history)).
  loadMoreGraph: async () => {
    if (get().graphAtEnd || get().graphLoading) return;
    const sel = get().selected;
    if (!sel) return;
    const skip = get().graph.filter((r) => !r.wip).length;
    const pinned = get().pinnedRefs;
    // Reuse the same filter page 1 used so the appended page's lanes line up:
    // pins, else the frozen compact set, else `--all` (undefined).
    let refs: string[] | undefined;
    if (pinned.length) {
      refs = pinned;
    } else if (get().graphScope === "compact") {
      const def = get().graphDefaultRefs;
      refs = def.length ? def : undefined;
    }
    const request = ++graphRequest;
    const selection = repoSelection;
    const isCurrent = () => selection === repoSelection && request === graphRequest && get().selected === sel;
    set({ graphLoading: true });
    try {
      const page = await api.graphMore(sel.path, skip, GRAPH_PAGE, get().graphCursor, refs);
      if (!isCurrent()) return;
      set((s) => ({
        graph: [...s.graph, ...page.rows],
        graphCursor: page.lanes,
        graphAtEnd: page.atEnd,
      }));
    } catch (e) {
      if (isCurrent()) set({ error: String(e) });
    } finally {
      if (isCurrent()) set({ graphLoading: false });
    }
  },

  // Graph filter (GitKraken-style solo/pin). Reload page 1 with the new filter;
  // loadMoreGraph then continues under the same filter.
  togglePin: async (ref) => {
    const cur = get().pinnedRefs;
    const next = cur.includes(ref) ? cur.filter((r) => r !== ref) : [...cur, ref];
    set({ pinnedRefs: next });
    await get().loadGraph();
  },

  soloBranch: async (ref) => {
    set({ pinnedRefs: [ref] });
    await get().loadGraph();
  },

  clearGraphFilter: async () => {
    if (get().pinnedRefs.length === 0) return;
    set({ pinnedRefs: [] });
    await get().loadGraph();
  },

  setGraphScope: async (scope) => {
    if (get().graphScope === scope) return;
    set({ graphScope: scope });
    await get().loadGraph();
  },

  selectNode: (sha) => set({ selectedSha: sha, pullGraphSelection: null }),

  stage: async (files) => {
    const sel = get().selected;
    if (!sel) return;
    try {
      const renames = get().status?.unstaged ?? [];
      const paths = files.flatMap((file) => {
        const rename = renames.find((entry) => entry.path === file && entry.status === "R");
        return rename?.oldPath ? [rename.oldPath, file] : [file];
      });
      await api.stage(sel.path, [...new Set(paths)]);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph()]);
  },

  unstage: async (files) => {
    const sel = get().selected;
    if (!sel) return;
    try {
      const renames = get().status?.staged ?? [];
      const paths = files.flatMap((file) => {
        const rename = renames.find((entry) => entry.path === file && entry.status === "R");
        return rename?.oldPath ? [rename.oldPath, file] : [file];
      });
      await api.unstage(sel.path, [...new Set(paths)]);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph()]);
  },

  stageAll: async () => {
    const sel = get().selected;
    if (!sel) return;
    try {
      await api.stageAll(sel.path);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph()]);
  },

  unstageAll: async () => {
    const sel = get().selected;
    if (!sel) return;
    try {
      await api.unstageAll(sel.path);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph()]);
  },

  // Throws on failure so the commit box can react (show error, keep the message).
  commit: async (message, amend) => {
    const sel = get().selected;
    if (!sel) return;
    await api.commit(sel.path, message, amend);
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
  },

  stageHunk: async (patch) => {
    const sel = get().selected;
    if (!sel) return;
    try {
      await api.applyHunk(sel.path, patch, false);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph()]);
  },

  unstageHunk: async (patch) => {
    const sel = get().selected;
    if (!sel) return;
    try {
      await api.applyHunk(sel.path, patch, true);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph()]);
  },

  loadBranches: async () => {
    const sel = get().selected;
    if (!sel) return;
    const selection = repoSelection;
    try {
      const bl = await api.branchList(sel.path);
      if (selection !== repoSelection || get().selected !== sel) return;
      // Drop graph-filter pins for branches that no longer exist (the backend
      // also tolerates stale refs, but this keeps the pin indicators honest).
      const valid = new Set([...bl.local.map((b) => b.name), ...bl.remote]);
      const pinned = get().pinnedRefs;
      const keptPins = pinned.filter((r) => valid.has(r));
      set({
        branchTree: bl,
        branches: bl.local.map((b) => b.name),
        ...(keptPins.length !== pinned.length ? { pinnedRefs: keptPins } : {}),
      });
    } catch (e) {
      if (selection === repoSelection && get().selected === sel) set({ error: String(e) });
    }
  },

  loadRemotes: () => loadSelectedRepo(async (path) => ({ remotes: await api.remoteList(path) })),

  loadTags: () => loadSelectedRepo(async (path) => ({ tags: await api.tagList(path) })),

  deleteRemoteBranch: async (remote, branch, localOnly) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Deleting ${remote}/${branch}…`, error: null });
    try {
      await api.branchDeleteRemote(sel.path, remote, branch, localOnly);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadBranches(), get().loadGraph()]);
    set({ busy: null });
  },

  addRemote: async (name, url) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Adding remote ${name}…`, error: null });
    try {
      await api.remoteAdd(sel.path, name, url);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadRemotes(), get().loadForge(), get().loadBranches(), get().refreshStatus()]);
    set({ busy: null });
  },

  removeRemote: async (name) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Removing remote ${name}…`, error: null });
    try {
      await api.remoteRemove(sel.path, name);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadRemotes(), get().loadForge(), get().loadBranches()]);
    set({ busy: null });
  },

  renameRemote: async (oldName, newName) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Renaming remote ${oldName}…`, error: null });
    try {
      await api.remoteRename(sel.path, oldName, newName);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadRemotes(), get().loadForge(), get().loadBranches(), get().refreshStatus()]);
    set({ busy: null });
  },

  setRemoteUrl: async (name, url, expected, push) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Updating ${name} URL…`, error: null });
    try {
      await api.remoteSetUrl(sel.path, name, url, expected, push);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadRemotes(), get().loadForge(), get().loadBranches()]);
    set({ busy: null });
  },

  checkout: async (refname, remoteBranch) => {
    const sel = get().selected;
    if (!sel || get().busy) return;
    const selection = repoSelection;
    set({ busy: `Checking out ${refname}…`, error: null });
    try {
      await checkoutWithSubmoduleConfirmation(sel.path,
        (confirmed, stageSubmodules) => api.checkout(sel.path, refname, confirmed, remoteBranch, stageSubmodules));
    } catch (e) {
      if (repoSelection === selection) set({ error: String(e) });
    } finally {
      try {
        if (repoSelection === selection) {
          await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches(), get().loadSubmodules()]);
        }
      } finally {
        set({ busy: null });
      }
    }
  },

  checkoutPull: async (path, repository, number, sha, branch) => {
    if (get().selected?.path !== path || get().busy) return false;
    const selection = repoSelection;
    set({ busy: `Checking out PR #${number}…`, error: null });
    try {
      await api.githubFetchPullHead(path, repository, number, sha);
      if (repoSelection !== selection) return false;
      return await checkoutWithSubmoduleConfirmation(path,
        (confirmed, stageSubmodules) => api.githubCheckoutPullHead(path, repository, number, sha, branch, confirmed, stageSubmodules));
    } catch (e) {
      if (repoSelection === selection) set({ error: String(e) });
      return false;
    } finally {
      try {
        if (repoSelection === selection) {
          await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches(), get().loadSubmodules()]);
        }
      } finally {
        set({ busy: null });
      }
    }
  },

  createBranch: async (name, checkout) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Creating ${name}…`, error: null });
    try {
      await api.createBranch(sel.path, name, checkout);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  merge: async (refname, fastForward) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Merging ${refname}…`, error: null });
    try {
      await confirmAutostash(sel.path, (confirmed) => api.merge(sel.path, refname, fastForward, confirmed));
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  // Drag-and-drop helpers: check out the branch that must be current for the op,
  // then run it. Bail if the checkout fails (e.g. dirty tree) so we never act on
  // the wrong branch.
  mergeBranches: async (from, into) => {
    if (into !== get().status?.branch) {
      await get().checkout(into);
      if (get().error) return;
    }
    await get().merge(from);
  },

  rebaseBranchOnto: async (branch, onto) => {
    if (branch !== get().status?.branch) {
      await get().checkout(branch);
      if (get().error) return;
    }
    await get().rebase(onto);
  },

  resetBranchTo: async (branch, sha, mode) => {
    if (branch !== get().status?.branch) {
      await get().checkout(branch);
      if (get().error) return;
    }
    await get().reset(sha, mode);
  },

  cherryPickOnto: async (branch, sha) => {
    if (branch !== get().status?.branch) {
      await get().checkout(branch);
      if (get().error) return;
    }
    await get().cherryPick(sha);
  },

  createBranchAt: async (name, at, checkout) => {
    const sel = get().selected;
    if (!sel || get().busy) return false;
    set({ busy: `Creating ${name}…`, error: null });
    try {
      await api.createBranchAt(sel.path, name, at, checkout);
      if (get().selected === sel) {
        await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
      }
      return get().selected === sel;
    } catch (e) {
      if (get().selected === sel) set({ error: String(e) });
      return false;
    } finally {
      set({ busy: null });
    }
  },

  branchDelete: async (name, force) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Deleting ${name}…`, error: null });
    try {
      await api.branchDelete(sel.path, name, force);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  branchRename: async (oldName, newName) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Renaming ${oldName}…`, error: null });
    try {
      await api.branchRename(sel.path, oldName, newName);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  tagCreate: async (name, at) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Tagging ${name}…`, error: null });
    try {
      await api.tagCreate(sel.path, name, at);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadGraph(), get().loadTags()]);
    set({ busy: null });
  },

  tagDelete: async (name) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Deleting tag ${name}…`, error: null });
    try {
      await api.tagDelete(sel.path, name);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadGraph(), get().loadTags()]);
    set({ busy: null });
  },

  loadAgents: async () => {
    try {
      const [agents, saved] = await Promise.all([
        api.detectAgents(),
        api.getSetting(DEFAULT_AGENT_SETTING).catch(() => undefined),
      ]);
      set({ agents, defaultAgent: saved ?? "" });
    } catch (e) {
      set({ error: String(e) });
    }
  },

  setDefaultAgent: async (id) => {
    try {
      await api.setSetting(DEFAULT_AGENT_SETTING, id);
      set({ defaultAgent: id });
    } catch (e) {
      set({ error: String(e) });
    }
  },

  loadSessions: async () => {
    const request = ++sessionRequest;
    const before = new Map(get().sessions.map((session) => [session.id, session]));
    try {
      const sessions = await api.agentSessions();
      if (request !== sessionRequest) return;
      const current = new Map(get().sessions.map((session) => [session.id, session]));
      set({ sessions: sessions.map((session) => {
        const latest = current.get(session.id);
        if (latest && (latest.status === "exited" ||
          (session.status !== "exited" && latest !== before.get(session.id)))) {
          return { ...session, status: latest.status };
        }
        return session;
      }) });
    } catch (e) {
      if (request === sessionRequest) set({ error: String(e) });
    }
  },

  newSession: async (agentId, branch, base, prompt) => {
    const sel = get().selected;
    if (!sel || get().busy) return false;
    set({ busy: `Starting ${agentId} on ${branch}…`, error: null });
    try {
      const session = await api.newAgentSession(sel.path, agentId, branch, base, prompt);
      set((state) => ({
        sessions: state.sessions.some(({ id }) => id === session.id)
          ? state.sessions : [...state.sessions, session],
      }));
      if (get().selected?.path === sel.path) {
        set({ openSessionId: session.id });
        await Promise.all([get().loadSessions(), get().loadWorktrees(), get().loadGraph(), get().loadBranches()]);
        return true;
      }
      await get().loadSessions();
      return false;
    } catch (e) {
      set({ error: String(e) });
      return false;
    } finally {
      set({ busy: null });
    }
  },

  startAgentInWorktree: async (path, agentId) => {
    const { selected, busy } = get();
    if (!selected || busy) return false;
    set({ busy: `Starting ${agentId}…`, error: null });
    try {
      const session = await api.agentSessionInWorktree(selected.path, path, agentId);
      set((state) => ({
        sessions: state.sessions.some(({ id }) => id === session.id)
          ? state.sessions : [...state.sessions, session],
        openSessionId: state.selected === selected ? session.id : state.openSessionId,
      }));
      await get().loadSessions();
      return true;
    } catch (failure) {
      set({ error: String(failure) });
      return false;
    } finally {
      set({ busy: null });
    }
  },

  killSession: async (id) => {
    try {
      await api.agentKill(id);
    } catch (e) {
      set({ error: String(e) });
    }
    const state = get();
    if (state.openSessionId === id) {
      const killed = state.sessions.find((session) => session.id === id);
      const group = state.sessions.filter((session) => session.worktreePath === killed?.worktreePath);
      const index = group.findIndex((session) => session.id === id);
      set({ openSessionId: (group[index + 1] ?? group[index - 1])?.id ?? null });
    }
    await get().loadSessions();
  },

  openSession: (id) => set({ openSessionId: id }),

  setSessionStatus: (id, status) =>
    set((s) => ({
      sessions: s.sessions.map((x) => (x.id === id && x.status !== "exited" ? { ...x, status } : x)),
    })),

  loadWorktrees: async () => {
    const sel = get().selected;
    if (!sel) return;
    const request = ++worktreeRequest;
    const selection = repoSelection;
    const isCurrent = () => request === worktreeRequest && selection === repoSelection;
    try {
      const worktrees = await api.worktreeList(sel.path);
      if (isCurrent()) set({ worktrees });
    } catch (e) {
      if (isCurrent()) set({ error: String(e) });
    }
  },

  addWorktree: async (name, create, base) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Creating worktree ${name}…`, error: null });
    try {
      await api.worktreeAdd(sel.path, name, create, base);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadWorktrees(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  removeWorktree: async (wtPath, force, deleteBranch) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Removing worktree…", error: null });
    try {
      await api.worktreeRemove(sel.path, wtPath, force);
      if (deleteBranch) await api.branchDelete(sel.path, deleteBranch, true);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadWorktrees(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  loadSubmodules: () => loadSelectedRepo(async (path) => ({ submodules: await api.submoduleList(path) })),

  updateSubmodule: async (sub, init) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: sub ? `Updating ${sub}…` : "Updating submodules…", error: null });
    try {
      await api.submoduleUpdate(sel.path, sub, init);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadSubmodules()]);
    set({ busy: null });
  },

  syncSubmodules: async () => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Syncing submodules…", error: null });
    try {
      await api.submoduleSync(sel.path);
    } catch (e) {
      set({ error: String(e) });
    }
    await get().loadSubmodules();
    set({ busy: null });
  },

  loadLfs: () => loadSelectedRepo(async (path) => ({ lfs: await api.lfsStatus(path) })),

  lfsPull: async () => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Pulling LFS objects…", error: null });
    try {
      await api.lfsPull(sel.path);
    } catch (e) {
      set({ error: String(e) });
    }
    await get().loadLfs();
    set({ busy: null });
  },

  lfsTrack: async (pattern) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Tracking ${pattern}…`, error: null });
    try {
      await api.lfsTrack(sel.path, pattern);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadLfs(), get().refreshStatus()]);
    set({ busy: null });
  },

  lfsLock: async (file, lock) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: lock ? `Locking ${file}…` : `Unlocking ${file}…`, error: null });
    try {
      if (lock) await api.lfsLock(sel.path, file);
      else await api.lfsUnlock(sel.path, file);
    } catch (e) {
      set({ error: String(e) });
    }
    await get().loadLfs();
    set({ busy: null });
  },

  loadSigning: () => loadSelectedRepo(async (path) => ({ signing: await api.signingConfig(path) })),

  saveSigning: async (sign, format, key) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Saving signing config…", error: null });
    try {
      await api.setSigning(sel.path, sign, format, key);
    } catch (e) {
      set({ error: String(e) });
    }
    await get().loadSigning();
    set({ busy: null });
  },

  loadGitflow: () => loadSelectedRepo(async (path) => ({ gitflow: await api.gitflowStatus(path) })),

  gitflowInit: async () => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Initializing gitflow…", error: null });
    try {
      await api.gitflowInit(sel.path);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().loadGitflow(), get().loadBranches(), get().loadGraph()]);
    set({ busy: null });
  },

  gitflowStart: async (kind, name) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Starting ${kind}/${name}…`, error: null });
    try {
      await api.gitflowStart(sel.path, kind, name);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([
      get().refreshStatus(),
      get().loadGraph(),
      get().loadBranches(),
      get().loadGitflow(),
      get().loadSubmodules(),
    ]);
    set({ busy: null });
  },

  gitflowSetUpdateSubmodules: async (enabled) => {
    const sel = get().selected;
    if (!sel) return;
    try {
      await api.gitflowSetUpdateSubmodules(sel.path, enabled);
      if (get().selected?.path === sel.path) await get().loadGitflow();
    } catch (error) {
      set({ error: String(error) });
    }
  },

  gitflowFinish: async (kind, name, rebase) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Finishing ${kind}/${name}…`, error: null });
    try {
      await api.gitflowFinish(sel.path, kind, name, rebase);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([
      get().refreshStatus(),
      get().loadGraph(),
      get().loadBranches(),
      get().loadGitflow(),
      get().loadSubmodules(),
    ]);
    set({ busy: null });
  },

  toggleForge: (open) => {
    const state = get();
    const showForge = open ?? !state.showForge;
    set({ showForge });
    if (showForge && state.forge?.hasToken) {
      if (!state.forgeLists.pulls.loaded && !state.pulls.length) void state.loadPulls();
      if (!state.forgeLists.issues.loaded && !state.issues.length) void state.loadIssues();
    }
  },

  loadForge: async () => {
    const { selected } = get();
    if (!selected) return;
    const selection = repoSelection;
    const request = ++forgeDetectionRequest;
    const isCurrent = () => selection === repoSelection && request === forgeDetectionRequest
      && get().selected === selected;
    try {
      const forge = await api.forgeDetect(selected.path);
      if (!isCurrent()) return;
      const previous = get().forge;
      if (previous && (previous.provider !== forge.provider || previous.host !== forge.host
        || previous.owner !== forge.owner || previous.repo !== forge.repo
        || previous.remoteName !== forge.remoteName || previous.hasToken !== forge.hasToken)) {
        forgeRequests.clear();
        set({
          forge, pulls: [], issues: [], forgeLists: emptyForgeLists,
          prOpen: false, prTarget: null, pullDiff: null, pullGraphSelection: null,
        });
      } else {
        set({ forge });
      }
      const current = get();
      if (current.showForge && forge.hasToken) {
        if (!current.forgeLists.pulls.loaded) void current.loadPulls();
        if (!current.forgeLists.issues.loaded) void current.loadIssues();
      }
    } catch (e) {
      if (isCurrent()) set({ error: String(e) });
    }
  },

  setForgeToken: async (token, enterpriseHost) => {
    const sel = get().selected;
    const forge = get().forge;
    const provider = enterpriseHost ? "github" : forge?.provider;
    const host = enterpriseHost ?? forge?.host;
    if (!sel || !provider || !host) return false;
    set({ busy: "Saving token…", error: null });
    try {
      await api.forgeSetToken(sel.path, provider, host, token);
    } catch (e) {
      set({ error: String(e), busy: null });
      return false;
    }
    if (get().selected?.path !== sel.path) {
      set({ busy: null });
      return true;
    }
    await get().loadForge();
    set({ busy: null });
    if (get().forge?.hasToken) {
      await Promise.all([get().loadPulls(), get().loadIssues()]);
    }
    return true;
  },

  clearForgeToken: async () => {
    const path = get().selected?.path;
    const host = get().forge?.host;
    if (!path || !host) return;
    const selection = repoSelection;
    set({ busy: "Removing token…", error: null });
    try {
      await api.forgeClearToken(path, host);
      if (repoSelection === selection) {
        forgeRequests.clear();
        set({ pulls: [], issues: [], forgeLists: emptyForgeLists });
        await get().loadForge();
      }
    } catch (e) {
      if (repoSelection === selection) set({ error: String(e) });
    } finally {
      set({ busy: null });
    }
  },

  loadPulls: () => loadForgeList("pulls", async (path) => ({ pulls: await api.forgePulls(path) })),

  loadIssues: () => loadForgeList("issues", async (path) => ({ issues: await api.forgeIssues(path) })),

  setPrOpen: (open, target) => set({ prOpen: open, prTarget: open ? target ?? null : null }),
  rebasePullStack: async (path, number, reveal = false) => {
    const { selected, forge, pulls, busy, lang } = get();
    if (selected?.path !== path || forge?.provider !== "github" || busy) return null;
    const pull = pulls.find((item) => item.number === number);
    const plan = pull && rebasePlan(pulls, `${forge.owner}/${forge.repo}`, pull);
    if (!plan) return null;

    set({ busy: translate(lang, "pr.rebaseStack"), error: null });
    try {
      const finished = await api.rebaseStack(path, plan.base, plan.branches, plan.parents, plan.pulls, plan.remoteHeads);
      if (finished && reveal && get().selected === selected) get().viewPullDiff(pull);
      return finished;
    } catch (failure) {
      if (get().selected === selected) set({ error: String(failure) });
      return null;
    } finally {
      try {
        if (get().selected === selected) {
          await Promise.all([get().refreshStatus(), get().loadBranches(), get().loadGraph()]);
        }
      } finally {
        set({ busy: null });
      }
    }
  },

  viewPullDiff: (pull) => {
    const { selected, forge } = get();
    if (pull && selected && forge?.provider === "github") {
      set({ pullDiff: { path: selected.path, number: pull.number, title: pull.title }, pullGraphSelection: null });
    } else {
      set({ pullDiff: null });
    }
  },

  createPull: async (title, body, source, target, expectedRepository) => {
    const { selected, busy } = get();
    if (!selected || busy) return;
    const selection = repoSelection;
    const isCurrent = () => selection === repoSelection && get().selected === selected;
    const creating = "Creating pull request…";
    set({ busy: creating, error: null });
    try {
      const url = await api.forgeCreatePull(selected.path, title, body, source, target, expectedRepository);
      if (!isCurrent()) return;
      set({ prOpen: false, prTarget: null, info: "Pull request created." });
      if (url) await api.openExternal(url);
      if (isCurrent()) await get().loadPulls();
    } catch (e) {
      if (isCurrent()) set({ error: String(e) });
    } finally {
      if (get().busy === creating) set({ busy: null });
    }
  },

  loadStashes: () => loadSelectedRepo(async (path) => ({ stashes: await api.stashList(path) })),

  stashSave: async (message, untracked) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Stashing…", error: null });
    try {
      await api.stashSave(sel.path, message, untracked);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadStashes()]);
    set({ busy: null });
  },

  stashApply: async (id) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Applying ${id}…`, error: null });
    try {
      await api.stashApply(sel.path, id);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadStashes()]);
    set({ busy: null });
  },

  stashPop: async (id) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Popping ${id}…`, error: null });
    try {
      await api.stashPop(sel.path, id);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadStashes()]);
    set({ busy: null });
  },

  stashDrop: async (id) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Dropping ${id}…`, error: null });
    try {
      await api.stashDrop(sel.path, id);
    } catch (e) {
      set({ error: String(e) });
    }
    await get().loadStashes();
    set({ busy: null });
  },

  resolveConflict: async (file, ours) => {
    await resolveFile(file, (path) => api.resolveConflict(path, file, ours));
  },

  markConflictResolved: async (file) => {
    await resolveFile(file, (path) => api.markConflictResolved(path, file));
  },

  saveResolution: (file, content, expected) =>
    resolveFile(file, (path) => api.writeResolution(path, file, content, expected)),

  openDifftool: async (file, staged) => {
    const sel = get().selected;
    if (!sel) return;
    set({ error: null });
    try {
      await api.launchDifftool(sel.path, file, staged);
    } catch (e) {
      set({ error: String(e) });
    }
  },

  openMergetool: async (file) => {
    const sel = get().selected;
    if (!sel) return;
    set({ error: null });
    try {
      await api.launchMergetool(sel.path, file);
    } catch (e) {
      set({ error: String(e) });
    }
  },

  mergeContinue: async () => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Completing merge…", error: null });
    try {
      await api.mergeContinue(sel.path);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  mergeAbort: async () => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Aborting merge…", error: null });
    try {
      await api.mergeAbort(sel.path);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph()]);
    set({ busy: null });
  },

  cherryPick: async (sha, noCommit) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Cherry-picking…", error: null });
    try {
      await api.cherryPick(sel.path, sha, noCommit);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  revert: async (sha, noCommit) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Reverting…", error: null });
    try {
      await api.revert(sel.path, sha, noCommit);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  reset: async (target, mode) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Resetting (${mode})…`, error: null });
    try {
      await api.reset(sel.path, target, mode);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  sequencerContinue: async (stageSubmodules) => {
    const sel = get().selected;
    const kind = get().status?.sequencer;
    if (!sel || !kind) return;
    set({ busy: `Continuing ${kind}…`, error: null });
    try {
      await api.sequencerContinue(sel.path, kind, stageSubmodules);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  sequencerAbort: async () => {
    const sel = get().selected;
    const kind = get().status?.sequencer;
    if (!sel || !kind) return;
    set({ busy: `Aborting ${kind}…`, error: null });
    try {
      await api.sequencerAbort(sel.path, kind);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph()]);
    set({ busy: null });
  },

  rebase: async (onto) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: `Rebasing onto ${onto}…`, error: null });
    try {
      await confirmAutostash(sel.path, (confirmed) => api.rebase(sel.path, onto, confirmed));
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  rebaseContinue: async () => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Continuing rebase…", error: null });
    try {
      await api.rebaseContinue(sel.path);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches(), get().loadGitflow(), get().loadSubmodules()]);
    set({ busy: null });
  },

  rebaseAbort: async () => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Aborting rebase…", error: null });
    try {
      await api.rebaseAbort(sel.path);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadGitflow(), get().loadSubmodules()]);
    set({ busy: null });
  },

  rebaseInteractive: async (base, todo) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Rebasing…", error: null });
    try {
      await api.rebaseInteractive(sel.path, base, todo);
    } catch (e) {
      set({ error: String(e) });
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  applyPatch: async (message) => {
    const { selected, busy, lang } = get();
    if (!selected || busy) return;
    let file: string | null;
    try {
      const picked = await open({ multiple: false, filters: [{ name: "Git patch", extensions: ["patch", "diff"] }] });
      file = typeof picked === "string" ? picked : null;
    } catch (failure) {
      if (get().selected === selected) set({ error: String(failure) });
      return;
    }
    if (!file || get().selected !== selected || get().busy) return;

    set({ busy: translate(lang, "patch.apply"), error: null });
    try {
      await api.applyLocalPatch(selected.path, file, message);
      if (get().selected === selected) {
        set({ info: translate(lang, message ? "patch.committed" : "patch.applied") });
      }
    } catch (failure) {
      if (get().selected === selected) set({ error: String(failure) });
    } finally {
      try {
        if (get().selected === selected) {
          await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadLfs()]);
        }
      } finally {
        set({ busy: null });
      }
    }
  },

  fetch: async (remote) => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Fetching…", error: null, remoteFailure: null });
    try {
      await api.fetch(sel.path, remote);
    } catch (e) {
      if (get().selected === sel) {
        const message = String(e);
        set({ error: message, remoteFailure: { path: sel.path, message } });
      }
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  pull: async () => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Pulling…", error: null, remoteFailure: null });
    try {
      await confirmAutostash(sel.path, (confirmed) => api.pull(sel.path, confirmed));
    } catch (e) {
      if (get().selected === sel) {
        const message = String(e);
        set({ error: message, remoteFailure: { path: sel.path, message } });
      }
    }
    await Promise.all([get().refreshStatus(), get().loadGraph(), get().loadBranches()]);
    set({ busy: null });
  },

  push: async () => {
    const sel = get().selected;
    if (!sel) return;
    set({ busy: "Pushing…", error: null, remoteFailure: null });
    try {
      await api.push(sel.path);
    } catch (e) {
      if (get().selected === sel) {
        const message = String(e);
        set({ error: message, remoteFailure: { path: sel.path, message, pushing: true } });
      }
    }
    await Promise.all([get().refreshStatus(), get().loadGraph()]);
    set({ busy: null });
  },

  remove: async (id) => {
    await api.removeRepo(id);
    const sel = get().selected;
    if (sel?.id === id) {
      ++repoSelection;
      set({ selected: null, openSessionId: null, ...EMPTY_REPO_STATE });
      await api.unwatchRepo(sel.path).catch(() => {});
    }
    await get().loadRepos();
  },

  // Close the open repo and return to the empty state (keeps it in the list).
  closeRepo: async () => {
    const sel = get().selected;
    ++repoSelection;
    ++openRepoRequest;
    set({ selected: null, loading: false, openSessionId: null, ...EMPTY_REPO_STATE });
    if (sel) await api.unwatchRepo(sel.path).catch(() => {});
  },

  toggleFavorite: async (repo) => {
    await api.setFavorite(repo.id, !repo.favorite);
    await get().loadRepos();
  },
}));

// Zustand state doesn't survive HMR patching cleanly (it can leave components
// bound to a stale store, with dead event handlers). Force a full window reload
// whenever this module changes so dev edits to the store stay safe.
if (import.meta.hot) {
  import.meta.hot.accept(() => import.meta.hot!.invalidate());
}
