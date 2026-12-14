import { describe, it, expect, beforeEach, vi } from "vitest";
import { ask, message } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import { useRepos } from "./repos";
import type { RepoMeta, Worktree } from "../types/git";

const invokeMock = vi.mocked(invoke);

const repo = (over: Partial<RepoMeta> = {}): RepoMeta => ({
  id: 1,
  path: "/tmp/r",
  name: "r",
  alias: null,
  favorite: false,
  lastOpened: 0,
  ...over,
});

it("retries an autostash merge only after confirming the reported submodule snapshot", async () => {
  const selected = repo();
  const snapshot = [{ path: "vendor/lib", current: "1234567890", indexed: "abcdef0123" }];
  useRepos.setState({ selected, busy: null });
  invokeMock.mockImplementation((async (name: string, args?: Record<string, unknown>) => {
    if (name === "merge") return args?.confirmed ? [] : snapshot;
    return defaultInvoke(name, args);
  }) as never);
  vi.mocked(ask).mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  await useRepos.getState().merge("next");
  expect(invokeMock.mock.calls.filter(([name]) => name === "merge")).toEqual([
    ["merge", { path: selected.path, refname: "next" }],
  ]);
  await useRepos.getState().merge("next");
  expect(ask).toHaveBeenLastCalledWith(expect.stringContaining("vendor/lib: 1234567"), expect.anything());
  expect(invokeMock).toHaveBeenCalledWith("merge", { path: selected.path, refname: "next", confirmed: snapshot });
});

// Command-appropriate defaults so select()'s fan-out of loaders never throws.
// Async so the real-invoke contract (always returns a Promise) holds.
async function defaultInvoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> {
  switch (cmd) {
    case "head_drop":
      return { kind: "unavailable" };
    case "list_repos":
    case "stash_list":
    case "worktree_list":
    case "remote_list":
    case "submodule_list":
    case "profiles_list":
    case "forge_pulls":
    case "forge_issues":
      return [];
    case "graph_load":
    case "graph_more":
      return { rows: [], lanes: [], atEnd: true };
    case "graph_default_refs":
      return [];
    case "branch_list":
      return { local: [{ name: "main", current: true, ahead: 0, behind: 0 }], remote: [] };
    case "repo_status":
      return {
        branch: "main",
        upstream: null,
        ahead: 0,
        behind: 0,
        staged: [],
        unstaged: [],
        untracked: [],
        conflicted: [],
        mergeInProgress: false,
        rebaseInProgress: false,
        sequencer: "",
      };
    case "lfs_status":
      return { installed: false, version: "", used: false, patterns: [], files: [] };
    case "signing_config":
      return { sign: false, format: "openpgp", key: "" };
    case "gitflow_status":
      return {
        initialized: false,
        main: "main",
        develop: "develop",
        featurePrefix: "",
        releasePrefix: "",
        hotfixPrefix: "",
        current: "",
        currentKind: "",
        currentName: "",
      };
    case "forge_detect":
      return { provider: "", host: "", owner: "", repo: "", hasToken: false };
    case "open_repo":
    case "clone_repo":
    case "init_repo":
      return repo({ path: String(args?.dir ?? args?.path ?? "/tmp/new"), name: "new" });
    case "profile_save":
      return args?.profile;
    default:
      return undefined;
  }
}

beforeEach(() => {
  invokeMock.mockImplementation(defaultInvoke as never);
});

it("restarts file monitoring for the selected repository and reloads its status and graph", async () => {
  const previous = useRepos.getState();
  const selected = repo();
  const failure = "File monitoring stopped reporting changes";
  useRepos.setState({ selected, busy: null, error: failure, watchFailure: failure });
  invokeMock.mockClear();
  try {
    await useRepos.getState().retryWatch();
    expect(invokeMock).toHaveBeenCalledWith("watch_repo", { path: selected.path });
    expect(invokeMock.mock.calls.map(([command]) => command)).toEqual(
      expect.arrayContaining(["repo_status", "graph_load"]),
    );
    expect(useRepos.getState()).toMatchObject({ watchFailure: null, error: null, busy: null });
  } finally {
    useRepos.setState(previous);
  }
});

it("preserves the current connection and reports a failed token replacement", async () => {
  const forge = { provider: "github", host: "github.com", owner: "owner", repo: "r", hasToken: true };
  useRepos.setState({ selected: repo(), forge, busy: null, error: null });
  invokeMock.mockClear();
  invokeMock.mockImplementation((async (command: string) => {
    if (command === "forge_set_token") throw new Error("Keychain unavailable");
    return defaultInvoke(command);
  }) as never);

  expect(await useRepos.getState().setForgeToken("replacement")).toBe(false);

  expect(invokeMock.mock.calls.map(([command]) => command)).toEqual(["forge_set_token"]);
  expect(useRepos.getState()).toMatchObject({ forge, busy: null, error: "Error: Keychain unavailable" });
});

