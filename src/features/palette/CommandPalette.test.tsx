import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useRepos } from "../../store/repos";
import { CommandPalette } from "./CommandPalette";

it("applies a selected patch to the active repository from the keyboard", async () => {
  const path = "/tmp/current-worktree";
  const file = "/tmp/review changes.patch";
  useRepos.setState({
    selected: { id: 1, path, name: "current-worktree", alias: null, favorite: false, lastOpened: 0 },
    paletteOpen: true,
  });
  vi.mocked(open).mockResolvedValueOnce(file);
  render(<CommandPalette />);

  const input = screen.getByRole("textbox");
  fireEvent.change(input, { target: { value: "apply patch" } });
  fireEvent.keyDown(input, { key: "Enter" });

  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("apply_local_patch", { path, file }));
  await waitFor(() => expect(useRepos.getState().busy).toBeNull());
});

it("creates a patch containing only uncommitted changes from the active repository", async () => {
  const path = "/tmp/current-worktree";
  const file = "/tmp/worktree.patch";
  const bytes = [100, 105, 102, 102];
  useRepos.setState({
    selected: { id: 1, path, name: "current-worktree", alias: null, favorite: false, lastOpened: 0 },
    paletteOpen: true,
  });
  vi.mocked(invoke).mockResolvedValueOnce(bytes);
  vi.mocked(save).mockResolvedValueOnce(file);
  render(<CommandPalette />);

  const input = screen.getByRole("textbox");
  fireEvent.change(input, { target: { value: "create patch" } });
  fireEvent.keyDown(input, { key: "Enter" });

  await waitFor(() => expect(invoke).toHaveBeenCalledWith("write_patch_file", { path: file, patch: bytes }));
  expect(invoke).toHaveBeenCalledWith("range_patch", { path, commits: [], workingTree: true });
});

it("asks for the commit message before applying the chosen patch as a commit", async () => {
  const path = "/tmp/current-worktree";
  const file = "/tmp/shared.patch";
  useRepos.setState({
    selected: { id: 1, path, name: "current-worktree", alias: null, favorite: false, lastOpened: 0 },
    paletteOpen: true,
  });
  vi.mocked(open).mockResolvedValueOnce(file);
  render(<CommandPalette />);

  const query = screen.getByRole("textbox");
  fireEvent.change(query, { target: { value: "apply patch and commit" } });
  fireEvent.keyDown(query, { key: "Enter" });

  const message = screen.getByPlaceholderText("Commit message");
  fireEvent.change(message, { target: { value: "Apply shared change" } });
  fireEvent.keyDown(message, { key: "Enter" });
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("apply_local_patch", {
    path, file, message: "Apply shared change",
  }));
  await waitFor(() => expect(useRepos.getState().info).toBe("Patch applied and committed."));
  await waitFor(() => expect(useRepos.getState().busy).toBeNull());
});

it.each(["applied", "conflicted"] as const)("previews and applies Cloud Patch bytes with an %s result", async (outcome) => {
  const path = "/tmp/current-worktree";
  const link = "https://gitkraken.dev/drafts/test-patch";
  const patch = Array.from(new TextEncoder().encode("diff --git a/file b/file\n"));
  useRepos.setState({
    selected: { id: 1, path, name: "current-worktree", alias: null, favorite: false, lastOpened: 0 },
    status: {
      branch: "main", upstream: null, ahead: 0, behind: 0,
      staged: [], unstaged: [], untracked: [], conflicted: [],
      mergeInProgress: false, rebaseInProgress: false, sequencer: "",
    },
    paletteOpen: true,
    selectedSha: "previous",
    loadGraph: async () => useRepos.setState({
      graph: [{ sha: "wip", summary: "", author: "", time: 0, refs: [], column: 0, color: 0, edges: [], wip: true }],
    }),
  });
  vi.mocked(invoke).mockResolvedValueOnce({
    title: "Shared change", description: null,
    patches: [{ id: "patch-id", baseBranchName: "main", baseCommitSha: "1234567890", gitRepositoryId: "repo" }],
  }).mockResolvedValueOnce(patch).mockResolvedValueOnce(outcome);
  render(<CommandPalette />);

  const query = screen.getByRole("textbox");
  fireEvent.change(query, { target: { value: "open cloud patch" } });
  fireEvent.keyDown(query, { key: "Enter" });
  fireEvent.change(screen.getByLabelText("GitKraken patch link"), { target: { value: link } });
  fireEvent.change(screen.getByLabelText("GitKraken credential"), { target: { value: "fixture-token" } });
  fireEvent.click(screen.getByRole("button", { name: "Load Cloud Patch" }));
  fireEvent.click(await screen.findByRole("button", { name: "Preview main · 12345678" }));
  expect(await screen.findByLabelText("Cloud Patch preview")).toHaveTextContent("diff --git a/file b/file");
  expect(invoke).not.toHaveBeenCalledWith("apply_cloud_patch", expect.anything());
  fireEvent.click(screen.getByRole("checkbox", { name: "Commit after applying" }));
  fireEvent.click(screen.getByRole("button", { name: "Apply and commit" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("apply_cloud_patch", {
    path, branch: "main", patch, message: "Shared change", base: "1234567890",
  }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Open Cloud Patch" })).not.toBeInTheDocument());
  expect(useRepos.getState().busy).toBeNull();
  if (outcome === "conflicted") {
    expect(useRepos.getState().selectedSha).toBe("wip");
    expect(useRepos.getState().info).toBe("Resolve the Cloud Patch conflicts in the changes panel.");
  } else {
    expect(useRepos.getState().info).toBe("Cloud Patch applied and committed.");
  }
});

it("publishes the previewed staged patch with the selected visibility", async () => {
  const path = "/tmp/current-worktree";
  const link = "https://gitkraken.dev/drafts/published";
  useRepos.setState({
    selected: { id: 1, path, name: "current-worktree", alias: null, favorite: false, lastOpened: 0 },
    paletteOpen: true,
  });
  vi.mocked(invoke).mockResolvedValueOnce({
    text: "diff --git a/file b/file", fingerprint: "preview-hash",
  }).mockResolvedValueOnce(link);
  render(<CommandPalette />);

  const query = screen.getByRole("textbox");
  fireEvent.change(query, { target: { value: "publish staged changes as cloud patch" } });
  fireEvent.keyDown(query, { key: "Enter" });
  expect(screen.queryByRole("button", { name: "Publish Cloud Patch" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Preview changes" }));
  expect(await screen.findByLabelText("Patch to publish")).toHaveTextContent("diff --git a/file b/file");
  fireEvent.change(screen.getByLabelText("Title"), { target: { value: "Staged patch" } });
  fireEvent.change(screen.getByLabelText("GitKraken credential"), { target: { value: "fixture-token" } });
  fireEvent.change(screen.getByLabelText("Access"), { target: { value: "private" } });
  fireEvent.click(screen.getByRole("button", { name: "Publish Cloud Patch" }));
  expect(await screen.findByLabelText("Published link")).toHaveValue(link);
  expect(invoke).toHaveBeenCalledWith("publish_cloud_patch", {
    path, commit: null, fingerprint: "preview-hash", token: "fixture-token",
    publication: { title: "Staged patch", description: "", visibility: "private" },
  });
});
