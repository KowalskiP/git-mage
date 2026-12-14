import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { useRepos } from "../../store/repos";
import { NewPrModal } from "../forge/NewPrModal";
import { MergeTargetStatus } from "./MergeTargetStatus";

it("persists the selected target and warns for the exact remote branch without merging", async () => {
  const path = "/tmp/worktree";
  const remote = "team/origin/main";
  useRepos.setState({
    status: {
      branch: "topic", upstream: null, ahead: 0, behind: 0, staged: [], unstaged: [], untracked: [],
      conflicted: [], mergeInProgress: false, rebaseInProgress: false, sequencer: "",
    },
    branchTree: { local: [], remote: ["team/main", remote, "team/origin/peer", "team/origin/archive/old"] },
    graph: [{ sha: "tip", summary: "Tip", author: "", time: 0, refs: [], column: 0, color: 0, edges: [], wip: false }],
  });
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "get_setting" && args && "key" in args && args.key === `conflict.team.${path}`) {
      return JSON.stringify({ emails: "peer@example.test", branches: "team/origin/**\n!team/origin/archive/**" });
    }
    if (command === "remote_merge_relation") return "diverged";
    if (command === "preview_remote_merge") return { conflicts: true, files: ["file.txt"] };
    if (command === "preview_team_merge_conflicts") {
      return [{ remote: "team/origin/peer", authors: ["peer@example.test"], files: ["file.txt"] }];
    }
    return null;
  });
  render(<MergeTargetStatus path={path} />);

  const target = screen.getByRole("combobox", { name: "Merge target" });
  await waitFor(() => expect(target).toBeEnabled());
  fireEvent.change(target, { target: { value: remote } });
  const warning = await screen.findByRole("button", { name: "Merge conflicts detected" });
  expect(screen.queryByText("Team conflicts (1)")).not.toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("set_setting", { key: `conflict.target.${path}`, value: remote });
  expect(invoke).toHaveBeenCalledWith("preview_remote_merge", { path, remote, into: "topic", automatic: true });
  fireEvent.click(warning);
  expect(useRepos.getState().remoteMergePreview).toEqual({ path, remote, into: "topic" });
  expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "merge")).toBe(false);

  vi.mocked(invoke).mockResolvedValueOnce("contained");
  act(() => useRepos.setState((state) => ({ graph: [{ ...state.graph[0], sha: "updated" }] })));
  expect(warning).toBeInTheDocument();
  expect(await screen.findByRole("status")).toHaveTextContent("No merge conflicts");
  expect(await screen.findByText("Team conflicts (1)")).toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("preview_team_merge_conflicts", {
    path, target: remote, into: "topic", team: ["peer@example.test"],
    branches: [remote, "team/origin/peer"],
  });
  expect(screen.queryByRole("button", { name: "Merge conflicts detected" })).not.toBeInTheDocument();

  act(() => useRepos.setState({ graph: [] }));
  await screen.findByRole("button", { name: "Merge conflicts detected" });

  vi.mocked(invoke).mockResolvedValueOnce("contained");
  act(() => useRepos.setState((state) => ({
    branchTree: { ...state.branchTree, remote: [...state.branchTree.remote] },
  })));
  expect(await screen.findByText("No merge conflicts")).toBeInTheDocument();

  act(() => useRepos.setState({ branchTree: { local: [], remote: [] } }));
  expect(screen.getByRole("status")).toHaveTextContent("Target branch is no longer available locally.");
  expect(target).toHaveValue(remote);
});

it("opens a pull request draft with the conflict-free target branch selected", async () => {
  const path = "/repo";
  const target = "team/origin/release/stable";
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    status: {
      branch: "topic", upstream: null, ahead: 0, behind: 0, staged: [], unstaged: [],
      untracked: [], conflicted: [], mergeInProgress: false, rebaseInProgress: false, sequencer: "",
    },
    branchTree: { local: [], remote: [target, "team/origin/topic"] },
    remotes: [
      { name: "origin", url: "https://github.com/mirror/repo" },
      { name: "team/origin", url: "https://github.com/example/repo" },
    ],
    forge: { provider: "github", remoteName: "team/origin", host: "github.com", repo: "repo", owner: "example", hasToken: true },
    prOpen: false,
  });
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "get_setting" && args && "key" in args && args.key === `conflict.target.${path}`) return target;
    if (command === "remote_merge_relation") return "contained";
    if (command === "forge_pulls") return [];
    return null;
  });

  render(<><MergeTargetStatus path={path} /><NewPrModal /></>);
  const create = await screen.findByRole("button", { name: "New pull request" });
  await act(async () => { fireEvent.click(create); });
  expect(screen.getByRole("combobox", { name: "target branch" })).toHaveValue("release/stable");
  expect(screen.getByRole("combobox", { name: "source branch" })).toHaveValue("topic");
  expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "forge_create_pull")).toBe(false);
});
