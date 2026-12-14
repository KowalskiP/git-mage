import { StartAgentInWorktree } from "./StartAgentInWorktree";
import { useT } from "../../i18n/useT";
import { useRepos } from "../../store/repos";
import { AgentTerminal } from "./AgentTerminal";
import { statusLabel } from "./status";

export function AgentSessionView({ sessionId }: { sessionId: string }) {
  const t = useT();
  const sessions = useRepos((s) => s.sessions);
  const session = sessions.find((entry) => entry.id === sessionId);
  const tabs = session ? sessions.filter((entry) => entry.worktreePath === session.worktreePath)
    .sort((left, right) => left.id.localeCompare(right.id)) : [];
  const openSession = useRepos((s) => s.openSession);
  const killSession = useRepos((s) => s.killSession);

  return (
    <div className="agent-view">
      <div className="agent-view__bar">
        <span className="agent-view__title">
          {session?.agentName ?? "Agent"} · <span className="ref ref--local">{session?.branch}</span>
        </span>
        <span className={"agent-view__status agent-view__status--" + (session?.status ?? "running")}>
          {statusLabel(session?.status ?? "running")}
        </span>
        <div className="agent-view__actions">
          <button className="tbtn" onClick={() => openSession(null)}>
            Close
          </button>
          <button className="tbtn link-btn--danger" onClick={() => killSession(sessionId)}>
            Kill
          </button>
        </div>
      </div>
      {session && (
        <div className="agent-view__bar agent-view__subnav">
          <nav className="term-tabs" aria-label={t("agents.sessions")}>
            {tabs.map((tab, index) => (
              <button key={tab.id} type="button" className="term-tab__label"
                aria-pressed={tab.id === sessionId} onClick={() => openSession(tab.id)}>
                {tab.agentName} {index + 1} · {statusLabel(tab.status)}
              </button>
            ))}
          </nav>
          <StartAgentInWorktree key={session.worktreePath} fixedPath={session.worktreePath} />
        </div>
      )}
      {tabs.length ? tabs.map((tab) => (
        <AgentTerminal key={tab.id} sessionId={tab.id} visible={tab.id === sessionId} />
      )) : <AgentTerminal key={sessionId} sessionId={sessionId} visible />}
    </div>
  );
}
