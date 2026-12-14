import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { useRepos } from "../../store/repos";
import { CommitGraph } from "./CommitGraph";

vi.mock("@tauri-apps/plugin-dialog", async (importOriginal) => ({
  ...await importOriginal<typeof import("@tauri-apps/plugin-dialog")>(),
  save: vi.fn(),
}));

it("exports the selected range from the context menu of a member commit", async () => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const path = "/tmp/worktree";
  const file = "/tmp/selected range.patch";
  const row = { author: "", time: 0, refs: [], column: 0, color: 0, edges: [], wip: false };
  const commits = ["newer", "older"];
  const bytes = [100, 105, 102, 102];
  useRepos.setState({
    selected: { id: 1, path, name: "worktree", alias: null, favorite: false, lastOpened: 0 },
    graph: [{ ...row, sha: "newer", summary: "Newer revision" }, { ...row, sha: "older", summary: "Older revision" }],
  });
  vi.mocked(invoke).mockResolvedValueOnce(bytes);
  vi.mocked(save).mockResolvedValueOnce(file);
  const view = render(<CommitGraph range={{ commits, workingTree: false, continuous: true }} />);
  try {
    fireEvent.contextMenu(screen.getByText("Older revision"));
    fireEvent.click(screen.getByRole("button", { name: "Save patch" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("write_patch_file", { path: file, patch: bytes }));
    expect(invoke).toHaveBeenCalledWith("range_patch", { path, commits, workingTree: false });
  } finally {
    view.unmount();
    vi.unstubAllGlobals();
  }
});

it("keeps the open button available for a selected worktree with a long branch name", () => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const originalOpen = useRepos.getState().openRepo;
  const openRepo = vi.fn(async () => {});
  const branch = "feature/" + "a-long-branch-name-".repeat(10);
  const head = "0000000000000000000000000000000000000001";
  useRepos.setState({
    selected: { id: 1, path: "/main", name: "main", alias: null, favorite: false, lastOpened: 0 },
    graph: [{ sha: head, summary: "Tip", author: "", time: 0, refs: [], column: 0, color: 0, edges: [], wip: false }],
    worktrees: [{ path: "/feature/local-folder", branch, head, locked: false, isMain: false, ahead: 0, behind: 0, changes: 2 }],
    openRepo,
  });
  const view = render(<CommitGraph />);
  try {
    const label = screen.getByRole("button", { name: `local-folder · on ${branch}` });
    expect(label).toHaveAttribute("title", `on ${branch} · /feature/local-folder`);
    fireEvent.click(label);
    fireEvent.click(screen.getByRole("button", { name: "Open worktree" }));
    expect(openRepo).toHaveBeenCalledWith("/feature/local-folder");
  } finally {
    view.unmount();
    useRepos.setState({ openRepo: originalOpen });
    vi.unstubAllGlobals();
  }
});

it("highlights both reviewed PR revisions until the user selects another graph row", () => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const previous = useRepos.getState();
  const row = { author: "", time: 0, refs: [], column: 0, color: 0, edges: [], wip: false };
  useRepos.setState({
    selected: { id: 1, path: "/main", name: "main", alias: null, favorite: false, lastOpened: 0 },
    graph: [{ ...row, sha: "review-head", summary: "Reviewed head" }, { ...row, sha: "review-base", summary: "Reviewed base" }],
    worktrees: [],
    selectedSha: "review-head",
    graphAtEnd: true,
    pullGraphSelection: { base: "review-base", head: "review-head" },
  });
  const view = render(<CommitGraph />);
  try {
    const head = screen.getByText("Reviewed head").closest(".commit-row")!;
    const base = screen.getByText("Reviewed base").closest(".commit-row")!;
    expect(head).toHaveClass("commit-row--active");
    expect(base).toHaveClass("commit-row--active");
    const viewport = view.container.querySelector(".graph-scroll")!;
    const scrollTo = vi.fn();
    Object.defineProperties(viewport, {
      clientHeight: { value: 26, configurable: true },
      scrollTo: { value: scrollTo },
    });
    fireEvent.click(base);
    expect(head).not.toHaveClass("commit-row--active");
    expect(base).toHaveClass("commit-row--active");
    expect(useRepos.getState().pullGraphSelection).toBeNull();
    act(() => {
      useRepos.setState({ pullGraphSelection: { base: "review-base", head: "unloaded-head" } });
    });
    expect(scrollTo).toHaveBeenCalledWith({ top: 26, behavior: "smooth" });
    expect(base).toHaveClass("commit-row--active");
    Object.defineProperty(viewport, "clientHeight", { value: 52 });
    viewport.scrollTop = 26;
    act(() => {
      useRepos.setState({ pullGraphSelection: { base: "review-base", head: "review-head" } });
    });
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 0, behavior: "smooth" });
  } finally {
    view.unmount();
    useRepos.setState(previous);
    vi.unstubAllGlobals();
  }
});

it("loads additional history until both reviewed revisions are present", async () => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const previous = useRepos.getState();
  const row = { author: "", time: 0, refs: [], column: 0, color: 0, edges: [], wip: false };
  const base = { ...row, sha: "base", summary: "Older base" };
  const unrelated = { ...row, sha: "other", summary: "Unrelated revision" };
  const loadMoreGraph = vi.fn(async () => {
    const next = useRepos.getState().graph.length === 1 ? unrelated : base;
    useRepos.setState((state) => ({ graph: [...state.graph, next] }));
  });
  vi.mocked(invoke).mockResolvedValueOnce(["base", "head"]);
  useRepos.setState({
    selected: { id: 1, path: "/main", name: "main", alias: null, favorite: false, lastOpened: 0 },
    graph: [{ ...row, sha: "head", summary: "Reviewed head" }],
    graphAtEnd: false, graphLoading: false, pinnedRefs: [], worktrees: [], loadMoreGraph,
    pullGraphSelection: { base: "base", head: "head" },
  });
  const view = render(<CommitGraph />);
  try {
    await waitFor(() => expect(useRepos.getState().graph).toContain(base));
    expect(loadMoreGraph).toHaveBeenCalledTimes(2);
  } finally {
    view.unmount();
    useRepos.setState(previous);
    vi.unstubAllGlobals();
  }
});
