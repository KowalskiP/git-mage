import { useRepos } from "../store/repos";
import { useT } from "../i18n/useT";
import { openIn } from "../ipc/commands";
import { Icon } from "./Icon";

/**
 * Lean top bar. Branch switching, remotes, stashes, worktrees, PRs etc. now
 * live in the explorer sidebar; fetch/pull/push/stash sit above the graph. What
 * remains here is global chrome: busy state, command palette, settings, terminal.
 */
export function Toolbar() {
  const t = useT();
  const path = useRepos((s) => s.selected?.path);
  const busy = useRepos((s) => s.busy);
  const showTerminal = useRepos((s) => s.showTerminal);
  const toggleTerminal = useRepos((s) => s.toggleTerminal);
  const setPalette = useRepos((s) => s.setPalette);
  const toggleForge = useRepos((s) => s.toggleForge);
  const setSettings = useRepos((s) => s.setSettings);

  return (
    <div className="toolbar">
      <div className="toolbar__spacer" />

      {busy && <span className="toolbar__busy">{busy}</span>}

      <button className="gbtn" onClick={() => setPalette(true)} title="Command palette (⌘K)">
        <Icon name="palette" size={17} />
        <span>⌘K</span>
      </button>

      <button className="gbtn" onClick={() => toggleForge(true)}>{t("forge.integrations")}</button>

      <button className="gbtn" onClick={() => setSettings(true)} title={t("toolbar.settings")}>
        <Icon name="settings" size={17} />
        <span>{t("toolbar.settings")}</span>
      </button>

      {path && (
        <button className="gbtn" onClick={() => {
          void openIn("terminal", path).catch((error: unknown) => {
            if (useRepos.getState().selected?.path === path) useRepos.setState({ error: String(error) });
          });
        }}>
          {t("toolbar.externalTerminal")}
        </button>
      )}

      <button
        className={"gbtn" + (showTerminal ? " gbtn--on" : "")}
        onClick={toggleTerminal}
        title="Toggle embedded terminal"
      >
        <Icon name="terminal" size={17} />
        <span>Terminal</span>
      </button>
    </div>
  );
}
