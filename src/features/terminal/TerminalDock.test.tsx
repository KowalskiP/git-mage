import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { useRepos } from "../../store/repos";
import { TerminalDock } from "./TerminalDock";

vi.mock("./TermView", () => ({
  TermView: ({ sessionId, visible, focusRequest }: { sessionId: string; visible: boolean; focusRequest: number }) =>
    visible ? <div data-testid="visible-terminal">{sessionId}:{focusRequest}</div> : null,
}));

it("retries a failed session lookup without opening a duplicate shell", async () => {
  const { selected, showTerminal, openSessionId } = useRepos.getState();
  const path = "/tmp/repo";
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    showTerminal: true,
    openSessionId: null,
  });
  const list = vi.fn().mockRejectedValueOnce("Could not load terminal sessions")
    .mockResolvedValue([{ id: "one", cwd: path, title: "existing shell" }]);
  vi.mocked(invoke).mockClear();
  vi.mocked(invoke).mockImplementation((async (command: string) => {
    if (command === "terminal_list") return list();
  }) as never);
  const view = render(<TerminalDock />);
  try {
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load terminal sessions");
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "existing shell" })).toHaveAttribute("aria-pressed", "true");
    expect(list).toHaveBeenCalledTimes(2);
    expect(invoke).not.toHaveBeenCalledWith("terminal_open", expect.anything());
  } finally {
    view.unmount();
    useRepos.setState({ selected, showTerminal, openSessionId });
  }
});

it("labels the terminal process, refocuses an already active tab and closes to the next tab", async () => {
  const path = "/tmp/repo";
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    showTerminal: true,
    openSessionId: null,
  });
  vi.mocked(invoke).mockImplementation((async (command: string) => {
    if (command === "terminal_list") return [
      { id: "one", cwd: path, title: "shell 1" },
      { id: "two", cwd: path, title: "shell 2", process: "node" },
      { id: "three", cwd: path, title: "shell 3" },
    ];
    return undefined;
  }) as never);

  render(<TerminalDock />);
  const node = await screen.findByRole("button", { name: "node" });
  fireEvent.click(node);
  expect(screen.getByTestId("visible-terminal")).toHaveTextContent("two:1");
  fireEvent.click(node);
  expect(screen.getByTestId("visible-terminal")).toHaveTextContent("two:2");
  const tab = node.parentElement!;
  fireEvent.click(within(tab).getByTitle("Close terminal"));
  await waitFor(() => expect(screen.getByRole("button", { name: "shell 3" })).toHaveAttribute("aria-pressed", "true"));
  expect(screen.queryByRole("button", { name: "node" })).not.toBeInTheDocument();
});

it("opens the hidden dock and jumps from a native menu command", async () => {
  const path = "/tmp/repo";
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    showTerminal: false,
    openSessionId: null,
  });
  vi.mocked(invoke).mockImplementation((async (command: string) => {
    if (command === "terminal_list") return [
      { id: "one", cwd: path, title: "shell 1" },
      { id: "two", cwd: path, title: "shell 2" },
    ];
  }) as never);

  render(<TerminalDock />);
  fireEvent(window, new CustomEvent("gitmage:terminal-tab", { detail: "jump:2" }));
  const two = await screen.findByRole("button", { name: "shell 2" });
  await waitFor(() => expect(two).toHaveAttribute("aria-pressed", "true"));
  expect(invoke).not.toHaveBeenCalledWith("terminal_open", expect.anything());
});

it("handles terminal shortcuts before they reach the global shortcut listener", async () => {
  const previous = useRepos.getState();
  const path = "/tmp/terminal-shortcuts";
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    showTerminal: true,
    openSessionId: null,
  });
  vi.mocked(invoke).mockImplementation((async (command: string) => {
    if (command === "terminal_list") return Array.from({ length: 7 }, (_, index) => ({
      id: String(index + 1), cwd: path, title: `shell ${index + 1}`,
    }));
  }) as never);
  const globalShortcut = vi.fn();
  window.addEventListener("keydown", globalShortcut);
  const view = render(<TerminalDock />);
  try {
    const terminal = await screen.findByTestId("visible-terminal");
    const jump = new KeyboardEvent("keydown", {
      code: "Digit7", key: "/", ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true,
    });
    expect(fireEvent(terminal, jump)).toBe(false);
    expect(screen.getByRole("button", { name: "shell 7" })).toHaveAttribute("aria-pressed", "true");
    expect(globalShortcut).not.toHaveBeenCalled();

    fireEvent.keyDown(screen.getByTestId("visible-terminal"), {
      code: "PageUp", key: "PageUp", ctrlKey: true,
    });
    expect(screen.getByRole("button", { name: "shell 6" })).toHaveAttribute("aria-pressed", "true");
    expect(globalShortcut).not.toHaveBeenCalled();
  } finally {
    window.removeEventListener("keydown", globalShortcut);
    view.unmount();
    useRepos.setState(previous);
  }
});

