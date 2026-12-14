import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { useRepos } from "../../store/repos";
import { AgentsPanel } from "./AgentsPanel";

it("can start a worktree from a tag with an ordinary terminal while the dock is closed", async () => {
  const original = useRepos.getState().newSession;
  const newSession = vi.fn(async () => true);
  vi.mocked(invoke).mockImplementation((async (name: string) =>
    name === "validate_agent_branch" ? "available" : undefined) as never);
  useRepos.setState({
    selected: { id: 2, path: "/tmp/example", name: "example", alias: null, favorite: false, lastOpened: 0 },
    agents: [], worktrees: [], tags: ["v1.2.3"], busy: null, showTerminal: false, newSession,
  });
  const view = render(<AgentsPanel />);
  try {
    fireEvent.click(screen.getByRole("button", { name: "Configure session" }));
    expect(screen.getByRole("combobox", { name: "Coding agent" })).toHaveValue("shell");
    fireEvent.change(screen.getByRole("combobox", { name: "Base branch or tag" }), { target: { value: "refs/tags/v1.2.3" } });
    expect((screen.getByPlaceholderText("new branch name") as HTMLInputElement).value).toMatch(/^agent-v1-2-3-/);
    fireEvent.change(screen.getByPlaceholderText("new branch name"), { target: { value: "feature" } });
    await waitFor(() => expect(screen.getByRole("button", { name: "Start" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Start" }));
    expect(newSession).toHaveBeenCalledWith("shell", "feature", "refs/tags/v1.2.3");
  } finally {
    view.unmount();
    useRepos.setState({ newSession: original });
  }
});

it("starts from HEAD with a validated generated branch and the saved default agent", async () => {
  const { selected, agents, busy, defaultAgent, newSession: original } = useRepos.getState();
  const newSession = vi.fn(async () => true);
  vi.mocked(invoke).mockImplementation((async (name: string) =>
    name === "validate_agent_branch" ? "available" : undefined) as never);
  useRepos.setState({
    selected: { id: 2, path: "/tmp/example", name: "example", alias: null, favorite: false, lastOpened: 0 },
    agents: [
      { id: "claude", name: "Claude", available: true, path: "/tmp/claude" },
      { id: "cursor", name: "Cursor", available: true, path: "/tmp/cursor" },
    ],
    defaultAgent: "cursor",
    busy: null,
    newSession,
  });
  const view = render(<AgentsPanel />);
  try {
    const button = screen.getByRole("button", { name: "Quick start agent session" });
    expect(button).toBeDisabled();
    await waitFor(() => expect(button).toBeEnabled());
    fireEvent.click(button);
    expect(newSession).toHaveBeenCalledWith("cursor", expect.stringMatching(/^agent-HEAD-/), "HEAD");
  } finally {
    view.unmount();
    useRepos.setState({ selected, agents, busy, defaultAgent, newSession: original });
  }
});

it("keeps the session filter, query and branch order when the panel reopens", async () => {
  const { selected, agentSessionView, sessions } = useRepos.getState();
  vi.mocked(invoke).mockResolvedValue(undefined);
  const session = { agentId: "shell", agentName: "Terminal" };
  useRepos.setState({
    selected: { id: 2, path: "/tmp/example", name: "example", alias: null, favorite: false, lastOpened: 0 },
    agentSessionView: { query: "", sort: "recent", filter: "all" },
    sessions: [
      { ...session, id: "s3", branch: "topic/zebra", worktreePath: "/tmp/zebra", status: "running" },
      { ...session, id: "s2", branch: "topic/apple", worktreePath: "/tmp/apple", status: "waiting" },
      { ...session, id: "s1", branch: "topic/closed", worktreePath: "/tmp/closed", status: "exited" },
    ],
  });
  let view = render(<AgentsPanel />);
  try {
    fireEvent.change(screen.getByRole("searchbox", { name: "Search branch or folder" }), { target: { value: "topic" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Sort sessions" }), { target: { value: "branch" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Filter sessions" }), { target: { value: "active" } });
    view.unmount();
    view = render(<AgentsPanel />);
    await waitFor(() => {
      expect(screen.getByRole("searchbox", { name: "Search branch or folder" })).toHaveValue("topic");
      expect(screen.getByRole("combobox", { name: "Sort sessions" })).toHaveValue("branch");
      expect(screen.getByRole("combobox", { name: "Filter sessions" })).toHaveValue("active");
      expect(Array.from(view.container.querySelectorAll(".session-branch"), (row) => row.textContent))
        .toEqual(["topic/apple", "topic/zebra"]);
    });
  } finally {
    view.unmount();
    useRepos.setState({ selected, agentSessionView, sessions });
  }
});

it("keeps an open permission request visible but disables decisions during a failed poll", async () => {
  const { selected, agentSessionView, sessions } = useRepos.getState();
  const request = { sessionId: "session", id: "request", toolName: "Bash",
    toolInput: { command: "git status" }, fingerprint: "displayed" };
  const poll = vi.fn().mockResolvedValueOnce([request]).mockRejectedValueOnce("Temporary IPC failure")
    .mockResolvedValueOnce([request]).mockResolvedValue([]);
  vi.mocked(invoke).mockImplementation((async (name: string) =>
    name === "agent_pending_permissions" ? poll() : undefined) as never);
  useRepos.setState({
    selected: { id: 2, path: "/tmp/example", name: "example", alias: null, favorite: false, lastOpened: 0 },
    agentSessionView: { query: "", sort: "recent", filter: "all" },
    sessions: [{ id: "session", agentId: "copilot", agentName: "Copilot", branch: "topic",
      worktreePath: "/tmp/example", status: "needs-input" }],
  });
  vi.useFakeTimers();
  const view = render(<AgentsPanel />);
  try {
    await act(async () => {});
    fireEvent.click(screen.getByText("Permission request · Bash"));
    const deny = screen.getByRole("button", { name: "Deny" });
    expect(deny).toBeEnabled();

    await act(async () => { await vi.advanceTimersByTimeAsync(750); });
    expect(deny).toBeVisible();
    expect(deny).toBeDisabled();
    await act(async () => { await vi.advanceTimersByTimeAsync(750); });
    expect(deny).toBeEnabled();
    await act(async () => { await vi.advanceTimersByTimeAsync(750); });
    expect(screen.queryByText("Permission request · Bash")).not.toBeInTheDocument();
  } finally {
    view.unmount();
    vi.useRealTimers();
    useRepos.setState({ selected, agentSessionView, sessions });
  }
});
