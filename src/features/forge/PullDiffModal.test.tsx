import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { useRepos } from "../../store/repos";
import { PullDiffModal } from "./PullDiffModal";

it.each([
  ["github.com", "git@github.com:Owner/Repo.git"],
  ["git.example.net:8443", "git@git.example.net:Owner/Repo.git"],
])("adds and fetches only the missing fork remote on %s", async (host, baseRemote) => {
  const previous = useRepos.getState();
  const path = "/tmp/repo";
  const remotes = [
    { name: "origin", url: baseRemote },
    { name: "fork-repo", url: "https://example.net/another/repo" },
  ];
  const addRemote = vi.fn(async (name: string, url: string) => {
    useRepos.setState({ remotes: [...remotes, { name, url }] });
  });
  const fetch = vi.fn(async (_name?: string) => {
    useRepos.setState({ error: null });
  }).mockImplementationOnce(async () => {
    useRepos.setState({ error: "Fork fetch failed" });
  });
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    forge: { provider: "github", host, owner: "owner", repo: "repo", hasToken: true },
    pullDiff: { path, number: 42, title: "Fork PR" },
    remotes, addRemote, fetch, busy: null, error: null,
  });
  vi.mocked(invoke).mockImplementation((async (name: string) => name === "forge_pull_diff" ? {
    text: "+fork change",
    pull: { baseRepository: "owner/repo", headRepository: "Fork/Repo", draft: true, url: `https://${host}/owner/repo/pull/42` },
  } : null) as never);
  const view = render(<PullDiffModal />);
  try {
    const add = await screen.findByRole("button", { name: "Add remote" });
    expect(screen.getByText("Add a remote for fork/repo to see its commits in the graph.")).toBeVisible();
    const review = screen.queryByRole("button", { name: "Review on GitKraken.dev" });
    if (host === "github.com") {
      expect(review).toBeInTheDocument();
      fireEvent.click(review!);
      expect(invoke).toHaveBeenCalledWith("open_external", { url: "https://gitkraken.dev/review/github/owner/repo/pull/42" });
    } else {
      expect(review).not.toBeInTheDocument();
    }
    expect(addRemote).not.toHaveBeenCalled();
    fireEvent.click(add);
    await waitFor(() => expect(fetch).toHaveBeenCalledWith("fork-repo-2"));
    expect(addRemote).toHaveBeenCalledWith("fork-repo-2", `https://${host}/fork/repo.git`);
    expect(screen.queryByRole("button", { name: "Add remote" })).not.toBeInTheDocument();
    expect(await screen.findByRole("alert")).toHaveTextContent("Fork fetch failed");
    fireEvent.click(screen.getByRole("button", { name: "Retry fetch" }));
    await waitFor(() => expect(fetch).toHaveBeenNthCalledWith(2, "fork-repo-2"));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(addRemote).toHaveBeenCalledTimes(1);
  } finally {
    view.unmount();
    useRepos.setState(previous);
  }
});

it("renders the selected PR patch and closes with Escape", async () => {
  const path = "/tmp/repo";
  const patch = "diff --git a/file b/file\n-old\n+new";
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    pullDiff: { path, number: 42, title: "Update file" },
  });
  vi.mocked(invoke).mockResolvedValueOnce({ text: patch });

  render(<PullDiffModal />);

  const dialog = screen.getByRole("dialog", { name: "#42 Update file" });
  expect(await screen.findByText("diff --git a/file b/file -old +new")).toHaveTextContent("+new");
  expect(invoke).toHaveBeenCalledWith("forge_pull_diff", { path, number: 42 });
  const viewport = dialog.querySelector("pre")!;
  const platform = vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  try {
    fireEvent.keyDown(viewport, { key: "a", metaKey: true });
    expect(window.getSelection()?.toString()).toBe(patch);

    fireEvent.keyDown(viewport, { key: "f", metaKey: true });
    const search = screen.getByRole("searchbox", { name: "Find in diff" });
    fireEvent.change(search, { target: { value: "+new" } });
    expect(screen.getByRole("status")).toHaveTextContent("1 / 1");
    expect(window.getSelection()?.toString()).toBe("+new");
    fireEvent.keyDown(search, { key: "Escape" });
    expect(dialog).toBeInTheDocument();
    expect(search).not.toBeInTheDocument();
  } finally {
    platform.mockRestore();
  }
  fireEvent.keyDown(window, { key: "Escape" });
  expect(dialog).not.toBeInTheDocument();
});

it("checks out the head associated with the displayed diff instead of the cached list head", async () => {
  const previous = useRepos.getState();
  const path = "/tmp/repo";
  const cached = {
    number: 42, title: "PR", author: "tester", state: "open", draft: true,
    url: "https://github.com/owner/repo/pull/42", headRepository: "owner/repo", baseRepository: "owner/repo",
    headSha: "cached-sha", source: "topic", target: "main", updated: "",
  };
  const checkoutPull = vi.fn(async () => true);
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    forge: { provider: "github", host: "github.com", owner: "owner", repo: "repo", hasToken: true },
    pulls: [cached], pullDiff: { path, number: 42, title: cached.title }, busy: null, checkoutPull,
  });
  vi.mocked(invoke).mockImplementation((async (name: string) => {
    if (name === "forge_pull_diff") {
      return { text: "+new revision", pull: { ...cached, baseSha: "displayed-base", headSha: "displayed-sha" } };
    }
    return null;
  }) as never);
  const view = render(<PullDiffModal />);
  try {
    fireEvent.click(await screen.findByRole("button", { name: "Check out pull request" }));
    expect(useRepos.getState().pullGraphSelection).toEqual({ base: "displayed-base", head: "displayed-sha" });
    fireEvent.click(screen.getByRole("button", { name: "Check out pull request" }));
    expect(checkoutPull).toHaveBeenCalledWith(path, "owner/repo", 42, "displayed-sha", "pr-42");
  } finally {
    view.unmount();
    useRepos.setState(previous);
  }
});
