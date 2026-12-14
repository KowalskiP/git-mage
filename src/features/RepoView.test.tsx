import { act, fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { useRepos } from "../store/repos";
import type { GraphRow } from "../types/git";
import { RepoView } from "./RepoView";
import type { CommitRange } from "./graph/RangePatchPanel";

const { showDiff } = vi.hoisted(() => ({ showDiff: vi.fn() }));

vi.mock("./Toolbar", () => ({ Toolbar: () => null }));
vi.mock("./graph/CommitGraph", () => ({
  CommitGraph: ({ onRangeChange }: { onRangeChange: (range: CommitRange) => void }) =>
    <button onClick={() => onRangeChange({
      commits: ["shared", "parent"], workingTree: false, continuous: true,
    })}>Compare commits</button>,
}));
vi.mock("./DiffView", () => ({
  DiffView: ({ repoPath, file }: { repoPath: string; file: string }) => {
    showDiff(repoPath, file);
    return <div>Open diff</div>;
  },
}));

it("restores commit details after switching worktrees that share the selected commit", async () => {
  const { selected, graph, selectedSha } = useRepos.getState();
  const first = { id: 1, path: "/tmp/main", name: "main", alias: null, favorite: false, lastOpened: 0 };
  const second = { ...first, id: 2, path: "/tmp/feature", name: "feature" };
  const row: GraphRow = {
    sha: "abc", summary: "Shared commit", author: "Test", time: 0, refs: [],
    column: 0, color: 0, edges: [], wip: false,
  };
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command !== "commit_detail") return undefined as never;
    const { path, sha } = args as { path: string; sha: string };
    const file = path === first.path ? "main.txt" : "feature.txt";
    return {
      sha, summary: row.summary, author: row.author, body: "", time: 0, parents: [],
      files: [{ path: file, status: "M" }], signature: "", signer: "",
    } as never;
  });
  useRepos.setState({ selected: first, graph: [row], selectedSha: row.sha });
  const view = render(<RepoView />);
  try {
    fireEvent.click(await screen.findByText("main.txt"));
    expect(screen.getByText("Open diff")).toBeInTheDocument();

    act(() => useRepos.setState({ selected: second, graph: [row], selectedSha: row.sha }));
    expect(await screen.findByText("feature.txt")).toBeInTheDocument();
    expect(screen.queryByText("Open diff")).not.toBeInTheDocument();
    expect(showDiff).not.toHaveBeenCalledWith(second.path, "main.txt");

    act(() => useRepos.setState({ selected: first, graph: [row], selectedSha: row.sha }));
    expect(await screen.findByText("main.txt")).toBeInTheDocument();
    expect(screen.queryByText("Open diff")).not.toBeInTheDocument();
  } finally {
    view.unmount();
    useRepos.setState({ selected, graph, selectedSha });
  }
});

it("offers Abort on a clean commit view when the paused rebase cannot continue", async () => {
  const { selected, graph, selectedSha, status } = useRepos.getState();
  const repo = { id: 1, path: "/tmp/example", name: "example", alias: null, favorite: false, lastOpened: 0 };
  const row: GraphRow = {
    sha: "abc", summary: "Current commit", author: "Test", time: 0, refs: [],
    column: 0, color: 0, edges: [], wip: false,
  };
  const paused = {
    branch: "feature", upstream: null, ahead: 0, behind: 0,
    staged: [], unstaged: [], untracked: [], conflicted: [],
    mergeInProgress: false, rebaseInProgress: true, rebaseAbortOnly: true, sequencer: "",
  };
  vi.mocked(invoke).mockResolvedValue(undefined);
  useRepos.setState({ selected: repo, graph: [row], selectedSha: row.sha, status: paused });
  const view = render(<RepoView />);
  try {
    expect(screen.getByRole("button", { name: "Abort" })).toBeVisible();
    expect(screen.getByText(/Abort this rebase and start again/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Continue rebase" })).not.toBeInTheDocument();

    await act(async () => useRepos.setState({ status: { ...paused, rebaseAbortOnly: false } }));
    expect(screen.getByRole("button", { name: "Continue rebase" })).toBeEnabled();
  } finally {
    view.unmount();
    useRepos.setState({ selected, graph, selectedSha, status });
  }
});

it("keeps commit details usable when a previous tab's request finishes late", async () => {
  const first = { id: 1, path: "/tmp/first", name: "first", alias: null, favorite: false, lastOpened: 0 };
  const second = { ...first, id: 2, path: "/tmp/second", name: "second" };
  const shared: GraphRow = {
    sha: "shared", summary: "Shared commit", author: "Test", time: 0, refs: [],
    column: 0, color: 0, edges: [], wip: false,
  };
  const other = { ...shared, sha: "other", summary: "Other commit" };
  const detail = (row: GraphRow, file: string) => ({
    sha: row.sha, summary: row.summary, author: row.author, body: "", time: 0, parents: [],
    files: [{ path: file, status: "M" }], signature: "", signer: "",
  });
  let finishOldRequest!: (value: ReturnType<typeof detail>) => void;
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "range_patch") return [];
    if (command !== "commit_detail") return undefined as never;
    const { path, sha } = args as { path: string; sha: string };
    if (path === first.path) return new Promise((resolve) => { finishOldRequest = resolve; });
    return (sha === shared.sha ? detail(shared, "second-shared.txt") : detail(other, "other.txt")) as never;
  });

  useRepos.setState({ selected: first, graph: [shared], selectedSha: shared.sha });
  render(<RepoView />);
  expect(finishOldRequest).toBeTypeOf("function");

  act(() => useRepos.setState({ selected: second, graph: [shared, other], selectedSha: shared.sha }));
  expect(await screen.findByText("second-shared.txt")).toBeInTheDocument();
  await act(async () => finishOldRequest(detail(shared, "stale-first.txt")));
  expect(screen.queryByText("stale-first.txt")).not.toBeInTheDocument();
  expect(screen.getByText("second-shared.txt")).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Compare commits" }));
  expect(screen.getByRole("button", { name: "Save patch" })).toBeVisible();
  act(() => useRepos.getState().selectNode(other.sha));
  expect(await screen.findByText("other.txt")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Save patch" })).not.toBeInTheDocument();
  expect(screen.queryByText("second-shared.txt")).not.toBeInTheDocument();
});
