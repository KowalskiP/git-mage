import { fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { CloudPatchModal } from "./CloudPatchModal";
import { useRepos } from "../../store/repos";

it("opens a Cloud Patch shared with the signed-in user from the list", async () => {
  vi.mocked(invoke)
    .mockResolvedValueOnce([{ id: "shared-patch", title: "Shared change", role: "viewer" }])
    .mockResolvedValueOnce({ title: "Shared change", description: null, patches: [] });
  render(<CloudPatchModal path="/test/repository" branch="main" onClose={vi.fn()} />);
  fireEvent.change(screen.getByLabelText("GitKraken credential"), { target: { value: "fixture-token" } });
  fireEvent.click(screen.getByRole("button", { name: "Browse Cloud Patches" }));

  expect(await screen.findByText("Shared · viewer")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Shared change" }));
  expect(await screen.findByRole("heading", { name: "Shared change" })).toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("read_cloud_patch_draft", {
    link: "https://gitkraken.dev/drafts/shared-patch",
    token: "fixture-token",
  });
});

it("keeps the preview and requires a separate checkout before applying to another branch", async () => {
  const path = "/test/repository";
  const status = {
    branch: "main", upstream: null, ahead: 0, behind: 0,
    staged: [], unstaged: [], untracked: [], conflicted: [],
    mergeInProgress: false, rebaseInProgress: false, sequencer: "",
  };
  const checkout = vi.fn(async () => useRepos.setState({ status: { ...status, branch: "feature" } }));
  const originalCheckout = useRepos.getState().checkout;
  useRepos.setState({
    selected: { id: 1, path, name: "repository", alias: null, favorite: false, lastOpened: 0 },
    status, branches: ["main", "feature"], checkout,
  });
  vi.mocked(invoke)
    .mockResolvedValueOnce({
      title: "Shared change", description: null,
      patches: [{ id: "patch-id", baseBranchName: "main", baseCommitSha: "1234567890", gitRepositoryId: "repo" }],
    })
    .mockResolvedValueOnce(Array.from(new TextEncoder().encode("diff --git a/file b/file\n")));
  try {
    render(<CloudPatchModal path={path} branch="main" onClose={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("GitKraken patch link"), {
      target: { value: "https://gitkraken.dev/drafts/shared-patch" },
    });
    fireEvent.change(screen.getByLabelText("GitKraken credential"), { target: { value: "fixture-token" } });
    fireEvent.click(screen.getByRole("button", { name: "Load Cloud Patch" }));
    fireEvent.click(await screen.findByRole("button", { name: "Preview main · 12345678" }));
    fireEvent.change(await screen.findByLabelText("Target branch"), { target: { value: "feature" } });
    expect(screen.getByRole("button", { name: "Apply patch" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Switch to feature" }));
    expect(checkout).toHaveBeenCalledWith("feature");
    expect(await screen.findByLabelText("Cloud Patch preview")).toHaveTextContent("diff --git a/file b/file");
    expect(invoke).not.toHaveBeenCalledWith("apply_cloud_patch", expect.anything());
  } finally {
    useRepos.setState({ checkout: originalCheckout });
  }
});
