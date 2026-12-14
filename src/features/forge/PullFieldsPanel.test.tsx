import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { PullFieldsPanel } from "./PullFieldsPanel";

it("clears the previous pull request's fields while loading a different request", async () => {
  vi.mocked(invoke).mockImplementation((async (command: string, args?: { number?: number }) => {
    if (command !== "forge_pull_fields") return [];
    if (args?.number === 43) return new Promise(() => {});
    return {
      reviewers: [{ id: "ada", label: "ada" }],
      reviewerTeams: [], assignees: [], labels: [], milestone: null,
    };
  }) as never);
  const { rerender } = render(<PullFieldsPanel path="/tmp/repo" number={42} />);
  expect(await screen.findByText("ada")).toBeVisible();
  await act(async () => rerender(<PullFieldsPanel path="/tmp/repo" number={43} />));
  expect(screen.queryByText("ada")).not.toBeInTheDocument();
  expect(screen.getByRole("status")).toBeVisible();
});

it("keeps current reviewers visible, retries failed options and ends loading for empty lists", async () => {
  const reviewers = vi.fn().mockRejectedValueOnce(new Error("Missing collaborator access"))
    .mockResolvedValueOnce([{ id: "zoe", label: "Zoe" }]);
  vi.mocked(invoke).mockImplementation((async (command: string, args?: { field?: string }) => {
    if (command === "forge_pull_fields") {
      return {
        reviewers: [{ id: "ada", label: "ada" }],
        reviewerTeams: [], assignees: [], labels: [], milestone: null,
      };
    }
    if (args?.field === "reviewers") return reviewers();
    return [];
  }) as never);

  render(<PullFieldsPanel path="/tmp/repo" number={42} />);
  expect(await screen.findByText("ada")).toBeVisible();
  expect(await screen.findByRole("alert")).toHaveTextContent("Missing collaborator access");
  fireEvent.click(screen.getByRole("button", { name: "Retry loading options" }));
  expect(await screen.findByRole("option", { name: "Zoe" })).toBeInTheDocument();
  expect(screen.getByText("ada")).toBeVisible();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  fireEvent.change(screen.getByRole("combobox", { name: "Pull request details" }), {
    target: { value: "labels" },
  });
  await waitFor(() => expect(screen.getByRole("combobox", { name: "Available options" })).toBeDisabled());
  expect(await screen.findByText("No available options")).toBeInTheDocument();
});

it("filters paginated people and keeps the selected candidate across searches", async () => {
  vi.mocked(invoke).mockImplementation((async (command: string) => {
    if (command === "forge_pull_fields") return {
      reviewers: [{ id: "ada", label: "Ada" }],
      reviewerTeams: [], assignees: [], labels: [], milestone: null,
    };
    if (command === "forge_pull_field_options") return [
      { id: "ADA", label: "ADA" },
      { id: "zoe", label: "Zoe" },
      { id: "ZOE", label: "ZOE" },
      { id: "sam", label: "Sam" },
    ];
  }) as never);

  render(<PullFieldsPanel path="/tmp/repo" number={42} />);
  const search = await screen.findByRole("searchbox", { name: "Search people" });
  expect(screen.queryByRole("option", { name: "ADA" })).not.toBeInTheDocument();
  expect(screen.getAllByRole("option", { name: /zoe/i })).toHaveLength(1);
  fireEvent.change(search, { target: { value: "absent" } });
  expect(screen.getByText("No matching people")).toBeInTheDocument();
  fireEvent.change(search, { target: { value: "zoe" } });
  expect(screen.queryByRole("option", { name: "Sam" })).not.toBeInTheDocument();
  const select = screen.getByRole("combobox", { name: "Available options" });
  fireEvent.change(select, { target: { value: "zoe" } });
  fireEvent.change(search, { target: { value: "sam" } });
  expect(select).toHaveValue("zoe");
  expect(screen.getByRole("option", { name: "Sam" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Add" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("forge_change_pull_field", {
    path: "/tmp/repo", number: 42, field: "reviewers", value: "zoe", add: true,
  }));
});
