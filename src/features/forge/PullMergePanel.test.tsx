import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { useRepos } from "../../store/repos";
import type { ForgePull } from "../../types/git";
import { PullMergePanel } from "./PullMergePanel";

it("offers only enabled GitHub methods and sends the reviewed target after confirmation", async () => {
  const path = "/tmp/repo";
  const sha = "a".repeat(40);
  const baseSha = "b".repeat(40);
  const target = { host: "github.com", repository: "owner/repo", base: "main", sha, baseSha };
  const pull: ForgePull = {
    number: 42, title: "PR", author: "dev", state: "open", draft: false,
    url: "https://github.com/owner/repo/pull/42", source: "feature", target: "main",
    headSha: sha, baseSha, headRepository: "owner/repo", baseRepository: "owner/repo", updated: "",
  };
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    pullDiff: { path, number: pull.number, title: pull.title },
    busy: null,
  });
  const calls = vi.mocked(invoke);
  calls.mockImplementation((async (command: string) => {
    if (command === "forge_pull_merge_options") return { target, methods: ["squash"] };
    if (command === "forge_pulls") return [];
    return undefined;
  }) as never);

  render(<PullMergePanel path={path} pull={pull} />);
  calls.mockImplementationOnce((async () => ({
    target: { ...target, host: "github.enterprise.test" }, methods: ["squash"],
  })) as never);
  fireEvent.click(screen.getByRole("button", { name: "Merge pull request" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The pull request changed");
  expect(screen.queryByRole("button", { name: "Confirm merge" })).not.toBeInTheDocument();

  calls.mockImplementationOnce((async () => ({
    target: { ...target, baseSha: "c".repeat(40) }, methods: ["squash"],
  })) as never);
  fireEvent.click(screen.getByRole("button", { name: "Merge pull request" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The pull request changed");
  expect(screen.queryByRole("button", { name: "Confirm merge" })).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Merge pull request" }));
  const confirm = await screen.findByRole("button", { name: "Confirm merge" });
  expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual(["Squash and merge"]);
  expect(calls.mock.calls.some(([command]) => command === "forge_merge_pull")).toBe(false);

  fireEvent.click(confirm);
  await waitFor(() => expect(calls).toHaveBeenCalledWith("forge_merge_pull", {
    path, number: pull.number, expected: target, method: "squash",
  }));
  await waitFor(() => expect(useRepos.getState().busy).toBeNull());
  expect(useRepos.getState().pullDiff).toBeNull();
});
