import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { useRepos } from "../../store/repos";
import { terminalKill, terminalList, terminalOpen } from "../../ipc/commands";
import { terminalTabAction, terminalTabShortcut, type TerminalTabAction } from "../../lib/terminalKeys";
import type { TermSession } from "../../types/git";
import { TermView } from "./TermView";

/**
 * Bottom dock of embedded shells (SPEC §M5). Hiding the dock unmounts the
 * xterm views but leaves the backend pty sessions running; reopening restores
 * them from `terminal_list` and re-primes scrollback from each session buffer.
 * Visibility is toggled from the toolbar via `showTerminal`.
 */
export function TerminalDock() {
  const selected = useRepos((s) => s.selected);
  const show = useRepos((s) => !!s.selected && s.showTerminal && !s.openSessionId);
  const toggle = useRepos((s) => s.toggleTerminal);

  const [{ allSessions, activeByPath }, setTabs] = useState<{
    allSessions: TermSession[];
    activeByPath: Record<string, string>;
  }>({ allSessions: [], activeByPath: {} });
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState<string>();
  const [loadAttempt, retryLoad] = useState(0);
  const [menuAction, setMenuAction] = useState<{ path: string; action: TerminalTabAction }>();
  const [focusRequest, requestFocus] = useState(0);
  const opening = useRef(new Set<string>());
  const closing = useRef(new Set<string>());
  const draggedTab = useRef<TermSession | null>(null);
  const activeTab = useRef<HTMLDivElement>(null);
  const repoPath = selected?.path ?? null;
  const sessions = allSessions.filter((session) => session.cwd === repoPath);
  const active = sessions.find((session) => session.id === activeByPath[session.cwd])?.id
    ?? sessions[0]?.id;

  const activeIndex = sessions.findIndex((session) => session.id === active);

  // Restore backend sessions on first opening (survives HMR / re-open).
  useEffect(() => {
    if (!show || loaded) return;
    let cancelled = false;
    setLoadError(undefined);
    terminalList().then((list) => {
      if (!cancelled) {
        setTabs((previous) => ({ ...previous, allSessions: list }));
        setLoaded(true);
      }
    }).catch((failure: unknown) => {
      if (!cancelled) setLoadError(String(failure));
    });
    return () => { cancelled = true; };
  }, [show, loaded, loadAttempt]);

  // One Windows process snapshot serves every live terminal. Keep local tab
  // ordering and selection while updating the labels from the backend.
  useEffect(() => {
    if (!show || !loaded || !/^Win/i.test(navigator.platform)) return;
    let cancelled = false;
    let polling = false;
    const update = async () => {
      if (polling) return;
      polling = true;
      try {
        const processes = new Map((await terminalList()).map(({ id, process }) => [id, process]));
        if (!cancelled) setTabs((previous) => ({
          ...previous,
          allSessions: previous.allSessions.map((session) => {
            const process = processes.get(session.id);
            return process === session.process ? session : { ...session, process };
          }),
        }));
      } catch {
        // Keep the most recent labels if the process snapshot failed.
      } finally {
        polling = false;
      }
    };
    void update();
    const timer = window.setInterval(update, 1_000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [show, loaded]);

  function activate(session: TermSession) {
    setTabs((previous) => ({ ...previous, activeByPath: { ...previous.activeByPath, [session.cwd]: session.id } }));
    requestFocus((previous) => previous + 1);
  }

  const newTab = useCallback(async () => {
    if (!repoPath || opening.current.has(repoPath)) return;
    opening.current.add(repoPath);
    try {
      const s = await terminalOpen(repoPath, `shell ${sessions.length + 1}`);
      setTabs((previous) => ({
        allSessions: [...previous.allSessions, s],
        activeByPath: { ...previous.activeByPath, [repoPath]: s.id },
      }));
    } catch (error) {
      if (useRepos.getState().selected?.path === repoPath) useRepos.setState({ error: String(error) });
    } finally {
      opening.current.delete(repoPath);
    }
  }, [repoPath, sessions.length]);

  async function closeTab(id: string) {
    if (!repoPath || closing.current.has(id)) return;
    closing.current.add(id);
    try {
      await terminalKill(id);
    } catch (error) {
      if (useRepos.getState().selected?.path === repoPath) useRepos.setState({ error: String(error) });
      return;
    } finally {
      closing.current.delete(id);
    }
    setTabs((previous) => {
      const currentTabs = previous.allSessions.filter((session) => session.cwd === repoPath);
      const index = currentTabs.findIndex((session) => session.id === id);
      if (index < 0) return previous;
      const current = currentTabs.find((session) => session.id === previous.activeByPath[repoPath]) ?? currentTabs[0];
      const allSessions = previous.allSessions.filter((session) => session.id !== id);
      if (current.id !== id) return { ...previous, allSessions };
      const neighbor = currentTabs[index + 1] ?? currentTabs[index - 1];
      const activeByPath = { ...previous.activeByPath };
      if (neighbor) activeByPath[repoPath] = neighbor.id;
      else delete activeByPath[repoPath];
      return { allSessions, activeByPath };
    });
  }

  useEffect(() => {
    const onMenu = (event: Event) => {
      const action = terminalTabAction((event as CustomEvent<string>).detail);
      const state = useRepos.getState();
      if (!action || !state.selected || state.openSessionId) return;
      setMenuAction({ path: state.selected.path, action });
      if (!state.showTerminal) state.toggleTerminal();
    };
    window.addEventListener("gitmage:terminal-tab", onMenu);
    return () => window.removeEventListener("gitmage:terminal-tab", onMenu);
  }, []);

  // Open the first shell on entry, but allow closing the last tab.
  useEffect(() => {
    if (loaded && show && !menuAction && sessions.length === 0) void newTab();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded, show, repoPath]);

  useEffect(() => {
    if (show) activeTab.current?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [active, activeIndex, show]);

  function moveTab(target: TermSession) {
    const source = draggedTab.current;
    draggedTab.current = null;
    if (!source || source.cwd !== target.cwd || source.id === target.id) return;
    setTabs((previous) => {
      const start = previous.allSessions.findIndex(({ id }) => id === source.id);
      const end = previous.allSessions.findIndex(({ id }) => id === target.id);
      if (start < 0 || end < 0) return previous;
      const current = previous.allSessions.find((session) =>
        session.cwd === target.cwd && session.id === previous.activeByPath[target.cwd])
        ?? previous.allSessions.find((session) => session.cwd === target.cwd);
      const next = [...previous.allSessions];
      const [moved] = next.splice(start, 1);
      next.splice(end, 0, moved);
      return {
        allSessions: next,
        activeByPath: current ? { ...previous.activeByPath, [target.cwd]: current.id } : previous.activeByPath,
      };
    });
  }

  function runTabAction(action: TerminalTabAction) {
    if (action === "new") {
      void newTab();
    } else if (action === "close") {
      if (active) void closeTab(active);
    } else {
      const offset = action === "previous" ? -1 : 1;
      const target = action.startsWith("jump:")
        ? sessions[Number(action.slice(5)) - 1]
        : sessions[(activeIndex + offset + sessions.length) % sessions.length];
      if (target) activate(target);
    }
  }

  useEffect(() => {
    if (!menuAction || !show || !loaded) return;
    if (menuAction.path === repoPath) runTabAction(menuAction.action);
    setMenuAction(undefined);
  });

  function onTabShortcut(event: KeyboardEvent) {
    if (!repoPath || !loaded) return;
    const action = terminalTabShortcut(event.nativeEvent, /Mac/.test(navigator.platform));
    if (!action) return;
    event.preventDefault();
    event.stopPropagation();
    runTabAction(action);
  }

  if (!show) return null;

  return (
    <div className="term-dock" onKeyDownCapture={onTabShortcut}>
      <div className="term-tabs">
        {sessions.map((s) => (
          <div
            key={s.id}
            ref={s.id === active ? activeTab : undefined}
            className={"term-tab" + (s.id === active ? " term-tab--on" : "")}
            draggable
            onDragStart={(event) => {
              draggedTab.current = s;
              event.dataTransfer.effectAllowed = "move";
              event.dataTransfer.setData("text/plain", s.title);
            }}
            onDragEnd={() => { draggedTab.current = null; }}
            onDragOver={(event) => {
              if (draggedTab.current?.cwd !== s.cwd || draggedTab.current.id === s.id) return;
              event.preventDefault();
              event.dataTransfer.dropEffect = "move";
            }}
            onDrop={(event) => {
              if (!draggedTab.current) return;
              event.preventDefault();
              moveTab(s);
            }}
          >
            <button type="button" className="term-tab__label"
              aria-pressed={s.id === active} title={s.title} onClick={() => activate(s)}>
              {s.process ?? s.title}
            </button>
            <button
              className="term-tab__close"
              title="Close terminal"
              onClick={(e) => {
                e.stopPropagation();
                closeTab(s.id);
              }}
            >
              ✕
            </button>
          </div>
        ))}
        <button className="term-tab__new" title="New terminal" disabled={!loaded} onClick={newTab}>
          +
        </button>
        <div className="term-tabs__spacer" />
        <button className="term-tab__new" title="Hide terminal" onClick={toggle}>
          ▾
        </button>
      </div>
      <div className="term-stack">
        {!loaded && (
          <div className="term-empty">
            {loadError ? (
              <>
                <span role="alert">{loadError}</span>
                <button className="link-btn" onClick={() => retryLoad((attempt) => attempt + 1)}>Retry</button>
              </>
            ) : <span role="status">Loading terminals…</span>}
          </div>
        )}
        {loaded && sessions.length === 0 && <div className="term-empty">No terminals — press + to open one.</div>}
        {sessions.map((s) => (
          <div
            key={s.id}
            className="term-pane"
            style={{ display: s.id === active ? "block" : "none" }}
          >
            <TermView sessionId={s.id} visible={show && s.id === active} focusRequest={focusRequest} />
          </div>
        ))}
      </div>
    </div>
  );
}