it("starts a shell-only worktree session while the regular terminal is closed", async () => {
  const path = "/tmp/repo";
  const session = {
    id: "shell-1", agentId: "shell", agentName: "Terminal",
    branch: "topic", worktreePath: "/tmp/checkout", status: "running",
  };
  useRepos.setState({ selected: repo({ path }), showTerminal: false, openSessionId: null, busy: null });
  invokeMock.mockImplementation((async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "new_agent_session") return session;
    if (cmd === "agent_sessions") return [session];
    return defaultInvoke(cmd, args);
  }) as never);

  expect(await useRepos.getState().newSession("shell", "topic", "refs/tags/v1")).toBe(true);
  expect(invokeMock).toHaveBeenCalledWith("new_agent_session", {
    path, agentId: "shell", branch: "topic", base: "refs/tags/v1",
  });
  expect(invokeMock.mock.calls.some(([cmd]) => cmd === "terminal_open")).toBe(false);
  expect(useRepos.getState()).toMatchObject({
    showTerminal: false, openSessionId: session.id, sessions: [session], busy: null,
  });
});

it("adds an agent session on a worktree without replacing its running session", async () => {
  const path = "/tmp/repo";
  const existing = { id: "s1", agentId: "cursor", agentName: "Cursor",
    branch: "topic", worktreePath: "/tmp/checkout", status: "running" };
  const additional = { ...existing, id: "s2" };
  useRepos.setState({ selected: repo({ path }), sessions: [existing], openSessionId: existing.id, busy: null });
  invokeMock.mockImplementation((async (cmd: string, args?: Record<string, unknown>) =>
    cmd === "agent_session_in_worktree" ? additional
      : cmd === "agent_sessions" ? [existing, additional] : defaultInvoke(cmd, args)) as never);

  await useRepos.getState().startAgentInWorktree(existing.worktreePath, existing.agentId);

  expect(invokeMock).toHaveBeenCalledWith("agent_session_in_worktree", {
    path, worktreePath: existing.worktreePath, agentId: existing.agentId,
  });
  expect(invokeMock.mock.calls.some(([cmd]) => cmd === "agent_kill")).toBe(false);
  expect(useRepos.getState().sessions).toEqual([existing, additional]);
  expect(useRepos.getState().openSessionId).toBe(additional.id);
});

it("reconciles an agent that exits before the launch reply and keeps it exited", async () => {
  const session = { id: "s-fast", agentId: "cursor", agentName: "Cursor",
    branch: "topic", worktreePath: "/tmp/checkout", status: "running" };
  useRepos.setState({ selected: repo(), sessions: [] });
  invokeMock.mockImplementation((async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "agent_session_in_worktree") {
      useRepos.getState().setSessionStatus(session.id, "exited");
      return session;
    }
    if (cmd === "agent_sessions") return [{ ...session, status: "exited" }];
    return defaultInvoke(cmd, args);
  }) as never);
  await useRepos.getState().startAgentInWorktree(session.worktreePath, session.agentId);
  useRepos.getState().setSessionStatus(session.id, "waiting");
  expect(useRepos.getState().sessions).toEqual([{ ...session, status: "exited" }]);
});

it("keeps an exit event received while an older session snapshot is in flight", async () => {
  const session = { id: "s1", agentId: "cursor", agentName: "Cursor",
    branch: "topic", worktreePath: "/tmp/checkout", status: "running" };
  useRepos.setState({ sessions: [session] });
  let resolve!: (value: typeof session[]) => void;
  invokeMock.mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  const load = useRepos.getState().loadSessions();
  useRepos.getState().setSessionStatus(session.id, "exited");
  resolve([session]);
  await load;
  expect(useRepos.getState().sessions).toEqual([{ ...session, status: "exited" }]);
});

it("keeps worktree tabs usable while an older open request is pending", async () => {
  const main = repo({ id: 21, path: "/tmp/group" });
  const first = repo({ id: 22, path: "/tmp/first-worktree" });
  const second = repo({ id: 23, path: "/tmp/second-worktree" });
  const tabs: Worktree[] = [main, first, second].map(({ path }, index) => ({
    path, branch: index === 0 ? "main" : `feature-${index}`, head: "abc",
    locked: false, isMain: index === 0, ahead: 0, behind: 0, changes: 0,
  }));
  let finishFirst!: (value: RepoMeta) => void;
  let finishWorktrees: ((value: Worktree[]) => void) | undefined;
  invokeMock.mockImplementation(((cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "open_repo" && args?.path === first.path) {
      return new Promise((resolve) => { finishFirst = resolve; });
    }
    if (cmd === "open_repo" && args?.path === second.path) return Promise.resolve(second);
    if (cmd === "worktree_list" && args?.path === second.path) {
      return new Promise((resolve) => { finishWorktrees = resolve; });
    }
    return defaultInvoke(cmd, args);
  }) as never);

  const state = useRepos.getState();
  useRepos.setState({ selected: main, worktrees: tabs });
  const openingFirst = state.openRepo(first.path);
  const openingSecond = state.openRepo(second.path);
  await vi.waitFor(() => expect(finishWorktrees).toBeTypeOf("function"));
  expect(useRepos.getState().selected).toEqual(second);
  expect(useRepos.getState().worktrees).toEqual(tabs);

  finishFirst(first);
  await openingFirst;
  expect(useRepos.getState().selected).toEqual(second);
  expect(useRepos.getState().loading).toBe(true);
  finishWorktrees?.(tabs);
  await openingSecond;
  expect(useRepos.getState().loading).toBe(false);
});

