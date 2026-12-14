import { RemoteMergePreview } from "./features/RemoteMergePreview";
import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { useRepos } from "./store/repos";
import { onFsChange, onFsError } from "./ipc/events";
import * as api from "./ipc/commands";
import { applyAppearance } from "./theme";
import { Logo } from "./features/Logo";
import { RepoSidebar } from "./features/repos/RepoSidebar";
import { Explorer } from "./features/explorer/Explorer";
import { CloneModal } from "./features/CloneModal";
import { PullDiffModal } from "./features/forge/PullDiffModal";
import { NewPrModal } from "./features/forge/NewPrModal";
import { BlameView } from "./features/history/BlameView";
import { FileHistoryView } from "./features/history/FileHistoryView";
import { ProfilesPanel } from "./features/profiles/ProfilesPanel";
import { RepoView } from "./features/RepoView";
import { TerminalDock } from "./features/terminal/TerminalDock";
import { AgentSessionView } from "./features/agents/AgentSessionView";
import { CommandPalette } from "./features/palette/CommandPalette";
import { ShortcutsPanel } from "./features/shortcuts/ShortcutsPanel";
import { ForgePanel } from "./features/forge/ForgePanel";
import { SettingsPanel } from "./features/settings/SettingsPanel";
import { TopProgress, Toaster } from "./features/Feedback";
import { UpdateBanner } from "./features/UpdateBanner";
import { eventBinding, effectiveBindings, KEYMAP_ACTIONS } from "./lib/keymap";
import { useT } from "./i18n/useT";

const textEditingChords = new Set(["mod+a", "mod+c", "mod+v", "mod+x", "mod+y", "mod+z", "mod+shift+z"]);

