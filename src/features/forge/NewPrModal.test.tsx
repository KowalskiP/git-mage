import { act, fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { useRepos } from "../../store/repos";
import type { ForgePull, RepoStatus } from "../../types/git";
import { NewPrModal } from "./NewPrModal";

it("shows the full PR base name and its parent PR, and resets the form after changing repositories", async () => {
  const branch = "feature/short";
  const base = "feature/" + "parent-branch-".repeat(7);
  const status: RepoStatus = {
    branch, upstream: null, ahead: 0, behind: 0,
    staged: [], unstaged: [], untracked: [], conflicted: [],
    mergeInProgress: false, rebaseInProgress: false, sequencer: "",
  };
  const forge = { provider: "github", host: "github.com", owner: "owner", repo: "first", hasToken: true };
  const parent: ForgePull = {
    source: base, target: "main", number: 12, title: "Parent", author: "tester", state: "open",
    draft: false, url: "https://github.com/owner/first/pull/12", updated: "",
    headRepository: "owner/first", baseRepository: "owner/first",
  };
  const selected = { id: 1, path: "/first", name: "first", alias: null, favorite: false, lastOpened: 0 };
  vi.mocked(invoke).mockImplementation((async (name: string, args?: Record<string, unknown>) => {
    if (name === "forge_create_pull") throw new Error("The pull request repository changed");
    if (name === "forge_pulls") return args?.path === "/first" ? [parent] : [];
  }) as never);

  useRepos.setState({
    selected, status, forge, prOpen: true, pulls: [], busy: null,
    branchTree: { local: [{ name: branch, current: true, ahead: 0, behind: 0 }], remote: [`team/origin/${base}`] },
    remotes: [{ name: "team", url: "example" }, { name: "team/origin", url: "example" }],
  });
  render(<NewPrModal />);
  const target = screen.getByRole("combobox", { name: "target branch" });
  expect(document.getElementById(target.getAttribute("list")!)?.querySelector("option[value='" + base + "']")).toBeTruthy();
  fireEvent.change(target, { target: { value: base } });
  expect(target).toHaveAttribute("title", base);
  expect(await screen.findByText("#12 Parent")).toBeInTheDocument();

  fireEvent.change(screen.getByPlaceholderText("Title"), { target: { value: "Only for first" } });
  act(() => useRepos.setState({ forge: { ...forge, repo: "different-remote" } }));
  expect(screen.getByText("github.com/owner/first")).toBeInTheDocument();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Create" })); });
  expect(invoke).toHaveBeenCalledWith("forge_create_pull", expect.objectContaining({
    expectedRepository: { provider: "github", host: "github.com", owner: "owner", repo: "first" },
  }));
  expect(screen.getByPlaceholderText("Title")).toHaveValue("Only for first");
  await act(async () => useRepos.setState({
    selected: { ...selected, id: 2, path: "/second", name: "second" }, status,
    forge: { ...forge, repo: "second" }, pulls: [],
  }));
  expect(screen.getByPlaceholderText("Title")).toHaveValue(branch);
  expect(screen.getByRole("combobox", { name: "target branch" })).toHaveValue("main");
  expect(screen.queryByText("#12 Parent")).not.toBeInTheDocument();
});