it("starts cloud integration lists while the repository graph is still loading", async () => {
  const path = "/tmp/repo";
  const selected = repo({ path });
  let finishGraph!: (page: unknown) => void;
  useRepos.setState({ showForge: true });
  invokeMock.mockImplementation((async (command: string, args?: Record<string, unknown>) => {
    if (command === "graph_load") return new Promise((resolve) => { finishGraph = resolve; });
    if (command === "forge_detect") return { provider: "github", host: "github.com", repo: "repo", owner: "owner", hasToken: true };
    return defaultInvoke(command, args);
  }) as never);

  const selection = useRepos.getState().select(selected);
  await vi.waitFor(() => {
    expect(useRepos.getState().graphLoading).toBe(true);
    expect(invokeMock).toHaveBeenCalledWith("forge_pulls", { path });
    expect(invokeMock).toHaveBeenCalledWith("forge_issues", { path });
  });

  finishGraph({ rows: [], lanes: [], atEnd: true });
  await selection;
  expect(useRepos.getState().graphLoading).toBe(false);
  expect(invokeMock.mock.calls.filter(([command]) => command === "forge_pulls")).toHaveLength(1);
});

it("keeps the active worktree state when the previous requests finish late", async () => {
  const first = repo({ id: 21, path: "/tmp/first-worktree" });
  const second = repo({ id: 22, path: "/tmp/second-worktree" });
  const pending = new Map<string, (value: unknown) => void>();
  let rejectOldSubmodules: (failure: Error) => void;
  const row = (sha: string) => ({
    sha, summary: sha, author: "", time: 0, refs: [], column: 0, color: 0, edges: [], wip: false,
  });
  const page = (sha: string) => ({ rows: [row(sha)], lanes: [], atEnd: true });
  const baseStatus = await defaultInvoke("repo_status") as object;
  const secondRemote = { name: "origin", url: "https://example.com/second.git" };
  invokeMock.mockImplementation(((cmd: string, args?: Record<string, unknown>) => {
    if (args?.path === first.path && cmd === "submodule_list") {
      return new Promise((_, reject) => { rejectOldSubmodules = reject; });
    }
    if (args?.path === first.path && ["graph_load", "repo_status", "branch_list", "signing_config", "remote_list"].includes(cmd)) {
      return new Promise((resolve) => pending.set(cmd, resolve));
    }
    if (args?.path === second.path && cmd === "remote_list") return Promise.resolve([secondRemote]);
    if (args?.path === second.path && cmd === "graph_load") return Promise.resolve(page("second-sha"));
    if (args?.path === second.path && cmd === "repo_status") {
      return Promise.resolve({ ...baseStatus, branch: "second" });
    }
    return defaultInvoke(cmd, args);
  }) as never);

  const firstSelection = useRepos.getState().select(first);
  const firstSigning = useRepos.getState().loadSigning();
  await vi.waitFor(() => {
    expect(pending.size).toBe(5);
    expect(rejectOldSubmodules).toBeTypeOf("function");
  });
  await useRepos.getState().select(second);
  useRepos.setState({ pinnedRefs: ["main"] });
  pending.get("graph_load")!(page("first-sha"));
  pending.get("repo_status")!({ ...baseStatus, branch: "first" });
  pending.get("branch_list")!({ local: [], remote: ["origin/first"] });
  pending.get("signing_config")!({ sign: true, format: "ssh", key: "first-key" });
  pending.get("remote_list")!([{ name: "origin", url: "https://example.com/first.git" }]);
  rejectOldSubmodules!(new Error("Old worktree submodule read failed"));
  await Promise.all([firstSelection, firstSigning]);

  const state = useRepos.getState();
  expect(state.selected?.path).toBe(second.path);
  expect(state.graph.map(({ sha }) => sha)).toEqual(["second-sha"]);
  expect(state.selectedSha).toBe("second-sha");
  expect(state.status?.branch).toBe("second");
  expect(state.graphLoading).toBe(false);
  expect(state.branches).toEqual(["main"]);
  expect(state.pinnedRefs).toEqual(["main"]);
  expect(state.signing).toEqual({ sign: false, format: "openpgp", key: "" });
  expect(state.remotes).toEqual([secondRemote]);
  expect(state.error).toBeNull();
  useRepos.setState({ pinnedRefs: [] });
});

it("completes repository selection while the integration is still being detected", async () => {
  const previous = useRepos.getState();
  const selected = repo({ id: 20, path: "/tmp/slow-forge" });
  let resolveForge!: (value: unknown) => void;
  const detection = new Promise((resolve) => { resolveForge = resolve; });
  const forge = { provider: "github", host: "github.com", owner: "owner", repo: "r", hasToken: true };
  invokeMock.mockImplementation(((command: string, args?: Record<string, unknown>) =>
    command === "forge_detect" ? detection : defaultInvoke(command, args)) as never);
  useRepos.setState({ showForge: true });

  let selectionFinished = false;
  const selection = useRepos.getState().select(selected).then(() => { selectionFinished = true; });
  try {
    await vi.waitFor(() => expect(selectionFinished).toBe(true));
    expect(useRepos.getState()).toMatchObject({
      selected, status: { branch: "main" }, signing: { sign: false }, forge: null,
    });
    resolveForge(forge);
    await vi.waitFor(() => expect(useRepos.getState()).toMatchObject({
      forge,
      forgeLists: { pulls: { loaded: true }, issues: { loaded: true } },
    }));
  } finally {
    resolveForge(forge);
    await selection;
    useRepos.setState(previous);
  }
});

