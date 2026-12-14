import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { useRepos } from "../store/repos";
import { ConflictEditor } from "./ConflictEditor";

it("previews a per-block suggestion and stages only after the user applies and saves", async () => {
  const path = "/tmp/repo";
  const file = "example.txt";
  const original = ["unchanged start", "<<<<<<< HEAD", "ours", "||||||| base", "base",
    "=======", "theirs", ">>>>>>> feature", "unchanged end", ""].join("\r\n");
  const calls = vi.mocked(invoke);
  calls.mockImplementation((async (command: string) => {
    switch (command) {
      case "conflict_content": return original;
      case "ai_models": return ["local:latest"];
      case "ai_conflict_draft": return ["combined"];
      case "graph_load": return { rows: [], lanes: [], atEnd: true };
      default: return undefined;
    }
  }) as never);
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    busy: null,
  });
  const close = vi.fn();
  render(<ConflictEditor repoPath={path} file={file} onClose={close} />);

  fireEvent.click(await screen.findByRole("button", { name: "Draft with AI" }));
  fireEvent.click(await screen.findByRole("button", { name: "Load models" }));
  fireEvent.click(await screen.findByRole("button", { name: "Suggest resolution" }));
  const proposal = await screen.findByRole("textbox", { name: "Proposed resolution" });
  expect(proposal).toHaveValue("combined");
  expect(calls).toHaveBeenCalledWith("ai_conflict_draft", {
    model: "local:latest", block: { ours: ["ours"], base: ["base"], theirs: ["theirs"] },
  });
  fireEvent.change(proposal, { target: { value: "edited combination" } });
  fireEvent.click(screen.getByRole("button", { name: "Use draft" }));
  expect(calls.mock.calls.some(([command]) => command === "write_resolution")).toBe(false);

  fireEvent.click(screen.getByRole("button", { name: /save/i }));
  await waitFor(() => expect(close).toHaveBeenCalledOnce());
  expect(calls).toHaveBeenCalledWith("write_resolution", {
    path, file, expected: original, content: "unchanged start\r\nedited combination\r\nunchanged end\r\n",
  });
});
