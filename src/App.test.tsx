import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, act, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { App } from "./App";
import { fireTauriEvent } from "./test/setup";
import { useRepos } from "./store/repos";

const invokeMock = vi.mocked(invoke);

beforeEach(() => {
  invokeMock.mockImplementation((async (cmd: string) =>
    ["list_repos", "profiles_list", "agent_sessions", "detect_agents"].includes(cmd)
      ? []
      : undefined) as never);
});

describe("App", () => {
  it("shows the empty state with no repo open", async () => {
    render(<App />);
    expect(await screen.findByText("Open a repository to begin.")).toBeInTheDocument();
    expect(screen.getByText("Open repository")).toBeInTheDocument();
  });

  it("opens the Profiles panel from the native-menu event", async () => {
    render(<App />);
    await screen.findByText("Open a repository to begin.");

    act(() => fireTauriEvent("menu", "profiles"));

    await waitFor(() => expect(screen.getByText("Saved profiles")).toBeInTheDocument());
  });

  it("renders the app and shows valid profiles even with damaged repository assignments", async () => {
    const defaultInvoke = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation((async (command: string, args?: Record<string, unknown>) => {
      if (command === "profiles_list") {
        return [{
          id: 8,
          name: "QA identity",
          userName: "QA",
          userEmail: "qa@example.com",
          signingKey: "",
          signingFormat: "",
          sshKeyPath: "",
        }];
      }
      if (command === "get_setting" && args?.key === "profile.byRepo") return "{";
      return defaultInvoke(command, args);
    }) as never);

    render(<App />);
    expect(await screen.findByText("Open a repository to begin.")).toBeInTheDocument();

    act(() => fireTauriEvent("menu", "profiles"));

    expect(await screen.findByText("QA identity")).toBeInTheDocument();
  });

  it("opens Settings from the native-menu event", async () => {
    render(<App />);
    await screen.findByText("Open a repository to begin.");

    act(() => fireTauriEvent("menu", "settings"));

    // Settings dialog title (en).
    await waitFor(() => expect(screen.getByText("Settings")).toBeInTheDocument());
  });

  it("lets a focused text field handle native Edit chords even with a conflicting custom binding", async () => {
    const runShortcut = vi.fn();
    render(<><App /><textarea aria-label="Commit message" /></>);
    await screen.findByText("Open a repository to begin.");
    act(() => useRepos.setState({ keymap: { palette: "mod+z", shortcuts: "mod+y" }, runShortcut }));
    const field = screen.getByRole("textbox", { name: "Commit message" });
    field.focus();

    for (const [code, key] of [["KeyZ", "z"], ["KeyY", "y"]]) {
      const event = new KeyboardEvent("keydown", { code, key, ctrlKey: true, bubbles: true, cancelable: true });
      act(() => field.dispatchEvent(event));
      expect(event.defaultPrevented).toBe(false);
    }
    expect(runShortcut).not.toHaveBeenCalled();

    act(() => screen.getByRole("button", { name: "Open repository" }).dispatchEvent(
      new KeyboardEvent("keydown", { code: "KeyZ", key: "z", ctrlKey: true, bubbles: true, cancelable: true }),
    ));
    expect(runShortcut).toHaveBeenCalledWith("palette");
  });

  it("allows the native context menu on the terminal surface", async () => {
    render(<><App /><div className="xterm"><div data-testid="terminal-surface" /></div></>);
    await screen.findByText("Open a repository to begin.");
    const makeEvent = () => new MouseEvent("contextmenu", {
      button: 2, ctrlKey: true, bubbles: true, cancelable: true,
    });
    const terminalEvent = makeEvent();
    screen.getByTestId("terminal-surface").dispatchEvent(terminalEvent);
    expect(terminalEvent.defaultPrevented).toBe(false);
    const chromeEvent = makeEvent();
    screen.getByRole("button", { name: "Open repository" }).dispatchEvent(chromeEvent);
    expect(chromeEvent.defaultPrevented).toBe(true);
  });

  it("keeps a ref change when folding it into a pending filesystem refresh", async () => {
    const path = "/tmp/linked";
    const refreshStatus = vi.fn(async () => {});
    const loadGraph = vi.fn(async () => {});
    const loadBranches = vi.fn(async () => {});
    const loadStashes = vi.fn(async () => {});
    const loadTags = vi.fn(async () => {});
    const loadWorktrees = vi.fn(async () => {});
    useRepos.setState({
      selected: { id: 1, path, name: "linked", alias: null, favorite: false, lastOpened: 0 },
      refreshStatus, loadGraph, loadBranches, loadStashes, loadTags, loadWorktrees,
    });
    render(<App />);

    act(() => {
      fireTauriEvent("repo:fs-change", [path, false]);
      fireTauriEvent("repo:fs-change", ["/tmp/another-repo", true]);
    });
    await waitFor(() => expect(refreshStatus).toHaveBeenCalledTimes(1));
    expect(loadBranches).not.toHaveBeenCalled();
    expect(loadStashes).not.toHaveBeenCalled();
    expect(loadTags).not.toHaveBeenCalled();
    expect(loadWorktrees).not.toHaveBeenCalled();

    act(() => {
      fireTauriEvent("repo:fs-change", [path, false]);
      fireTauriEvent("repo:fs-change", [path, true]);
    });
    await waitFor(() => expect(loadBranches).toHaveBeenCalledTimes(1));
    expect(loadStashes).toHaveBeenCalledTimes(1);
    expect(loadTags).toHaveBeenCalledTimes(1);
    expect(loadWorktrees).toHaveBeenCalledTimes(1);
    expect(refreshStatus).toHaveBeenCalledTimes(2);
    expect(loadGraph).toHaveBeenCalledTimes(2);
  });
});