it("ignores integration responses from a replaced remote in the same repository", async () => {
  const previous = useRepos.getState();
  const selected = repo({ id: 24, path: "/tmp/changed-remote" });
  const original = { provider: "github", host: "github.com", remoteName: "origin",
    owner: "owner", repo: "original", hasToken: true };
  const replacement = { ...original, repo: "replacement" };
  let resolveOriginal!: (value: unknown) => void;
  let resolveOriginalPulls!: (value: unknown) => void;
  const originalDetection = new Promise((resolve) => { resolveOriginal = resolve; });
  const originalPulls = new Promise((resolve) => { resolveOriginalPulls = resolve; });
  const recent = [{ number: 2, title: "Replacement remote's pull request" }];
  useRepos.setState({ selected, forge: original, showForge: true,
    pullDiff: { number: 1, title: "Old remote's pull request", path: selected.path } });
  let detections = 0;
  let pulls = 0;
  invokeMock.mockImplementation(((command: string, args?: Record<string, unknown>) => {
    if (command === "forge_detect") return ++detections === 1 ? originalDetection : Promise.resolve(replacement);
    if (command === "forge_pulls") return ++pulls === 1 ? originalPulls : Promise.resolve(recent);
    return defaultInvoke(command, args);
  }) as never);

  const staleDetection = useRepos.getState().loadForge();
  const stalePullList = useRepos.getState().loadPulls();
  try {
    await useRepos.getState().loadForge();
    await vi.waitFor(() => expect(useRepos.getState()).toMatchObject({
      forge: replacement, pulls: recent, pullDiff: null,
    }));
    resolveOriginal(original);
    resolveOriginalPulls([{ number: 1, title: "Old remote's pull request" }]);
    await Promise.all([staleDetection, stalePullList]);
    expect(useRepos.getState()).toMatchObject({ forge: replacement, pulls: recent });
  } finally {
    resolveOriginal(original);
    resolveOriginalPulls([]);
    await Promise.all([staleDetection, stalePullList]);
    useRepos.setState(previous);
  }
});

it("ignores an old pull list after returning to the same repository and tracks issues independently", async () => {
  const first = repo({ id: 21, path: "/tmp/first-worktree" });
  const second = repo({ id: 22, path: "/tmp/second-worktree" });
  const pullResponses: ((value: unknown) => void)[] = [];
  let resolveIssues!: (value: unknown) => void;
  invokeMock.mockImplementation(((cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "forge_pulls") return new Promise((resolve) => pullResponses.push(resolve));
    if (cmd === "forge_issues") return new Promise((resolve) => { resolveIssues = resolve; });
    return defaultInvoke(cmd, args);
  }) as never);

  useRepos.setState({ selected: first, showForge: false, prOpen: true,
    pullDiff: { number: 7, title: "Previous request", path: first.path } });
  const oldPulls = useRepos.getState().loadPulls();
  await useRepos.getState().select(second);
  expect(useRepos.getState()).toMatchObject({
    forgeLists: { pulls: { loading: false }, issues: { loading: false } }, prOpen: false, pullDiff: null,
  });
  await useRepos.getState().select(first);
  const currentPulls = useRepos.getState().loadPulls();
  const currentIssues = useRepos.getState().loadIssues();
  expect(useRepos.getState().loadIssues()).toBe(currentIssues);
  const recent = [{ number: 7, title: "Current request" }];
  pullResponses[1](recent);
  await currentPulls;
  expect(useRepos.getState()).toMatchObject({
    forgeLists: { pulls: { loading: false, loaded: true }, issues: { loading: true } }, pulls: recent,
  });

  pullResponses[0]([{ number: 7, title: "Previous request" }]);
  await oldPulls;
  expect(useRepos.getState()).toMatchObject({
    forgeLists: { pulls: { loading: false, loaded: true }, issues: { loading: true } }, pulls: recent,
  });
  resolveIssues([]);
  await currentIssues;
  expect(useRepos.getState().forgeLists.issues).toEqual({ loading: false, loaded: true, error: null });
  expect(invokeMock.mock.calls.filter(([name]) => name === "forge_issues")).toHaveLength(1);
});

it("stages preserved submodules only when Stage and Continue is chosen", async () => {
  const selected = repo();
  const confirmed = [{ path: "vendor/lib", current: "current", indexed: "indexed",
    target: "target", preserveName: "lib" }];
  const run = useRepos.getState().checkout;
  useRepos.setState({ selected, busy: null, lang: "en" });
  vi.mocked(message).mockResolvedValueOnce("Stage and Continue");
  invokeMock.mockImplementation((async (name: string, args?: Record<string, unknown>) => {
    if (name === "checkout") return args?.confirmed ? [] : confirmed;
    return defaultInvoke(name, args);
  }) as never);

  await run("main");

  expect(message).toHaveBeenCalledWith(expect.stringContaining("vendor/lib"), expect.objectContaining({
    buttons: { yes: "Stage and Continue", no: "Continue", cancel: "Cancel" },
  }));
  expect(invokeMock).toHaveBeenCalledWith("checkout", { path: selected.path, refname: "main", confirmed, stageSubmodules: true });
});

