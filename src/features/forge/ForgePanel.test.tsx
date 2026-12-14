import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { useRepos } from "../../store/repos";
import { ForgePanel } from "./ForgePanel";

it("keeps the configured Enterprise HTTPS port when saving a token for an SSH remote", async () => {
  const path = "/tmp/worktree";
  const host = "git.example.test:8443";
  useRepos.setState({
    selected: { id: 1, path, name: "worktree", alias: null, favorite: false, lastOpened: 0 },
    showForge: true,
    forge: { provider: "", host: "git.example.test", owner: "", repo: "", hasToken: false },
  });
  vi.mocked(invoke).mockImplementation((async (command: string) => {
    if (command === "forge_detect") return { provider: "github", host, owner: "org", repo: "repo", hasToken: true };
    if (command === "forge_pulls" || command === "forge_issues") return [];
  }) as never);
  render(<ForgePanel />);

  const server = screen.getByRole("textbox", { name: "GitHub Enterprise host and optional HTTPS port" });
  expect(server).toHaveValue("git.example.test");
  fireEvent.change(server, { target: { value: host } });
  const token = screen.getByPlaceholderText("GitHub Enterprise access token");
  fireEvent.change(token, { target: { value: "test-token" } });
  fireEvent.keyDown(token, { key: "Enter" });

  await waitFor(() => expect(invoke).toHaveBeenCalledWith("forge_set_token", {
    path, provider: "github", host, token: "test-token",
  }));
  await waitFor(() => expect(useRepos.getState().forge).toMatchObject({ host, hasToken: true }));
  expect(screen.queryByPlaceholderText("GitHub Enterprise access token")).not.toBeInTheDocument();
});
