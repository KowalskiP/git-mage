import { preserveMacTerminalSelection } from "./terminalSelection";
import { useEffect, useRef } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import type { WebglAddon } from "@xterm/addon-webgl";
import { listen } from "@tauri-apps/api/event";
import "@xterm/xterm/css/xterm.css";
import { agentBuffer, agentResize, agentWrite, terminalBuffer, terminalResize, terminalWrite } from "../../ipc/commands";

interface TerminalOutput {
  id: string;
  sequence: number;
  data: number[];
}

async function enableWebgl(term: Terminal, stillMounted: () => boolean) {
  let addon: WebglAddon | undefined;
  try {
    const { WebglAddon } = await import("@xterm/addon-webgl");
    if (!stillMounted()) return;
    addon = new WebglAddon();
    const renderer = addon;
    renderer.onContextLoss(() => {
      renderer.dispose();
      term.refresh(0, term.rows - 1);
    });
    term.loadAddon(renderer);
  } catch {
    // xterm opens with its DOM renderer before attempting WebGL.
    addon?.dispose();
  }
}

/**
 * A generic xterm bound to one backend pty session via the `term:*` events.
 * `visible` drives a re-fit when the dock or tab is shown (xterm can't measure
 * a `display:none` host).
 */
export function TermView({ sessionId, visible, focusRequest, agent = false }: {
  sessionId: string;
  visible: boolean;
  focusRequest: number;
  agent?: boolean;
}) {
  const resize = agent ? agentResize : terminalResize;
  const hostRef = useRef<HTMLDivElement>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const termRef = useRef<Terminal | null>(null);
  const rendererAttempted = useRef(false);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;

    const term = new Terminal({
      fontSize: 12,
      fontFamily: "ui-monospace, Menlo, monospace",
      cursorBlink: true,
      theme: { background: "#16181d", foreground: "#d7dae0" },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host);
    const releaseSelection = preserveMacTerminalSelection(host, term);
    termRef.current = term;
    fitRef.current = fit;

    const sync = () => {
      if (!host.clientWidth || !host.clientHeight) return;
      try {
        fit.fit();
      } catch {
        /* host not measured yet */
      }
      resize(sessionId, term.rows, term.cols).catch(() => {});
    };
    sync();

    const onData = term.onData((d) => (agent ? agentWrite : terminalWrite)(sessionId, d).catch(() => {}));
    const ro = new ResizeObserver(sync);
    ro.observe(host);

    let disposed = false;
    let ready = false;
    let sequence = 0;
    let exited = false;
    const pending: TerminalOutput[] = [];
    const subscriptions: Array<() => void> = [];

    function showExit() {
      if (!exited) term.write(`\r\n\x1b[2m— ${agent ? "process" : "shell"} exited —\x1b[0m\r\n`);
      exited = true;
    }

    function writeOutput(event: TerminalOutput) {
      if (event.sequence <= sequence) return;
      term.write(Uint8Array.from(event.data));
      sequence = event.sequence;
    }

    let exitReceived = false;
    const subscribe = async <T,>(name: string, handler: (event: T) => void) => {
      const stop = await listen<T>(name, ({ payload }) => {
        if (!disposed) handler(payload);
      });
      if (disposed) stop();
      else subscriptions.push(stop);
    };

    // Subscribe before reading the snapshot. Its sequence removes the overlap
    // between captured output and notifications delivered during the request.
    async function attach() {
      const channel = agent ? "agent" : "term";
      await Promise.allSettled([
        subscribe<TerminalOutput>(`${channel}:output`, (event) => {
          if (event.id !== sessionId) return;
          if (ready) writeOutput(event);
          else pending.push(event);
        }),
        subscribe<string>(`${channel}:exited`, (id) => {
          if (id !== sessionId) return;
          exitReceived = true;
          if (ready) showExit();
        }),
      ]);
      if (disposed) return;
      const snapshot = await (agent ? agentBuffer : terminalBuffer)(sessionId).catch(() => undefined);
      if (disposed) return;
      if (snapshot) {
        sequence = snapshot.sequence;
        if (snapshot.data.length) term.write(Uint8Array.from(snapshot.data));
      }
      pending.sort((left, right) => left.sequence - right.sequence).forEach(writeOutput);
      pending.length = 0;
      ready = true;
      if (snapshot?.exited || exitReceived) showExit();
    }
    void attach();

    return () => {
      disposed = true;
      onData.dispose();
      ro.disconnect();
      subscriptions.forEach((stop) => stop());
      releaseSelection();
      term.dispose();
      termRef.current = null;
      fitRef.current = null;
      rendererAttempted.current = false;
    };
  }, [sessionId, agent, resize]);

  // Re-fit and focus when this tab/dock becomes visible.
  useEffect(() => {
    if (!visible) return;
    const id = window.requestAnimationFrame(() => {
      try {
        fitRef.current?.fit();
      } catch {
        /* not measured */
      }
      const t = termRef.current;
      if (t) {
        if (!rendererAttempted.current) {
          rendererAttempted.current = true;
          if (typeof WebGL2RenderingContext !== "undefined") {
            void enableWebgl(t, () => termRef.current === t);
          }
        }
        resize(sessionId, t.rows, t.cols).catch(() => {});
        t.refresh(0, t.rows - 1);
        t.focus();
      }
    });
    return () => window.cancelAnimationFrame(id);
  }, [visible, sessionId, focusRequest, resize]);

  return <div className={agent ? "agent-term" : "term-host"} hidden={agent && !visible} ref={hostRef} />;
}