it("does not reuse a pending submodule checkout confirmation after switching away and back", async () => {
  const first = repo({ id: 21, path: "/tmp/first-worktree" });
  const second = repo({ id: 22, path: "/tmp/second-worktree" });
  const affected = [{ path: "vendor/lib", current: "current", indexed: "indexed", target: "target" }];
  let answer!: (value: boolean) => void;
  vi.mocked(ask).mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
  useRepos.setState({ selected: first, busy: null, showForge: false });
  invokeMock.mockClear();
  invokeMock.mockImplementation((async (name: string, args?: Record<string, unknown>) =>
    name === "checkout" ? affected : defaultInvoke(name, args)) as never);

  const checkout = useRepos.getState().checkout("main");
  await vi.waitFor(() => expect(answer).toBeTypeOf("function"));
  await useRepos.getState().select(second);
  await useRepos.getState().select(first);
  answer(true);
  await checkout;

  expect(invokeMock.mock.calls.filter(([name]) => name === "checkout")).toHaveLength(1);
  expect(useRepos.getState().busy).toBeNull();
});

it("updates only the resolved conflict while the WIP node remains", async () => {
  const selected = repo();
  const status = await defaultInvoke("repo_status") as import("../types/git").RepoStatus;
  const conflict = { path: "conflicted.txt", status: "UU", staged: false };
  const existing = { path: "already-staged.txt", status: "A", staged: true };
  const resolved = { path: conflict.path, status: "M", staged: true };
  useRepos.setState({
    selected,
    status: { ...status, conflicted: [conflict], staged: [existing] },
    graph: [{ sha: "wip", summary: "", author: "", time: 0, refs: [],
      column: 0, color: 0, edges: [], wip: true }],
    busy: null,
  });
  invokeMock.mockClear();
  invokeMock.mockResolvedValueOnce({ staged: [resolved], unstaged: [], untracked: [], conflicted: [] });

  await useRepos.getState().resolveConflict(conflict.path, true);

  expect(useRepos.getState().status?.staged).toEqual([existing, resolved]);
  expect(useRepos.getState().status?.conflicted).toEqual([]);
  expect(invokeMock.mock.calls.map(([command]) => command)).toEqual(["resolve_conflict"]);
});

describe("graph filter (solo / pin)", () => {
  beforeEach(() => {
    useRepos.setState({ selected: repo({ path: "/tmp/g" }), pinnedRefs: [], graphScope: "compact" });
  });

  it("compact scope walks the backend's default ref set", async () => {
    invokeMock.mockImplementation((async (cmd: string) =>
      cmd === "graph_default_refs" ? ["main", "origin/feature"] : defaultInvoke(cmd)) as never);
    await useRepos.getState().loadGraph();
    expect(useRepos.getState().graphDefaultRefs).toEqual(["main", "origin/feature"]);
    expect(invokeMock).toHaveBeenCalledWith(
      "graph_load",
      expect.objectContaining({ path: "/tmp/g", refs: ["main", "origin/feature"] }),
    );
  });

  it("setGraphScope('all') reloads walking every branch (no refs)", async () => {
    invokeMock.mockClear();
    await useRepos.getState().setGraphScope("all");
    expect(useRepos.getState().graphScope).toBe("all");
    expect(invokeMock).toHaveBeenCalledWith(
      "graph_load",
      expect.objectContaining({ path: "/tmp/g", refs: undefined }),
    );
    // graph_default_refs isn't consulted once we're walking everything.
    expect(invokeMock).not.toHaveBeenCalledWith("graph_default_refs", expect.anything());
  });

  it("soloBranch shows only that branch and passes it as the graph ref filter", async () => {
    await useRepos.getState().soloBranch("feature/x");
    expect(useRepos.getState().pinnedRefs).toEqual(["feature/x"]);
    expect(invokeMock).toHaveBeenCalledWith(
      "graph_load",
      expect.objectContaining({ path: "/tmp/g", refs: ["feature/x"] }),
    );
  });

  it("togglePin adds then removes a branch from the filter", async () => {
    await useRepos.getState().togglePin("main");
    expect(useRepos.getState().pinnedRefs).toEqual(["main"]);
    await useRepos.getState().togglePin("dev");
    expect(useRepos.getState().pinnedRefs).toEqual(["main", "dev"]);
    await useRepos.getState().togglePin("main");
    expect(useRepos.getState().pinnedRefs).toEqual(["dev"]);
  });

  it("clearGraphFilter empties the filter and reloads with no refs (all branches)", async () => {
    useRepos.setState({ pinnedRefs: ["main"] });
    invokeMock.mockClear();
    await useRepos.getState().clearGraphFilter();
    expect(useRepos.getState().pinnedRefs).toEqual([]);
    expect(invokeMock).toHaveBeenCalledWith(
      "graph_load",
      expect.objectContaining({ path: "/tmp/g", refs: undefined }),
    );
  });

  it("loadBranches drops pins for branches that no longer exist", async () => {
    useRepos.setState({ pinnedRefs: ["main", "gone"] });
    invokeMock.mockImplementation((async (cmd: string) =>
      cmd === "branch_list"
        ? { local: [{ name: "main", current: true, ahead: 0, behind: 0 }], remote: ["origin/main"] }
        : defaultInvoke(cmd)) as never);
    await useRepos.getState().loadBranches();
    expect(useRepos.getState().pinnedRefs).toEqual(["main"]);
  });
});

