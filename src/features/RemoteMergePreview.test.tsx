import { act, fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { useRepos } from "../store/repos";
import type { RepoStatus } from "../types/git";
import { RemoteMergePreview } from "./RemoteMergePreview";
import { remoteMergeItems } from "./remoteMergeItems";

it.each([
  ["merge", "Merge target branch"],
  ["rebase", "Rebase onto target branch"],
] as const)("previews the conflict before running the selected %s", async (action, label) => {
  const branch = "main";
  const path = "/repo";
  const remote = "team/origin/topic";
  const merge = vi.fn(async () => {});
  const rebase = vi.fn(async () => {});
  const status: RepoStatus = {
    branch, upstream: null, ahead: 0, behind: 0, staged: [], unstaged: [],
    untracked: [], conflicted: [], mergeInProgress: false, rebaseInProgress: false, sequencer: "",
  };
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    status, remoteMergePreview: null, merge, rebase,
  });
  vi.mocked(invoke).mockImplementation((async (name: string) => {
    if (name === "remote_merge_relation") return "diverged";
    if (name === "preview_remote_merge") return { conflicts: true, files: ["file [1].txt"] };
  }) as never);

  render(<RemoteMergePreview />);
  const items = await remoteMergeItems(path, remote, branch);
  act(() => items.find(({ label }) => label === "Check for merge conflicts")?.onClick());

  expect(await screen.findByText("file [1].txt")).toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("preview_remote_merge", { path, remote, into: branch });
  expect(merge).not.toHaveBeenCalled();
  expect(rebase).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: label }));
  expect(action === "merge" ? merge : rebase).toHaveBeenCalledWith(`refs/remotes/${remote}`);
  expect(action === "merge" ? rebase : merge).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("copies the displayed branch names and conflict paths", async () => {
  const path = "/repo";
  const remote = "team/origin/main";
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    status: {
      branch: "topic", upstream: null, ahead: 0, behind: 0, staged: [], unstaged: [],
      untracked: [], conflicted: [], mergeInProgress: false, rebaseInProgress: false, sequencer: "",
    },
    remoteMergePreview: { path, remote, into: "topic" },
  });
  vi.mocked(invoke).mockResolvedValueOnce({ conflicts: true, files: ["file [1].txt", "nested/another.txt"] });
  const writeText = vi.fn(async () => {});
  vi.stubGlobal("navigator", Object.create(navigator, { clipboard: { value: { writeText } } }));
  const view = render(<RemoteMergePreview />);
  try {
    fireEvent.click(await screen.findByRole("button", { name: "Copy conflict summary" }));
    expect(await screen.findByText("Conflict summary copied.")).toBeInTheDocument();
    expect(writeText).toHaveBeenCalledWith(
      `${remote} → topic\nGit found conflicts between the committed branch tips.\nfile [1].txt\nnested/another.txt`,
    );
  } finally {
    view.unmount();
    vi.unstubAllGlobals();
  }
});

it("previews the conflicting branch patch before allowing publication", async () => {
  const path = "/repo";
  const remote = "team/origin/main";
  const branch = "topic";
  const teamTarget = "team/origin/integration";
  const push = vi.fn(async () => {});
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    status: {
      branch, upstream: null, ahead: 1, behind: 0, staged: [], unstaged: [],
      untracked: [], conflicted: [], mergeInProgress: false, rebaseInProgress: false, sequencer: "",
    },
    remoteMergePreview: { path, remote, into: branch, teamTarget }, push,
  });
  vi.mocked(invoke)
    .mockResolvedValueOnce({ conflicts: true, files: ["message.txt"] })
    .mockResolvedValueOnce({ text: "+topic change", fingerprint: "preview-fingerprint" });

  render(<RemoteMergePreview />);
  fireEvent.click(await screen.findByRole("button", { name: "Publish branch as Cloud Patch" }));
  fireEvent.click(screen.getByRole("button", { name: "Preview changes" }));
  expect(await screen.findByLabelText("Patch to publish")).toHaveTextContent("+topic change");
  expect(invoke).toHaveBeenLastCalledWith("preview_cloud_patch", {
    path, commit: null, mergeTarget: { branch, remote: teamTarget },
  });
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(push).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Push branch" }));
  expect(push).toHaveBeenCalledOnce();
});

it("requires a fresh preview after remote branches refresh while the dialog is open", async () => {
  const path = "/repo";
  const remote = "origin/main";
  const branch = "topic";
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    status: {
      branch, upstream: null, ahead: 0, behind: 0, staged: [], unstaged: [],
      untracked: [], conflicted: [], mergeInProgress: false, rebaseInProgress: false, sequencer: "",
    },
    remoteMergePreview: { path, remote, into: branch },
    branchTree: { local: [], remote: [remote] },
  });
  let finishRefresh!: (preview: { conflicts: boolean; files: string[] }) => void;
  vi.mocked(invoke)
    .mockResolvedValueOnce({ conflicts: true, files: ["old.txt"] })
    .mockImplementationOnce(() => new Promise((resolve) => { finishRefresh = resolve; }));

  render(<RemoteMergePreview />);
  expect(await screen.findByText("old.txt")).toBeInTheDocument();
  act(() => useRepos.setState({ branchTree: { local: [], remote: [remote] } }));
  expect(screen.queryByText("old.txt")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Merge target branch" })).not.toBeInTheDocument();
  await act(async () => finishRefresh({ conflicts: true, files: ["new.txt"] }));
  expect(screen.getByText("new.txt")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Merge target branch" })).toBeEnabled();
});