export function App() {
  const t = useT();
  const loadRepos = useRepos((s) => s.loadRepos);
  const loadAgents = useRepos((s) => s.loadAgents);
  const loadSessions = useRepos((s) => s.loadSessions);
  const loadKeymap = useRepos((s) => s.loadKeymap);
  const loadLang = useRepos((s) => s.loadLang);
  const loadProfiles = useRepos((s) => s.loadProfiles);
  const loadAppearance = useRepos((s) => s.loadAppearance);
  const setSessionStatus = useRepos((s) => s.setSessionStatus);
  const refreshStatus = useRepos((s) => s.refreshStatus);
  const loadGraph = useRepos((s) => s.loadGraph);
  const toggleForge = useRepos((s) => s.toggleForge);
  const selected = useRepos((s) => s.selected);
  const openSessionId = useRepos((s) => s.openSessionId);
  const reposDrawerOpen = useRepos((s) => s.reposDrawerOpen);
  const openRepo = useRepos((s) => s.openRepo);
  const initRepo = useRepos((s) => s.initRepo);

  async function pickRepo() {
    const dir = await open({ directory: true, multiple: false, title: t("sidebar.openRepo") });
    if (typeof dir === "string") await openRepo(dir);
  }

  async function doInit() {
    const dir = await open({ directory: true, multiple: false, title: t("menu.initTitle") });
    if (typeof dir === "string") await initRepo(dir);
  }

  useEffect(() => {
    loadRepos();
    loadAgents();
    loadSessions();
    loadKeymap();
    loadLang();
    loadProfiles();
    loadAppearance();
  }, [loadRepos, loadAgents, loadSessions, loadKeymap, loadLang, loadProfiles, loadAppearance]);

  // Re-apply the palette when the OS theme changes while in "system" mode.
  useEffect(() => {
    const mq = window.matchMedia?.("(prefers-color-scheme: light)");
    if (!mq) return;
    const onChange = () => {
      const a = useRepos.getState().appearance;
      if (a.mode === "system") applyAppearance(a);
    };
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  useEffect(() => {
    let pending: { path: string; timeout: number; metadataChanged: boolean } | undefined;
    const unlisten = onFsChange((repoPath, metadataChanged) => {
      if (repoPath !== useRepos.getState().selected?.path) return;
      if (pending?.path === repoPath) {
        pending.metadataChanged ||= metadataChanged;
        return;
      }
      if (pending) window.clearTimeout(pending.timeout);
      const timeout = window.setTimeout(() => {
        const reloadMetadata = pending?.metadataChanged;
        pending = undefined;
        if (repoPath !== useRepos.getState().selected?.path) return;
        refreshStatus();
        loadGraph();
        if (reloadMetadata) {
          const state = useRepos.getState();
          state.loadBranches();
          state.loadStashes();
          state.loadTags();
          state.loadWorktrees();
        }
      }, 150);
      pending = { path: repoPath, timeout, metadataChanged };
    });
    const unlistenError = onFsError((repoPath, message, restart) => {
      if (repoPath === useRepos.getState().selected?.path) {
        useRepos.setState(restart ? { error: message, watchFailure: message } : { error: message });
      }
    });
    return () => {
      void unlisten.then((fn) => fn());
      void unlistenError.then((fn) => fn());
      if (pending) window.clearTimeout(pending.timeout);
    };
  }, [refreshStatus, loadGraph]);

  // Global shortcut dispatch driven by the editable keymap. Matching is on
  // physical key codes so non-Latin layouts (e.g. Cyrillic) still trigger.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return;
      // Let the shortcut-capture field (data-capturing) record chords itself.
      const target = e.target as HTMLElement | null;
      if (target?.dataset?.capturing) return;
      const chord = eventBinding(e);
      if (!chord) return;
      if (textEditingChords.has(chord) &&
        target?.closest("input, textarea, [contenteditable]:not([contenteditable='false']), .cm-content")) return;
      const st = useRepos.getState();
      const eff = effectiveBindings(st.keymap);
      const action = KEYMAP_ACTIONS.find((a) => eff[a.id] && eff[a.id] === chord);
      if (!action) return;
      if (action.needsRepo && !st.selected) return;
      e.preventDefault();
      st.runShortcut(action.id);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // Suppress the webview's default right-click menu (its "Reload" item) on the
  // app chrome, but keep it on text fields and terminals so Copy is available.
  // Custom in-app context menus call preventDefault + stopPropagation, so they
  // never reach this listener.
  useEffect(() => {
    const onCtx = (e: MouseEvent) => {
      const t = e.target as HTMLElement | null;
      if (t?.closest("input, textarea, [contenteditable='true'], [contenteditable=''], .xterm")) return;
      e.preventDefault();
    };
    document.addEventListener("contextmenu", onCtx);
    return () => document.removeEventListener("contextmenu", onCtx);
  }, []);

  // Native window-menu actions (File / GitMage). The Rust side emits "menu"
  // with the item id; we dispatch to the matching action here.
  useEffect(() => {
    const un = listen<string>("menu", (e) => {
      if (e.payload.startsWith("terminal_tab:")) {
        window.dispatchEvent(new CustomEvent("gitmage:terminal-tab", { detail: e.payload.slice("terminal_tab:".length) }));
        return;
      }
      const st = useRepos.getState();
      switch (e.payload) {
        case "open_repo":
          void pickRepo();
          break;
        case "close_repo":
          void st.closeRepo();
          break;
        case "init":
          void doInit();
          break;
        case "clone":
          st.setClone(true);
          break;
        case "settings":
          st.setSettings(true);
          break;
        case "profiles":
          st.setProfilesOpen(true);
          break;
        case "check_update":
          window.dispatchEvent(new CustomEvent("gitmage:check-update"));
          break;
        case "open_editor":
        case "open_zed":
        case "open_terminal":
        case "open_finder":
          if (st.selected) {
            const kinds = { open_editor: "editor", open_zed: "zed", open_terminal: "terminal", open_finder: "finder" } as const;
            const path = st.selected.path;
            void api.openIn(kinds[e.payload], path).catch((failure: unknown) => {
              if (useRepos.getState().selected?.path === path) useRepos.setState({ error: String(failure) });
            });
          }
          break;
      }
    });
    return () => {
      un.then((fn) => fn());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Live agent status (from Claude Code hooks) + process exit.
  useEffect(() => {
    const onStatus = listen<{ id: string; status: string }>("agent:status", (e) =>
      setSessionStatus(e.payload.id, e.payload.status),
    );
    const onExit = listen<string>("agent:exited", (e) => setSessionStatus(e.payload, "exited"));
    return () => {
      onStatus.then((fn) => fn());
      onExit.then((fn) => fn());
    };
  }, [setSessionStatus]);

  // The repos drawer can be collapsed, but stays forced-open while no repo is
  // selected so there's always a way to open one.
  const showDrawer = reposDrawerOpen || !selected;

  return (
    <div className="app">
      <TopProgress />
      <div className="app__workspace">
        {showDrawer && <RepoSidebar />}
        {selected && <Explorer />}
        <main className="main">
          {openSessionId ? (
            <AgentSessionView sessionId={openSessionId} />
          ) : selected ? (
            <RepoView />
          ) : (
            <div className="empty">
              <Logo size={64} />
              <h1>GitMage</h1>
              <p>{t("app.tagline")}</p>
              <button className="btn empty__cta" onClick={pickRepo}>
                {t("app.openCta")}
              </button>
              <button className="link-btn" onClick={() => toggleForge(true)}>{t("forge.integrations")}</button>
            </div>
          )}
          <TerminalDock />
        </main>
      </div>
      <CommandPalette />
      <ShortcutsPanel />
      <ForgePanel />
      <SettingsPanel />
      <CloneModal />
      <NewPrModal />
      <PullDiffModal />
      <RemoteMergePreview />
      <BlameView />
      <FileHistoryView />
      <ProfilesPanel />
      <Toaster />
      <UpdateBanner />
    </div>
  );
}
