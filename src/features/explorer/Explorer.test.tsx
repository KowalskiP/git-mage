import { describe, it, expect, beforeEach, vi } from "vitest";
import { act, render, screen, fireEvent, waitFor, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { useRepos } from "../../store/repos";
import { Explorer } from "./Explorer";
import type { BranchList, LocalBranch, RepoMeta } from "../../types/git";

const invokeMock = vi.mocked(invoke);

const repo: RepoMeta = {
  id: 1,
  path: "/tmp/r",
  name: "r",
  alias: null,
  favorite: false,
  lastOpened: 0,
};

function seed(local: LocalBranch[], remote: string[] = []) {
  const branchTree: BranchList = { local, remote };
  useRepos.setState({
    selected: repo,
    branchTree,
    branches: local.map((b) => b.name),
    status: {
      branch: local.find((b) => b.current)?.name ?? null,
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
}

beforeEach(() => {
  invokeMock.mockImplementation((async (command: string) =>
    command === "submodule_list" ? [] : undefined) as never);
});

describe("Explorer", () => {
  it("finds remote branches by their remote prefix and restores local results when cleared", () => {
    seed([{ name: "local-only", current: true, ahead: 0, behind: 0 }],
      ["team/main", "team/origin/main"]);
    useRepos.setState({ remotes: [
      { name: "team", url: "https://example.test/team" },
      { name: "team/origin", url: "https://example.test/upstream" },
    ] });
    render(<Explorer />);
    const search = screen.getByRole("searchbox", { name: "Search branches…" });
    for (const query of ["team/origin/main", "TEAM/ORIGIN:main"]) {
      fireEvent.change(search, { target: { value: query } });
      expect(screen.getByTitle("team/origin/main")).toBeVisible();
      expect(screen.queryByTitle("team/main")).not.toBeInTheDocument();
      expect(screen.queryByTitle("local-only")).not.toBeInTheDocument();
    }
    fireEvent.change(search, { target: { value: "" } });
    expect(screen.getByTitle("local-only")).toBeVisible();
  });

  it("loads issues on expansion and starts an agent from a tag in the side panel", async () => {
    seed([{ name: "main", current: true, ahead: 0, behind: 0 }]);
    const newSession = vi.fn(async () => true);
    useRepos.setState({
      forge: { provider: "github", host: "github.com", repo: "r", owner: "owner", hasToken: true },
      tags: ["v2.0.0"],
      agents: [{ id: "cursor", name: "Cursor", available: true, path: null }],
      newSession,
    });
    invokeMock.mockImplementation((async (command: string) => {
      if (command === "forge_pulls") return [];
      if (command === "forge_issues") return [{
        number: 42, title: "Keep release history", description: "Use the tagged baseline.",
        url: "https://github.com/owner/r/issues/42", state: "open", author: "dev", comments: 0,
      }];
      if (command === "validate_agent_branch") return "available";
      return undefined;
    }) as never);

    render(<Explorer />);
    expect(invokeMock).not.toHaveBeenCalledWith("forge_issues", expect.anything());
    fireEvent.click(screen.getByText("Issues"));
    expect(await screen.findByRole("button", { name: "#42 Keep release history" })).toBeVisible();
    expect(invokeMock).toHaveBeenCalledWith("forge_issues", { path: repo.path });
    fireEvent.click(screen.getByRole("button", { name: "Start" }));
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.change(dialog.getByRole("combobox", { name: "Base branch or tag" }), {
      target: { value: "refs/tags/v2.0.0" },
    });
    const start = await dialog.findByRole("button", { name: "Start" });
    expect(start).toBeEnabled();
    fireEvent.click(start);
    expect(newSession).toHaveBeenCalledWith("cursor", "issue-42", "refs/tags/v2.0.0",
      expect.stringContaining("Use the tagged baseline."));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("creates a worktree from a selected tag and shows the full ref name", async () => {
    seed([{ name: "main", current: true, ahead: 0, behind: 0 }]);
    const tag = "release/2026/long-version-name";
    const original = useRepos.getState().addWorktree;
    const create = vi.fn(async () => {});
    useRepos.setState({ tags: [tag], addWorktree: create });
    try {
      await act(async () => { render(<Explorer />); });
      fireEvent.click(screen.getByRole("button", { name: "New worktree" }));
      fireEvent.change(screen.getByPlaceholderText("New branch name"), { target: { value: "maintenance" } });
      const base = screen.getByRole("combobox", { name: "Worktree start ref" });
      fireEvent.change(base, { target: { value: `refs/tags/${tag}` } });
      expect(base).toHaveAttribute("title", tag);
      fireEvent.click(screen.getByRole("button", { name: "Create" }));
      await waitFor(() => expect(create).toHaveBeenCalledWith("maintenance", true, `refs/tags/${tag}`));
    } finally {
      act(() => useRepos.setState({ addWorktree: original }));
    }
  });

  it("rebases the full stack from a branch menu and opens the PR without pushing", async () => {
    seed([
      { name: "main", current: true, ahead: 0, behind: 0 },
      { name: "lower", current: false, ahead: 0, behind: 0 },
      { name: "upper", current: false, ahead: 0, behind: 0 },
    ]);
    const status = useRepos.getState().status;
    const branchTree = useRepos.getState().branchTree;
    const basePull = {
      title: "Lower", number: 10, source: "lower", target: "main", headSha: "lower-head",
      headRepository: "owner/repo", baseRepository: "owner/repo", state: "open",
      draft: false, url: "", author: "", updated: "",
    };
    const upper = { ...basePull, title: "Upper", source: "upper", target: "lower", number: 11, headSha: "upper-head" };
    useRepos.setState({
      forge: { provider: "github", host: "github.com", repo: "repo", owner: "owner", hasToken: true },
      pulls: [basePull, upper], busy: null,
    });
    invokeMock.mockImplementation((async (name: string) => {
      if (name === "rebase_stack") return true;
      if (name === "repo_status") return status;
      if (name === "branch_list") return branchTree;
      if (name === "graph_load") return { rows: [], lanes: [], atEnd: true };
    }) as never);

    render(<Explorer />);
    fireEvent.contextMenu(screen.getByText("upper"));
    fireEvent.click(screen.getByRole("button", { name: "Rebase all branches in PR stack" }));
    await waitFor(() => expect(useRepos.getState().busy).toBeNull());
    expect(invokeMock).toHaveBeenCalledWith("rebase_stack", {
      path: repo.path, base: "main", branches: ["lower", "upper"],
      parents: ["main", "lower"], pulls: [10, 11], remoteHeads: ["lower-head", "upper-head"],
    });
    expect(useRepos.getState().pullDiff).toEqual({ path: repo.path, number: 11, title: "Upper" });
    expect(invokeMock.mock.calls.some(([name]) => name === "push_stack")).toBe(false);
  });

  it("finds worktrees by branch or by their different folder name", () => {
    seed([{ name: "main", current: true, ahead: 0, behind: 0 }]);
    useRepos.setState({ worktrees: [
      { path: "/tmp/r", branch: "main", head: "aaaa", isMain: true, locked: false, ahead: 0, behind: 0, changes: 0 },
      { path: "/tmp/review-folder", branch: "feature/login", head: "bbbb", isMain: false, locked: false, ahead: 0, behind: 0, changes: 0 },
    ] });
    render(<Explorer />);
    fireEvent.click(screen.getByText("WORKTREES"));
    const search = screen.getByRole("searchbox", { name: "Search branch or folder" });
    for (const value of ["LOGIN", "review-folder"]) {
      fireEvent.change(search, { target: { value } });
      expect(screen.getByRole("button", { name: "feature/login" })).toBeVisible();
      expect(screen.getByText("review-folder")).toBeVisible();
      expect(screen.queryByRole("button", { name: "main" })).not.toBeInTheDocument();
    }
  });

  it("starts a second agent in the worktree selected from its context menu", async () => {
    seed([{ name: "main", current: true, ahead: 0, behind: 0 }]);
    const path = "/tmp/review-folder";
    const running = {
      id: "s1", agentId: "cursor", agentName: "Cursor", branch: "feature/login",
      worktreePath: path, status: "running",
    };
    const additional = { ...running, id: "s2", agentId: "claude", agentName: "Claude" };
    useRepos.setState({
      worktrees: [{ path, branch: "feature/login", head: "bbbb", isMain: false, locked: false,
        ahead: 0, behind: 0, changes: 0 }],
      sessions: [running],
      agents: [
        { id: "cursor", name: "Cursor", available: true, path: null },
        { id: "claude", name: "Claude", available: true, path: null },
      ],
    });
    invokeMock.mockImplementation((async (name: string) => {
      if (name === "agent_session_in_worktree") return additional;
      if (name === "agent_sessions") return [running, additional];
      return undefined;
    }) as never);

    render(<Explorer />);
    fireEvent.click(screen.getByText("WORKTREES"));
    fireEvent.contextMenu(screen.getByRole("button", { name: "feature/login" }));
    fireEvent.click(screen.getByRole("button", { name: "Start agent here" }));
    fireEvent.change(screen.getByRole("combobox", { name: "Coding agent" }), { target: { value: "claude" } });
    fireEvent.click(screen.getByRole("button", { name: "Start agent here" }));

    await waitFor(() => expect(screen.queryByRole("combobox", { name: "Coding agent" })).not.toBeInTheDocument());
    expect(invokeMock).toHaveBeenCalledWith("agent_session_in_worktree", {
      path: repo.path, worktreePath: path, agentId: "claude",
    });
    expect(useRepos.getState().sessions).toEqual([running, additional]);
    expect(useRepos.getState().openSessionId).toBe(additional.id);
  });

  it("renders local branches grouped into folders with ahead/behind", () => {
    seed([
      { name: "main", current: true, ahead: 2, behind: 0 },
      { name: "feature/login", current: false, ahead: 0, behind: 1 },
    ]);
    const { container } = render(<Explorer />);

    // "main" appears in the header and as a branch leaf — assert the leaf exists.
    const names = [...container.querySelectorAll(".exp-branch__name")].map((n) => n.textContent);
    expect(names).toContain("main");
    expect(names).toContain("login");
    expect(screen.getByText("feature")).toBeInTheDocument(); // folder
    expect(screen.getByText("↑2")).toBeInTheDocument();
    expect(screen.getByText("↓1")).toBeInTheDocument();
  });

  it("checks out a branch on double-click (non-current only)", async () => {
    seed([
      { name: "main", current: true, ahead: 0, behind: 0 },
      { name: "dev", current: false, ahead: 0, behind: 0 },
    ]);
    render(<Explorer />);

    fireEvent.doubleClick(screen.getByText("dev"));

    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith("checkout", { path: "/tmp/r", refname: "dev" }),
    );
  });

  it("does not check out the current branch on double-click", () => {
    seed([{ name: "main", current: true, ahead: 0, behind: 0 }]);
    const { container } = render(<Explorer />);

    const row = container.querySelector(".exp-branch")!;
    fireEvent.doubleClick(row);
    expect(invokeMock).not.toHaveBeenCalledWith("checkout", expect.anything());
  });

  it("closes the repo via the header ✕", async () => {
    seed([{ name: "main", current: true, ahead: 0, behind: 0 }]);
    function Harness() {
      const sel = useRepos((s) => s.selected);
      return sel ? <Explorer /> : <div>empty-state</div>;
    }
    render(<Harness />);

    fireEvent.click(screen.getByLabelText("Close repository"));

    await waitFor(() => expect(screen.getByText("empty-state")).toBeInTheDocument());
    expect(invokeMock).toHaveBeenCalledWith("unwatch_repo", { path: "/tmp/r" });
    expect(useRepos.getState().selected).toBeNull();
  });
});
