import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { it, expect, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { useRepos } from "../../store/repos";
import type { ForgeInfo, RepoMeta } from "../../types/git";
import { ReviewQueue } from "./ReviewQueue";

it("routes a pull request to its own repository and rejects a changed remote", async () => {
  const first: RepoMeta = { id: 1, path: "/first", name: "first", alias: null, favorite: false, lastOpened: 0 };
  const second: RepoMeta = { ...first, id: 2, path: "/second", name: "second" };
  const openRepo = vi.fn(async (path: string) => {
    useRepos.setState({ selected: path === first.path ? first : second });
  });
  const viewPullDiff = vi.fn();
  const original = useRepos.getState();
  useRepos.setState({ repos: [first, second], busy: null, openRepo, viewPullDiff });
  let changed = false;
  vi.mocked(invoke).mockImplementation((async (command: string, args: { path: string }) => {
    const repo = args.path.slice(1);
    if (command === "forge_detect") {
      return {
        provider: "github", host: "github.com", owner: "owner",
        repo: changed && repo === "second" ? "replacement" : repo,
        hasToken: true,
      } satisfies ForgeInfo;
    }
    if (command === "forge_pulls") {
      return [{ number: 7, title: `Change in ${repo}`, url: `https://github.com/owner/${repo}/pull/7` }];
    }
    return [];
  }) as never);
  try {
    const onOpen = vi.fn();
    render(<ReviewQueue onOpen={onOpen} />);
    expect(await screen.findByText("#7 Change in second")).toBeVisible();
    const [reviewFirst, reviewSecond] = screen.getAllByRole("button", { name: "View changes in PR" });
    changed = true;
    fireEvent.click(reviewSecond);
    expect(await screen.findByRole("alert")).toHaveTextContent("repository or its connection changed");
    expect(openRepo).toHaveBeenLastCalledWith(second.path);
    expect(viewPullDiff).not.toHaveBeenCalled();
    fireEvent.click(reviewFirst);
    await waitFor(() => expect(onOpen).toHaveBeenCalled());
    expect(openRepo).toHaveBeenLastCalledWith(first.path);
    expect(viewPullDiff).toHaveBeenCalledWith(expect.objectContaining({ number: 7, title: "Change in first" }));
  } finally {
    useRepos.setState(original);
  }
});
