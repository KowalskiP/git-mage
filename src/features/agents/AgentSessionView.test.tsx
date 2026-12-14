import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useRepos } from "../../store/repos";
import { AgentSessionView } from "./AgentSessionView";

vi.mock("./AgentTerminal", () => ({
  AgentTerminal: ({ sessionId, visible }: { sessionId: string; visible: boolean }) =>
    <div data-testid={sessionId} hidden={!visible} />,
}));

it("switches between running agents in one worktree and keeps both terminal views mounted", () => {
  const first = { id: "s1", agentId: "cursor", agentName: "Cursor", branch: "topic",
    worktreePath: "/checkout", status: "running" };
  const second = { ...first, id: "s2" };
  useRepos.setState({ sessions: [first, second, { ...first, id: "other", worktreePath: "/different" }], openSessionId: first.id });

  function CurrentSession() {
    const id = useRepos((state) => state.openSessionId);
    return id ? <AgentSessionView sessionId={id} /> : null;
  }

  render(<CurrentSession />);
  const firstTerminal = screen.getByTestId("s1");
  expect(firstTerminal).toBeVisible();
  expect(screen.getByTestId("s2")).not.toBeVisible();
  expect(screen.queryByTestId("other")).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: /Cursor 2/ }));
  expect(screen.getByTestId("s2")).toBeVisible();
  expect(screen.getByTestId("s1")).toBe(firstTerminal);
  expect(firstTerminal).not.toBeVisible();
});