describe("loadBranches", () => {
  it("populates branchTree and derives the flat branch list", async () => {
    useRepos.setState({ selected: repo() });
    invokeMock.mockImplementation((async (cmd: string) =>
      cmd === "branch_list"
        ? { local: [{ name: "main", current: true, ahead: 1, behind: 0 }], remote: ["origin/main"] }
        : defaultInvoke(cmd)) as never);

    await useRepos.getState().loadBranches();

    const s = useRepos.getState();
    expect(s.branchTree.local[0].ahead).toBe(1);
    expect(s.branchTree.remote).toEqual(["origin/main"]);
    expect(s.branches).toEqual(["main"]);
  });
});

describe("closeRepo", () => {
  it("clears the selection and unwatches the repo", async () => {
    useRepos.setState({ selected: repo({ path: "/tmp/x" }), branches: ["a"] });
    await useRepos.getState().closeRepo();

    expect(invokeMock).toHaveBeenCalledWith("unwatch_repo", { path: "/tmp/x" });
    const s = useRepos.getState();
    expect(s.selected).toBeNull();
    expect(s.branches).toEqual([]);
    expect(s.branchTree).toEqual({ local: [], remote: [] });
  });

  it("no-ops with no repo open", async () => {
    await useRepos.getState().closeRepo();
    expect(invokeMock).not.toHaveBeenCalledWith("unwatch_repo", expect.anything());
  });
});

describe("applyProfile", () => {
  const prof = {
    id: 1,
    name: "Work",
    userName: "W",
    userEmail: "w@e.com",
    signingKey: "",
    signingFormat: "",
    sshKeyPath: "",
  };

  it("applies to the open repo locally (global=false)", async () => {
    useRepos.setState({ selected: repo({ path: "/tmp/x", name: "x" }) });
    await useRepos.getState().applyProfile(prof);

    expect(invokeMock).toHaveBeenCalledWith("profile_apply", {
      path: "/tmp/x",
      profile: prof,
      global: false,
    });
    expect(useRepos.getState().info).toContain("Work");
  });

  it("applies globally without an open repo", async () => {
    await useRepos.getState().applyProfile(prof, true);
    expect(invokeMock).toHaveBeenCalledWith("profile_apply", {
      path: "",
      profile: prof,
      global: true,
    });
    expect(useRepos.getState().info).toContain("global");
  });
});

describe("clone / init", () => {
  it("cloneRepo registers and selects the new repo, then closes the dialog", async () => {
    useRepos.setState({ cloneOpen: true });
    await useRepos.getState().cloneRepo("https://x/y.git", "/tmp/dest/y");

    expect(invokeMock).toHaveBeenCalledWith("clone_repo", {
      url: "https://x/y.git",
      dir: "/tmp/dest/y",
    });
    const s = useRepos.getState();
    expect(s.cloneOpen).toBe(false);
    expect(s.selected?.path).toBe("/tmp/dest/y");
  });

  it("initRepo registers and selects the new repo", async () => {
    await useRepos.getState().initRepo("/tmp/fresh");
    expect(invokeMock).toHaveBeenCalledWith("init_repo", { dir: "/tmp/fresh" });
    expect(useRepos.getState().selected?.path).toBe("/tmp/fresh");
  });
});

describe("profile CRUD", () => {
  it("saveProfile then reloads the list", async () => {
    const p = {
      id: 0,
      name: "New",
      userName: "",
      userEmail: "",
      signingKey: "",
      signingFormat: "",
      sshKeyPath: "",
    };
    await useRepos.getState().saveProfile(p);
    expect(invokeMock).toHaveBeenCalledWith("profile_save", { profile: p });
    expect(invokeMock).toHaveBeenCalledWith("profiles_list");
  });

  it("deleteProfile then reloads the list", async () => {
    await useRepos.getState().deleteProfile(5);
    expect(invokeMock).toHaveBeenCalledWith("profile_delete", { id: 5 });
    expect(invokeMock).toHaveBeenCalledWith("profiles_list");
  });
});

describe("createPull", () => {
  it("creates a PR, opens it in the browser and closes the dialog", async () => {
    useRepos.setState({ selected: repo({ path: "/tmp/x" }), prOpen: true, busy: null });
    invokeMock.mockImplementation((async (cmd: string) =>
      cmd === "forge_create_pull" ? "https://forge/pr/1" : defaultInvoke(cmd)) as never);

    await useRepos.getState().createPull("Title", "Body", "feat", "main");

    expect(invokeMock).toHaveBeenCalledWith("forge_create_pull", {
      path: "/tmp/x",
      title: "Title",
      body: "Body",
      source: "feat",
      target: "main",
    });
    expect(invokeMock).toHaveBeenCalledWith("open_external", { url: "https://forge/pr/1" });
    expect(useRepos.getState().prOpen).toBe(false);
  });

  it("keeps the active repository's PR form open when an earlier submission finishes", async () => {
    let resolveCreation!: (url: string) => void;
    const result = new Promise<string>((resolve) => { resolveCreation = resolve; });
    const first = repo({ id: 21, path: "/tmp/first-worktree" });
    const second = repo({ id: 22, path: "/tmp/second-worktree" });
    useRepos.setState({ selected: first, prOpen: true, busy: null, showForge: false });
    invokeMock.mockClear();
    invokeMock.mockImplementation((async (cmd: string, args?: Record<string, unknown>) =>
      cmd === "forge_create_pull" ? result : defaultInvoke(cmd, args)) as never);

    const submission = useRepos.getState().createPull("Title", "Body", "feat", "main");
    await useRepos.getState().select(second);
    useRepos.getState().setPrOpen(true);
    resolveCreation("https://forge/pr/1");
    await submission;

    expect(useRepos.getState()).toMatchObject({ selected: second, prOpen: true, busy: null });
    expect(invokeMock.mock.calls.map(([cmd]) => cmd)).not.toContain("open_external");
    expect(invokeMock.mock.calls.map(([cmd]) => cmd)).not.toContain("forge_pulls");
  });
});

