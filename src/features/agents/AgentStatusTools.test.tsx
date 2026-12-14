import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { useRepos } from "../../store/repos";
import { AgentStatusTools } from "./AgentStatusTools";

it("persists status changes and links to the same controls in Preferences", async () => {
  const values = new Map<string, string>([["agent.status.copilot", "1"]]);
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    const { key, value } = args as { key: string; value: string };
    if (command === "get_setting") return values.get(key) as never;
    values.set(key, value);
    return undefined as never;
  });
  const original = useRepos.getState();
  useRepos.setState({
    agents: [{ id: "copilot", name: "Copilot CLI", command: "copilot", available: true, path: null }],
    settingsOpen: false,
    agentStatusOptions: {}, agentStatusPending: false, agentStatusError: "",
  });
  const panel = render(
    <>
      <AgentStatusTools compact />
      <section aria-label="Preferences"><AgentStatusTools /></section>
    </>,
  );
  try {
    expect(screen.getByText("Status plugins")).toHaveAttribute("title", "Detected agents that support live status: 1");
    fireEvent.click(screen.getByText("Status plugins"));
    const [status, preferencesStatus] = screen.getAllByRole("checkbox", { name: "Copilot CLI live status" });
    await waitFor(() => expect(status).toBeChecked());
    fireEvent.click(status);
    await waitFor(() => expect(status).not.toBeChecked());
    expect(values.get("agent.status.copilot")).toBe("0");
    fireEvent.click(screen.getByRole("button", { name: "External Tools" }));
    expect(useRepos.getState().settingsSection).toBe("externalTools");
    expect(preferencesStatus).not.toBeChecked();
    const settings = within(screen.getByRole("region", { name: "Preferences" }));
    fireEvent.click(settings.getByRole("checkbox", { name: "Copilot CLI live status" }));
    await waitFor(() => expect(status).toBeChecked());
    expect(values.get("agent.status.copilot")).toBe("1");
    expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === "get_setting")).toHaveLength(5);
  } finally {
    panel.unmount();
    useRepos.setState({
      agents: original.agents, settingsOpen: original.settingsOpen, settingsSection: original.settingsSection,
      agentStatusOptions: original.agentStatusOptions, agentStatusPending: original.agentStatusPending,
      agentStatusError: original.agentStatusError,
    });
  }
});
