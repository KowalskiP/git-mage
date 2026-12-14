import { AgentStatusTools } from "./AgentStatusTools";
import { WorktreeIndicators } from "../WorktreeIndicators";
import { AgentBaseSelect } from "./AgentBaseSelect";
import { StartAgentInWorktree } from "./StartAgentInWorktree";
import { matchesWorktree, worktreeFolder } from "../../lib/worktrees";
import { useEffect, useState } from "react";
import { useRepos } from "../../store/repos";
import { agentPendingPermissions, getSetting, setSetting, type AgentPermissionRequest } from "../../ipc/commands";
import { AgentPermission } from "./AgentPermission";
import { useAgentBranch } from "./useAgentBranch";
import { statusLabel } from "./status";
import { useT } from "../../i18n/useT";

const INTRO_SETTING = "agent.intro.dismissed";

export function AgentsPanel() {
  const t = useT();
  const agents = useRepos((s) => s.agents);
  const selected = useRepos((s) => s.selected);
  const sessions = useRepos((s) => s.sessions);
  const killSession = useRepos((s) => s.killSession);
  const openSession = useRepos((s) => s.openSession);
  const openSessionId = useRepos((s) => s.openSessionId);

  const sessionView = useRepos((s) => s.agentSessionView);
  const setSessionView = useRepos((s) => s.setAgentSessionView);
  const visibleSessions = sessions.filter((session) => {
    const statusMatches = sessionView.filter === "all" ||
      (sessionView.filter === "exited" ? session.status === "exited" : session.status !== "exited");
    return statusMatches && matchesWorktree(sessionView.query, session.branch, session.worktreePath);
  });
  if (sessionView.sort === "branch") {
    visibleSessions.sort((left, right) => left.branch.localeCompare(right.branch)
      || left.worktreePath.localeCompare(right.worktreePath));
  } else {
    visibleSessions.sort((left, right) => right.id.localeCompare(left.id, undefined, { numeric: true }));
  }
  const [setup, setSetup] = useState("");
  const [permissions, setPermissions] = useState<AgentPermissionRequest[]>([]);
  const [permissionsUnavailable, setPermissionsUnavailable] = useState(false);
  const hasPromptSession = sessions.some((session) =>
    (session.agentId === "codex" || session.agentId === "copilot") && session.status !== "exited");
  // Start hidden until the persisted flag loads, so dismissers never see a flash.
  const [introDismissed, setIntroDismissed] = useState(true);

  useEffect(() => {
    if (!hasPromptSession) {
      setPermissions([]);
      setPermissionsUnavailable(false);
      return;
    }
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        const requests = await agentPendingPermissions();
        if (active) {
          setPermissions(requests);
          setPermissionsUnavailable(false);
        }
      } catch {
        if (active) setPermissionsUnavailable(true);
      } finally {
        if (active) timer = setTimeout(poll, 750);
      }
    }
    void poll();
    return () => { active = false; clearTimeout(timer); };
  }, [hasPromptSession]);

  useEffect(() => {
    getSetting("agent.setup").then((v) => setSetup(v ?? ""));
    getSetting(INTRO_SETTING).then((v) => setIntroDismissed(v === "1"));
  }, []);

  const dismissIntro = () => {
    setIntroDismissed(true);
    setSetting(INTRO_SETTING, "1").catch(() => {});
  };

  if (!selected) {
    return <div className="agents-hint agents-hint--pad">{t("agents.selectRepo")}</div>;
  }

  return (
    <div className="agents-panel">
      {sessions.length === 0 && !introDismissed && (
        <div className="agents-intro">
          <span>{t("agents.intro")}</span>
          <button
            className="agents-intro__close"
            title={t("agents.introDismiss")}
            aria-label={t("agents.introDismiss")}
            onClick={dismissIntro}
          >
            ✕
          </button>
        </div>
      )}
      <AgentStatusTools compact />
      <NewAgentSession key={selected.path} path={selected.path} />

      <details className="agents-section">
        <summary>{t("agents.existingWorktree")}</summary>
        <StartAgentInWorktree key={selected.path} />
      </details>

      <details className="agents-section setup-section">
        <summary>{t("agents.setup")}</summary>
        <textarea
          className="setup-textarea"
          placeholder={"# run in the worktree before the agent\nnpm install"}
          value={setup}
          rows={3}
          onChange={(e) => setSetup(e.target.value)}
          onBlur={() => setSetting("agent.setup", setup)}
        />
        <div className="agents-hint">{t("agents.setupHint")}</div>
      </details>

      {sessions.length > 0 && (
        <div className="agents-section">
          <h3>
            {t("agents.sessions")} ({sessions.length})
          </h3>
          <input className="exp-search" type="search" value={sessionView.query}
            aria-label={t("worktrees.search")} placeholder={t("worktrees.search")}
            onChange={(event) => setSessionView({ query: event.target.value })} />
          <select className="rebase-action" value={sessionView.sort} aria-label={t("agents.sessionSort")}
            onChange={(event) => setSessionView({ sort: event.target.value === "branch" ? "branch" : "recent" })}>
            <option value="recent">{t("sidebar.recent")}</option>
            <option value="branch">{t("agents.sortByBranch")}</option>
          </select>
          <select className="rebase-action" value={sessionView.filter} aria-label={t("agents.sessionFilter")}
            onChange={(event) => {
              const filter = event.target.value;
              if (filter === "all" || filter === "active" || filter === "exited") setSessionView({ filter });
            }}>
            <option value="all">{t("agents.filterAll")}</option>
            <option value="active">{t("agents.filterActive")}</option>
            <option value="exited">{t("agents.filterExited")}</option>
          </select>
          {visibleSessions.length === 0 && <p className="agents-hint">{t("agents.noMatchingSessions")}</p>}
          <ul className="session-list">
            {visibleSessions.map((s) => (
              <li
                key={s.id}
                className={"session-row" + (s.id === openSessionId ? " session-row--active" : "")}
                onClick={() => openSession(s.id)}
              >
                <span className={"session-dot session-dot--" + s.status} />
                <div className="session-info">
                  <span className="session-branch">{s.branch}</span>
                  {worktreeFolder(s.worktreePath) !== s.branch && (
                    <small className="session-agent" title={s.worktreePath}>{worktreeFolder(s.worktreePath)}</small>
                  )}
                  <span className="session-agent">
                    {s.agentName} · {statusLabel(s.status)}
                    <WorktreeIndicators path={s.worktreePath} />
                  </span>
                  {permissions.filter((request) => request.sessionId === s.id).map((request) => (
                    <AgentPermission key={JSON.stringify([request.id, request.fingerprint])}
                      request={request} unavailable={permissionsUnavailable} openTerminal={() => openSession(s.id)} />
                  ))}
                </div>
                {s.status === "needs-input" && (
                  <button className="link-btn" onClick={(event) => {
                    event.stopPropagation();
                    openSession(s.id);
                  }}>{t("agents.openPrompt")}</button>
                )}
                <button
                  className="link-btn link-btn--danger"
                  onClick={(e) => {
                    e.stopPropagation();
                    killSession(s.id);
                  }}
                >
                  {t("agents.kill")}
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}

      <div className="agents-section">
        <h3>{t("agents.detected")}</h3>
        <ul className="agent-list">
          {agents.map((a) => (
            <li
              key={a.id}
              className={"agent-chip" + (a.available ? " agent-chip--on" : "")}
              title={a.path ?? "not installed"}
            >
              <span className="agent-dot" />
              {a.name}
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

function suggestedBranch(ref: string) {
  const name = ref.replace(/^refs\/(heads|remotes|tags)\//, "")
    .replace(/[^a-zA-Z0-9_-]+/g, "-").slice(0, 40);
  return `agent-${name}-${crypto.randomUUID().slice(0, 8)}`;
}

function NewAgentSession({ path }: { path: string }) {
  const t = useT();
  const available = useRepos((s) => s.agents).filter((agent) => agent.available);
  const newSession = useRepos((s) => s.newSession);
  const busy = useRepos((s) => s.busy);
  const [initialBranch] = useState(() => suggestedBranch("HEAD"));
  const [customize, setCustomize] = useState(false);
  const [agentId, setAgentId] = useState("");
  const [base, setBase] = useState("HEAD");
  const quickBranch = useAgentBranch(path, initialBranch);
  const branch = useAgentBranch(customize ? path : undefined);
  const preferred = useRepos((s) => s.defaultAgent);
  const defaultAgent = preferred === "shell" || available.some((agent) => agent.id === preferred)
    ? preferred : available[0]?.id ?? "shell";
  const effectiveAgent = agentId === "shell" || available.some((agent) => agent.id === agentId)
    ? agentId : defaultAgent;

  function open() {
    setAgentId("");
    setBase("HEAD");
    branch.setValue(quickBranch.branch);
    setCustomize(true);
  }

  function changeBase(ref: string) {
    setBase(ref);
    branch.setValue(suggestedBranch(ref));
  }

  async function start(agent: string, name: string, ref: string) {
    if (busy || (customize ? !branch.ready : !quickBranch.ready)) return;
    if (await newSession(agent, name, ref)) {
      const next = suggestedBranch("HEAD");
      quickBranch.setValue(next);
      setCustomize(false);
    }
  }

  return (
    <div className="agents-section">
      <h3>{t("agents.newSession")}</h3>
      <button className="tbtn" disabled={!!busy} onClick={open}>{t("agents.configureSession")}</button>
      <button className="tbtn tbtn--primary" disabled={!quickBranch.ready || !!busy}
        title={t("agents.quickStart")} aria-label={t("agents.quickStart")}
        onClick={() => start(defaultAgent, quickBranch.branch, "HEAD")}>⚡</button>
      {quickBranch.error && <div className="agents-hint" role="alert">{quickBranch.error}</div>}
      {customize && (
        <div className="modal-backdrop" onClick={() => { if (!busy) setCustomize(false); }} onKeyDown={(event) => {
          if (event.key === "Escape" && !busy) setCustomize(false);
        }}>
          <section className="modal" role="dialog" aria-modal="true" aria-label={t("agents.newSession")}
            onClick={(event) => event.stopPropagation()}>
            <h2>{t("agents.newSession")}</h2>
            <div className="new-session">
              <select
                className="rebase-action"
                value={effectiveAgent}
                aria-label={t("agents.codingAgent")}
                disabled={!!busy}
                onChange={(e) => setAgentId(e.target.value)}
              >
                <option value="shell">{t("agents.shellOnly")}</option>
                {available.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.name}
                  </option>
                ))}
              </select>
              <AgentBaseSelect value={base} disabled={!!busy}
                onChange={changeBase} />
              <input
                autoFocus
                className="new-branch__input"
                placeholder={t("agents.branchPh")}
                value={branch.value}
                aria-invalid={!!branch.error}
                disabled={!!busy}
                onChange={(e) => branch.setValue(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && start(effectiveAgent, branch.branch, base)}
              />
              <button className="tbtn tbtn--primary" disabled={!branch.ready || !!busy} onClick={() => start(effectiveAgent, branch.branch, base)}>
                {t(branch.pending ? "common.loading" : "agents.start")}
              </button>
            </div>
            {branch.error && <div className="agents-hint" role="alert">{branch.error}</div>}
            <div className="modal-actions">
              <button className="tbtn" disabled={!!busy} onClick={() => setCustomize(false)}>
                {t("common.cancel")}
              </button>
            </div>
          </section>
        </div>
      )}
    </div>
  );
}
