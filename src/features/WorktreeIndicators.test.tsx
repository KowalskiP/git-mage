import { act, render, screen, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { useRepos } from "../store/repos";
import type { RepoStatus } from "../types/git";
import { WorktreeIndicators } from "./WorktreeIndicators";

it("updates the active worktree from repository status without reloading neighbors", () => {
  const clean: RepoStatus = {
    branch: "main", upstream: "origin/main", ahead: 0, behind: 0,
    staged: [], unstaged: [], untracked: [], conflicted: [],
    mergeInProgress: false, rebaseInProgress: false, sequencer: "",
  };
  useRepos.setState({
    selected: { id: 1, path: "/main", name: "main", alias: null, favorite: false, lastOpened: 0 },
    status: clean,
    worktrees: [
      { path: "/main", branch: "main", head: "one", locked: false, isMain: true, ahead: 8, behind: 0, changes: 4 },
      { path: "/secondary", branch: "dev", head: "two", locked: false, isMain: false, ahead: 1, behind: 1, changes: 1 },
    ],
  });
  render(<>
    <div data-testid="active"><WorktreeIndicators path="/main" /></div>
    <div data-testid="neighbor"><WorktreeIndicators path="/secondary" /></div>
  </>);
  const active = within(screen.getByTestId("active"));
  const neighbor = within(screen.getByTestId("neighbor"));
  expect(active.queryByText("↑8")).not.toBeInTheDocument();
  expect(active.queryByRole("img", { name: "Uncommitted changes" })).not.toBeInTheDocument();
  expect(neighbor.getByText("↑1")).toBeInTheDocument();

  act(() => useRepos.setState({
    status: { ...clean, ahead: 2, behind: 3, unstaged: [{ path: "edit", staged: false, status: "M" }] },
  }));
  expect(active.getByText("↑2")).toBeInTheDocument();
  expect(active.getByText("↓3")).toBeInTheDocument();
  expect(active.getByRole("img", { name: "Uncommitted changes" })).toBeVisible();
  expect(neighbor.getByText("↑1")).toBeInTheDocument();

  act(() => useRepos.setState({ status: clean }));
  expect(active.queryByRole("img", { name: "Uncommitted changes" })).not.toBeInTheDocument();
  expect(active.queryByText("↑2")).not.toBeInTheDocument();
});