it("selects the current neighbor when two closes finish in a different order", async () => {
  const { selected, showTerminal, openSessionId } = useRepos.getState();
  const path = "/tmp/repo";
  useRepos.setState({
    selected: { id: 1, path, name: "repo", alias: null, favorite: false, lastOpened: 0 },
    showTerminal: true,
    openSessionId: null,
  });
  const pending = new Map<string, () => void>();
  vi.mocked(invoke).mockImplementation((async (command: string, args?: Record<string, unknown>) => {
    if (command === "terminal_list") return ["one", "two", "three", "four"].map((id) => ({ id, cwd: path, title: id }));
    if (command === "terminal_kill") return new Promise<void>((resolve) => pending.set(String(args?.id), resolve));
  }) as never);
  const view = render(<TerminalDock />);
  try {
    const active = await screen.findByRole("button", { name: "two" });
    const next = screen.getByRole("button", { name: "three" });
    fireEvent.click(active);
    fireEvent.click(within(active.parentElement!).getByTitle("Close terminal"));
    fireEvent.click(within(next.parentElement!).getByTitle("Close terminal"));
    await act(async () => pending.get("three")!());
    await act(async () => pending.get("two")!());
    expect(screen.getByRole("button", { name: "four" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "one" })).toHaveAttribute("aria-pressed", "false");
  } finally {
    view.unmount();
    useRepos.setState({ selected, showTerminal, openSessionId });
  }
});

it("keeps each worktree's tab order and scrolls the active tab into view after dragging", async () => {
  const { selected, showTerminal, openSessionId } = useRepos.getState();
  const first = { id: 1, path: "/tmp/main", name: "main", alias: null, favorite: false, lastOpened: 0 };
  const second = { ...first, id: 2, path: "/tmp/feature", name: "feature" };
  useRepos.setState({ selected: first, showTerminal: true, openSessionId: null });
  vi.mocked(invoke).mockResolvedValueOnce([
    { id: "a1", cwd: first.path, title: "main 1" },
    { id: "b1", cwd: second.path, title: "feature 1" },
    { id: "a2", cwd: first.path, title: "main 2" },
    { id: "b2", cwd: second.path, title: "feature 2" },
  ]);

  const view = render(<TerminalDock />);
  const titles = () => [...view.container.querySelectorAll(".term-tab__label")].map((tab) => tab.textContent);
  function drag(from: string, to: string) {
    const source = screen.getByRole("button", { name: from }).parentElement!;
    const target = screen.getByRole("button", { name: to }).parentElement!;
    fireEvent.dragStart(source, { dataTransfer: { setData: vi.fn() } });
    fireEvent.drop(target);
  }

  try {
    const active = await screen.findByRole("button", { name: "main 1" });
    const scroll = vi.fn();
    active.parentElement!.scrollIntoView = scroll;
    drag("main 1", "main 2");
    expect(titles()).toEqual(["main 2", "main 1"]);
    expect(scroll).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });

    act(() => useRepos.setState({ selected: second }));
    expect(titles()).toEqual(["feature 1", "feature 2"]);
    drag("feature 2", "feature 1");
    expect(titles()).toEqual(["feature 2", "feature 1"]);

    act(() => useRepos.setState({ selected: first, showTerminal: false }));
    expect(titles()).toEqual([]);
    act(() => useRepos.setState({ showTerminal: true }));
    expect(titles()).toEqual(["main 2", "main 1"]);
    expect(screen.getByRole("button", { name: "main 1" })).toHaveAttribute("aria-pressed", "true");
    act(() => useRepos.setState({ selected: second }));
    expect(titles()).toEqual(["feature 2", "feature 1"]);
  } finally {
    view.unmount();
    useRepos.setState({ selected, showTerminal, openSessionId });
  }
});
