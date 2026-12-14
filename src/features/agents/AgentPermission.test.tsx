import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { AgentPermission } from "./AgentPermission";

it("sends a decision only after an explicit click and includes the displayed request fingerprint", async () => {
  const mockedInvoke = vi.mocked(invoke);
  mockedInvoke.mockReset();
  mockedInvoke.mockResolvedValue(undefined);
  render(<AgentPermission request={{
    sessionId: "session", id: "request", toolName: "Bash",
    toolInput: { command: "git status" }, fingerprint: "displayed",
  }} />);
  expect(mockedInvoke).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("Permission request · Bash"));
  expect(screen.getByText(/git status/)).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Deny" }));
  await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith("agent_respond_permission", {
    sessionId: "session", requestId: "request", fingerprint: "displayed", decision: "deny",
  }));
});

it("opens the native Copilot prompt without submitting a permission decision", () => {
  const mockedInvoke = vi.mocked(invoke);
  mockedInvoke.mockReset();
  const openTerminal = vi.fn();
  render(<AgentPermission request={{
    sessionId: "copilot", id: "copilot-notice", toolName: "Copilot CLI",
    toolInput: "Approve reading the workspace?", fingerprint: null,
  }} openTerminal={openTerminal} />);
  fireEvent.click(screen.getByText("Agent prompt · Copilot CLI"));
  expect(screen.getByText("Approve reading the workspace?")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Open prompt in terminal" }));
  expect(openTerminal).toHaveBeenCalledOnce();
  expect(mockedInvoke).not.toHaveBeenCalled();
});

it("allows an explicit retry after a decision fails and locks the buttons after success", async () => {
  const mockedInvoke = vi.mocked(invoke);
  mockedInvoke.mockReset();
  mockedInvoke.mockRejectedValueOnce("Could not save the decision").mockResolvedValueOnce(undefined);
  render(<AgentPermission request={{
    sessionId: "session", id: "request", toolName: "Bash",
    toolInput: { command: "git status" }, fingerprint: "displayed",
  }} />);
  fireEvent.click(screen.getByText("Permission request · Bash"));
  const deny = screen.getByRole("button", { name: "Deny" });
  fireEvent.click(deny);
  expect(deny).toBeDisabled();
  expect(await screen.findByRole("alert")).toHaveTextContent("Could not save the decision");
  expect(deny).toBeEnabled();
  expect(mockedInvoke).toHaveBeenCalledTimes(1);

  fireEvent.click(deny);
  await waitFor(() => expect(mockedInvoke).toHaveBeenCalledTimes(2));
  expect(deny).toBeDisabled();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});
