import { act, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { useRepos } from "../store/repos";
import type { Hunk, RepoStatus } from "../types/git";
import { HunkView } from "./HunkView";

it("replaces a pending unstaged diff when repository status refreshes", async () => {
  const status: RepoStatus = {
    branch: "main", upstream: null, ahead: 0, behind: 0,
    staged: [], unstaged: [], untracked: [], conflicted: [],
    mergeInProgress: false, rebaseInProgress: false, sequencer: "",
  };
  const makeHunk = (line: string): Hunk => ({
    header: "@@ -1 +1 @@", lines: ["-original\r", line], patch: line,
  });
  let finishOldRequest!: (hunks: Hunk[]) => void;
  vi.mocked(invoke)
    .mockReturnValueOnce(new Promise((resolve) => { finishOldRequest = resolve; }))
    .mockResolvedValueOnce([makeHunk("+new edit\r")]);
  useRepos.setState({ status });
  render(<HunkView repoPath="/repo" file="windows.txt" staged={false} onClose={vi.fn()} />);
  await waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));

  act(() => useRepos.setState({ status: { ...status } }));
  expect(await screen.findByText("+new edit")).toBeInTheDocument();

  await act(async () => finishOldRequest([makeHunk("+old edit\r")]));
  expect(screen.queryByText("+old edit")).toBeNull();
  expect(screen.getByText("+new edit")).toBeInTheDocument();
});
