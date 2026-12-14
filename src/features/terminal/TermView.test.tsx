import { act, render, waitFor } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { expect, it, vi } from "vitest";
import { TermView } from "./TermView";

const term = vi.hoisted(() => ({
  write: vi.fn(),
  refresh: vi.fn(),
  focus: vi.fn(),
  dispose: vi.fn(),
  loadAddon: vi.fn(),
  open: vi.fn(),
  onData: vi.fn(() => ({ dispose: vi.fn() })),
  rows: 24,
  cols: 80,
}));

const webgl = vi.hoisted(() => ({
  onContextLoss: vi.fn(),
  dispose: vi.fn(),
}));

vi.mock("@xterm/addon-webgl", () => ({
  WebglAddon: class { constructor() { return webgl; } },
}));
vi.mock("@xterm/xterm", () => ({
  Terminal: class { constructor() { return term; } },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class { fit() {} },
}));

it.each([
  { agent: false, channel: "term", bufferCommand: "terminal_buffer", process: "shell" },
  { agent: true, channel: "agent", bufferCommand: "agent_buffer", process: "process" },
])("restores $channel scrollback and delivers live output received during the snapshot once", async ({
  agent, channel, bufferCommand, process,
}) => {
  vi.stubGlobal("WebGL2RenderingContext", class {});
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const listeners = new Map<string, (event: { payload: unknown }) => void>();
  const stop = vi.fn();
  vi.mocked(listen).mockImplementation((async (name: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(name, handler);
    return stop;
  }) as never);

  let finishSnapshot!: (value: unknown) => void;
  vi.mocked(invoke).mockImplementation((async (name: string) => {
    if (name === bufferCommand) return new Promise((resolve) => { finishSnapshot = resolve; });
  }) as never);

  try {
    const view = render(<TermView sessionId="term" agent={agent} visible={false} focusRequest={0} />);
    await waitFor(() => expect(finishSnapshot).toBeTypeOf("function"));
    const output = listeners.get(`${channel}:output`)!;
    output({ payload: { id: "term", sequence: 1, data: [65] } });
    output({ payload: { id: "term", sequence: 2, data: [0x82, 0xac] } });
    output({ payload: { id: "another", sequence: 3, data: [66] } });
    await act(async () => finishSnapshot({ sequence: 1, data: [65, 0xe2], exited: false }));
    expect(term.write.mock.calls).toEqual([
      [Uint8Array.of(65, 0xe2)],
      [Uint8Array.of(0x82, 0xac)],
    ]);

    view.rerender(<TermView sessionId="term" agent={agent} visible focusRequest={1} />);
    await waitFor(() => expect(term.refresh).toHaveBeenCalledWith(0, 23));
    expect(term.focus).toHaveBeenCalledOnce();
    await waitFor(() => expect(term.loadAddon).toHaveBeenCalledWith(webgl));
    const loseContext = webgl.onContextLoss.mock.calls[0][0];
    const previousRefreshes = term.refresh.mock.calls.length;
    loseContext();
    expect(webgl.dispose).toHaveBeenCalledOnce();
    expect(term.refresh).toHaveBeenCalledTimes(previousRefreshes + 1);
    output({ payload: { id: "term", sequence: 3, data: [66] } });
    expect(term.write).toHaveBeenLastCalledWith(Uint8Array.of(66));
    const exit = listeners.get(`${channel}:exited`)!;
    exit({ payload: "term" });
    exit({ payload: "term" });
    expect(term.write.mock.calls.filter(([data]) => String(data).includes("exited"))).toEqual([
      [`\r\n\x1b[2m— ${process} exited —\x1b[0m\r\n`],
    ]);
    expect(term.open).toHaveBeenCalledOnce();
    expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === bufferCommand)).toHaveLength(1);
    view.unmount();
    expect(stop).toHaveBeenCalledTimes(2);
  } finally {
    vi.unstubAllGlobals();
  }
});