describe("undo", () => {
  it("leaves HEAD untouched when the user declines to stash before undoing a drop", async () => {
    useRepos.setState({ selected: repo({ path: "/tmp/x" }), busy: null });
    vi.mocked(ask).mockResolvedValueOnce(false);
    invokeMock.mockImplementation((async (cmd: string) => cmd === "head_drop"
      ? { kind: "needsStash", head: "abc", reference: "refs/heads/main", target: "def" }
      : defaultInvoke(cmd)) as never);

    await useRepos.getState().undo();

    expect(ask).toHaveBeenCalledOnce();
    expect(invokeMock.mock.calls.filter(([cmd]) => cmd === "head_drop")).toHaveLength(1);
    expect(invokeMock).not.toHaveBeenCalledWith("undo", { path: "/tmp/x" });
    expect(useRepos.getState().busy).toBeNull();
  });

  it("invokes undo and surfaces the description", async () => {
    useRepos.setState({ selected: repo({ path: "/tmp/x" }) });
    invokeMock.mockImplementation((async (cmd: string) =>
      cmd === "undo" ? "Undid the last commit" : defaultInvoke(cmd)) as never);

    await useRepos.getState().undo();

    expect(invokeMock).toHaveBeenCalledWith("undo", { path: "/tmp/x" });
    expect(useRepos.getState().info).toBe("Undid the last commit");
  });
});

it("keeps loaded profiles available when saved repository assignments are malformed", async () => {
  const valid = { id: 8, name: "Work", userName: "Test", userEmail: "test@example.com",
    signingKey: "", signingFormat: "", sshKeyPath: "" };
  useRepos.setState({ profiles: [valid], profileByRepo: { "/tmp/x": valid.id }, error: null });
  invokeMock.mockImplementation((async (name: string, args?: Record<string, unknown>) => {
    if (name === "profiles_list") return [valid];
    if (name === "get_setting") return "null";
    return defaultInvoke(name, args);
  }) as never);

  await useRepos.getState().loadProfiles();

  expect(useRepos.getState().profiles).toEqual([valid]);
  expect(useRepos.getState().profileByRepo).toEqual({});
  expect(useRepos.getState().error).toContain("assignments are invalid");
});

describe("profile auto-apply per repo", () => {
  const prof = {
    id: 3,
    name: "Work",
    userName: "W",
    userEmail: "w@e.com",
    signingKey: "",
    signingFormat: "",
    sshKeyPath: "",
  };

  it("remembers the applied profile for the repo", async () => {
    useRepos.setState({ selected: repo({ path: "/tmp/x" }) });
    await useRepos.getState().applyProfile(prof);

    expect(useRepos.getState().profileByRepo["/tmp/x"]).toBe(3);
    expect(invokeMock).toHaveBeenCalledWith("set_setting", {
      key: "profile.byRepo",
      value: JSON.stringify({ "/tmp/x": 3 }),
    });
  });

  it("auto-applies the remembered profile when a repo opens", async () => {
    useRepos.setState({ profiles: [prof], profileByRepo: { "/tmp/x": 3 } });
    await useRepos.getState().select(repo({ id: 2, path: "/tmp/x", name: "x" }));

    expect(invokeMock).toHaveBeenCalledWith("profile_apply", {
      path: "/tmp/x",
      profile: prof,
      global: false,
    });
  });

  it("waits for startup profile assignments before applying the identity and reading signing settings", async () => {
    let resolveAssignments!: (value: string) => void;
    const assignments = new Promise<string>((resolve) => { resolveAssignments = resolve; });
    useRepos.setState({ profiles: [], profileByRepo: {} });
    invokeMock.mockClear();
    invokeMock.mockImplementation((async (name: string, args?: Record<string, unknown>) => {
      if (name === "profiles_list") return [prof];
      if (name === "get_setting" && args?.key === "profile.byRepo") return assignments;
      return defaultInvoke(name, args);
    }) as never);

    const loading = useRepos.getState().loadProfiles();
    const opening = useRepos.getState().select(repo({ path: "/tmp/x" }));
    await vi.waitFor(() => expect(invokeMock).toHaveBeenCalledWith("graph_load", expect.anything()));
    expect(invokeMock.mock.calls.map(([name]) => name)).not.toContain("profile_apply");
    resolveAssignments(JSON.stringify({ "/tmp/x": prof.id, "/tmp/stale": 9 }));
    await Promise.all([loading, opening]);

    expect(useRepos.getState().profileByRepo).toEqual({ "/tmp/x": prof.id });
    expect(invokeMock).toHaveBeenCalledWith("profile_apply", { path: "/tmp/x", profile: prof, global: false });
    const commands = invokeMock.mock.calls.map(([name]) => name);
    expect(commands.indexOf("signing_config")).toBeGreaterThan(commands.indexOf("profile_apply"));
  });
});

