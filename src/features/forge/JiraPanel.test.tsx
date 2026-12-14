import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { useRepos } from "../../store/repos";
import { JiraPanel } from "./JiraPanel";

it("finds Jira projects by display name and prepares the issue branch", async () => {
  vi.mocked(invoke).mockImplementation((async (command: string) => {
    switch (command) {
      case "jira_connection": return { site: "https://example.atlassian.net", email: "dev@example.com" };
      case "jira_projects": return [
        { id: "1", key: "PLAT", name: "Platform" },
        { id: "2", key: "OPS", name: "Operations" },
      ];
      case "jira_issues": return {
        issues: [{ key: "OPS-32", summary: "Review workflow", description: "Preserve existing reviewers.", status: "Open", url: "https://example.atlassian.net/browse/OPS-32" }],
        nextPageToken: null,
      };
      case "graph_load": return { rows: [], lanes: [], atEnd: true };
      case "branch_list": return { local: [], remote: [] };
      default: return undefined;
    }
  }) as never);
  useRepos.setState({
    selected: { id: 1, path: "/tmp/repo", name: "repo", alias: null, favorite: false, lastOpened: 0 },
    agents: [{ id: "agent", name: "Agent", command: "agent", available: true, path: null }],
    tags: ["v1.2.3"],
  });

  render(<JiraPanel onStart={() => {}} />);
  const project = await screen.findByRole("combobox", { name: "Choose a Jira project" });
  await screen.findByRole("option", { name: "PLAT · Platform" });
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "operations" } });
  expect(screen.queryByRole("option", { name: "PLAT · Platform" })).not.toBeInTheDocument();
  fireEvent.change(project, { target: { value: "2" } });
  expect(await screen.findByText("Review workflow")).toBeVisible();
  expect(invoke).toHaveBeenCalledWith("jira_issues", { project: "2", nextPageToken: undefined });
  fireEvent.click(screen.getByRole("button", { name: "Start" }));
  expect(screen.getByDisplayValue("OPS-32")).toBeInTheDocument();
  const prompt = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Initial agent message" });
  expect(prompt.value).toContain("Preserve existing reviewers.");

  fireEvent.click(screen.getByRole("button", { name: "Create branch" }));
  const base = screen.getByRole("combobox", { name: "Base branch or tag" });
  fireEvent.change(base, { target: { value: "refs/tags/v1.2.3" } });
  fireEvent.click(within(base.closest("form")!).getByRole("button", { name: "Create branch" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("create_branch_at", {
    path: "/tmp/repo", name: "OPS-32", at: "refs/tags/v1.2.3", checkout: false,
  }));
  await waitFor(() => expect(screen.queryByRole("combobox", { name: "Base branch or tag" })).not.toBeInTheDocument());
});
