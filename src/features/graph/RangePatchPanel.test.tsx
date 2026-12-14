import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { expect, it, vi } from "vitest";
import { RangePatchPanel } from "./RangePatchPanel";
import { useRepos } from "../../store/repos";
import type { RepoStatus } from "../../types/git";

vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn() }));

it("refreshes a WIP range and disables saving until the displayed patch is current", async () => {
  const status: RepoStatus = {
    branch: "main", upstream: null, ahead: 0, behind: 0,
    staged: [], unstaged: [], untracked: [], conflicted: [],
    mergeInProgress: false, rebaseInProgress: false, sequencer: "",
  };
  const bytes = (text: string) => [...new TextEncoder().encode(text)];
  let finishRefresh!: (patch: number[]) => void;
  vi.mocked(invoke)
    .mockResolvedValueOnce(bytes("+previous content\n"))
    .mockReturnValueOnce(new Promise((resolve) => { finishRefresh = resolve; }));
  useRepos.setState({ status });
  render(<RangePatchPanel path="/tmp/repo" commits={["newest"]} workingTree continuous onClose={vi.fn()} />);
  expect(await screen.findByText("+previous content")).toBeInTheDocument();

  act(() => useRepos.setState({ status: { ...status } }));
  expect(screen.queryByText("+previous content")).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Save patch" })).toBeDisabled();
  await act(async () => finishRefresh(bytes("+changed in another editor\n")));
  expect(screen.getByText("+changed in another editor")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Save patch" })).toBeEnabled();
});

it("exports the exact bytes shown in the combined diff", async () => {
  const text = "diff --git a/example b/example\n+new line\n";
  const bytes = [...new TextEncoder().encode(text)];
  vi.mocked(invoke).mockResolvedValueOnce(bytes);
  vi.mocked(save).mockResolvedValueOnce("/tmp/changes.patch");
  render(<RangePatchPanel path="/tmp/repo" commits={["newest", "oldest"]} workingTree={false} continuous onClose={vi.fn()} />);
  expect((await screen.findByText(/diff --git/)).textContent).toBe(text);
  fireEvent.click(screen.getByRole("button", { name: "Save patch" }));
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith("write_patch_file", { path: "/tmp/changes.patch", patch: bytes }));
});

it("explains an unsupported selection and disables patch export", () => {
  vi.mocked(invoke).mockClear();
  render(<RangePatchPanel path="/tmp/repo" commits={["a", "c", "e"]} workingTree={false} continuous={false} onClose={vi.fn()} />);
  expect(screen.getByRole("status")).toHaveTextContent("Select two commits or a consecutive range.");
  expect(screen.getByRole("button", { name: "Save patch" })).toBeDisabled();
  expect(invoke).not.toHaveBeenCalled();
});

it("uses Command+A and Command+F in the combined diff on macOS", async () => {
  const platform = vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  const text = "diff --git a/example b/example\n+find me\n";
  vi.mocked(invoke).mockResolvedValueOnce([...new TextEncoder().encode(text)]);
  const close = vi.fn();
  const view = render(<RangePatchPanel path="/tmp/repo" commits={["newest"]} workingTree={false} continuous onClose={close} />);
  try {
    const diff = (await screen.findByText(/diff --git/)).closest("pre")!;
    fireEvent.keyDown(diff, { key: "a", metaKey: true });
    expect(window.getSelection()?.toString()).toBe(text);

    fireEvent.keyDown(diff, { key: "f", ctrlKey: true });
    expect(screen.queryByRole("searchbox")).not.toBeInTheDocument();
    fireEvent.keyDown(diff, { key: "f", metaKey: true });
    const search = screen.getByRole("searchbox");
    fireEvent.change(search, { target: { value: "find me" } });
    expect(await screen.findByText("1 / 1")).toBeInTheDocument();
    fireEvent.keyDown(search, { key: "Escape" });
    expect(screen.queryByRole("searchbox")).not.toBeInTheDocument();
    expect(close).not.toHaveBeenCalled();
  } finally {
    view.unmount();
    window.getSelection()?.removeAllRanges();
    platform.mockRestore();
  }
});
