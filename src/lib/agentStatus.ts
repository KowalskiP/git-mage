export const agentStatusOptions = [
  { id: "claude", agent: "claude", windows: true },
  { id: "codex", agent: "codex", windows: true },
  { id: "opencode", agent: "opencode", windows: true },
  { id: "copilot", agent: "copilot", windows: true },
  { id: "copilotPermission", agent: "copilot", windows: true },
] as const;

export type AgentStatusOption = typeof agentStatusOptions[number]["id"];