describe("drag-and-drop branch ops", () => {
  const withStatus = (branch: string) =>
    useRepos.setState({
      selected: repo({ path: "/tmp/x" }),
      status: {
        branch,
        upstream: null,
        ahead: 0,
        behind: 0,
        staged: [],
        unstaged: [],
        untracked: [],
        conflicted: [],
        mergeInProgress: false,
        rebaseInProgress: false,
        sequencer: "",
      },
    });

  it("mergeBranches merges directly when the target is already current", async () => {
    withStatus("main");
    await useRepos.getState().mergeBranches("feature", "main");
    expect(invokeMock).not.toHaveBeenCalledWith("checkout", expect.anything());
    expect(invokeMock).toHaveBeenCalledWith("merge", { path: "/tmp/x", refname: "feature" });
  });

  it("mergeBranches checks out the target branch first when it isn't current", async () => {
    withStatus("main");
    await useRepos.getState().mergeBranches("feature", "release");
    expect(invokeMock).toHaveBeenCalledWith("checkout", { path: "/tmp/x", refname: "release" });
    expect(invokeMock).toHaveBeenCalledWith("merge", { path: "/tmp/x", refname: "feature" });
  });

  it("rebaseBranchOnto checks out the branch then rebases", async () => {
    withStatus("main");
    await useRepos.getState().rebaseBranchOnto("feature", "main");
    expect(invokeMock).toHaveBeenCalledWith("checkout", { path: "/tmp/x", refname: "feature" });
    expect(invokeMock).toHaveBeenCalledWith("rebase", { path: "/tmp/x", onto: "main" });
  });

  it("resetBranchTo checks out the branch then resets", async () => {
    withStatus("main");
    await useRepos.getState().resetBranchTo("dev", "abc123", "hard");
    expect(invokeMock).toHaveBeenCalledWith("checkout", { path: "/tmp/x", refname: "dev" });
    expect(invokeMock).toHaveBeenCalledWith("reset", { path: "/tmp/x", target: "abc123", mode: "hard" });
  });

  it("bails out (no merge) if the checkout fails", async () => {
    withStatus("main");
    invokeMock.mockImplementation((async (cmd: string) => {
      if (cmd === "checkout") throw new Error("dirty working tree");
      return defaultInvoke(cmd);
    }) as never);
    await useRepos.getState().mergeBranches("feature", "release");
    expect(invokeMock).toHaveBeenCalledWith("checkout", { path: "/tmp/x", refname: "release" });
    expect(invokeMock).not.toHaveBeenCalledWith("merge", expect.anything());
  });
});

describe("ui toggles", () => {
  it("toggleReposDrawer flips and forces state", () => {
    const st = useRepos.getState();
    const start = st.reposDrawerOpen;
    st.toggleReposDrawer();
    expect(useRepos.getState().reposDrawerOpen).toBe(!start);
    st.toggleReposDrawer(true);
    expect(useRepos.getState().reposDrawerOpen).toBe(true);
  });
});

it("only retries an untrusted repository open after confirmation", async () => {
  const path = "/tmp/repo-alias";
  const trustPath = "/tmp/repo-root";
  invokeMock.mockResolvedValueOnce({ trustPath });
  vi.mocked(ask).mockResolvedValueOnce(false);
  await useRepos.getState().openRepo(path);
  expect(useRepos.getState().selected).toBeNull();
  expect(invokeMock).not.toHaveBeenCalledWith("open_repo", { path, confirmedPath: trustPath });

  invokeMock.mockResolvedValueOnce({ trustPath });
  vi.mocked(ask).mockResolvedValueOnce(true);
  await useRepos.getState().openRepo(path);
  expect(invokeMock).toHaveBeenCalledWith("open_repo", { path, confirmedPath: trustPath });
  expect(useRepos.getState().selected?.path).toBe(path);
});

it("restores the saved default coding agent when detecting agents at startup", async () => {
  const { agents, defaultAgent } = useRepos.getState();
  const detected = [{ id: "cursor", name: "Cursor", available: true, path: "/tmp/cursor" }];
  let saved: string | null = null;
  invokeMock.mockImplementation(async (command, args) => {
    if (command === "detect_agents") return detected as never;
    expect(args).toMatchObject({ key: "agent.default" });
    if (command === "set_setting") saved = (args as { value: string }).value;
    return saved as never;
  });
  try {
    await useRepos.getState().setDefaultAgent("cursor");
    expect(useRepos.getState().defaultAgent).toBe("cursor");
    useRepos.setState({ defaultAgent: "" });
    await useRepos.getState().loadAgents();
    expect(useRepos.getState()).toMatchObject({ agents: detected, defaultAgent: "cursor" });
  } finally {
    useRepos.setState({ agents, defaultAgent });
    invokeMock.mockImplementation(defaultInvoke);
  }
});
