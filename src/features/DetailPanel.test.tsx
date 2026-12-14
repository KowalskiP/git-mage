import { fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { useRepos } from "../store/repos";
import { DetailPanel } from "./DetailPanel";

it("returns focus to the commit message and closes the AI controls after taking a long draft", async () => {
  const draft = "Describe the change\n\n" + "Additional details\n".repeat(40);
  useRepos.setState({
    selected: { id: 1, path: "/repo", name: "repo", alias: null, favorite: false, lastOpened: 0 },
    selectedSha: "wip",
    graph: [{ sha: "wip", summary: "", author: "", time: 0, refs: [], column: 0, color: 0, edges: [], wip: true }],
    busy: null,
    status: {
      branch: "topic", upstream: null, ahead: 0, behind: 0,
      staged: [{ path: "file.txt", status: "M", staged: true }],
      unstaged: [], untracked: [], conflicted: [], mergeInProgress: false, rebaseInProgress: false, sequencer: "",
    },
  });
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === "ai_models") return ["test:latest"];
    if (command === "ai_commit_draft") return draft;
    return null;
  });

  render(<DetailPanel onOpenFile={vi.fn()} onOpenConflict={vi.fn()} selectedFile={null} />);
  const commit = screen.getByRole("button", { name: "Commit 1 file" });
  expect(commit).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Draft with AI" }));
  fireEvent.click(screen.getByRole("button", { name: "Load models" }));
  fireEvent.click(await screen.findByRole("button", { name: "Generate draft" }));
  fireEvent.click(await screen.findByRole("button", { name: "Use draft" }));

  const message = screen.getByPlaceholderText("Commit message");
  expect(message).toHaveValue(draft);
  expect(message).toHaveFocus();
  expect(screen.queryByRole("combobox", { name: "AI model" })).not.toBeInTheDocument();
  expect(commit).toBeEnabled();
  expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "commit")).toBe(false);
});
