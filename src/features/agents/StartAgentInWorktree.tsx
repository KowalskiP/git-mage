import { useState } from "react";
import { useT } from "../../i18n/useT";
import { worktreeFolder } from "../../lib/worktrees";
import { useRepos } from "../../store/repos";

export function StartAgentInWorktree({ fixedPath, onStarted, onCancel }: {
  fixedPath?: string;
  onStarted?: () => void;
  onCancel?: () => void;
}) {
  const t = useT();
  const agents = useRepos((s) => s.agents);
  const worktrees = useRepos((s) => s.worktrees);
  const busy = useRepos((s) => s.busy);
  const start = useRepos((s) => s.startAgentInWorktree);
  const [selectedAgent, setAgent] = useState("");
  const [selectedPath, setPath] = useState("");
  const available = agents.filter((agent) => agent.available);
  const preferred = useRepos((s) => s.defaultAgent);
  const agentId = available.find((agent) => agent.id === selectedAgent)?.id
    ?? available.find((agent) => agent.id === preferred)?.id ?? available[0]?.id;
  const path = fixedPath ?? (worktrees.some((tree) => tree.path === selectedPath) ? selectedPath : worktrees[0]?.path);

  if (!agentId || !path) return null;
  return (
    <form className="new-session" onSubmit={(event) => {
      event.preventDefault();
      if (!busy) void start(path, agentId).then((started) => {
        if (started) onStarted?.();
      });
    }}>
      {!fixedPath && (
        <select className="rebase-action" value={path} disabled={!!busy} aria-label={t("agents.worktree")}
          onChange={(event) => setPath(event.target.value)}>
          {worktrees.map((tree) => (
            <option key={tree.path} value={tree.path} title={tree.path}>
              {tree.branch ?? tree.head.slice(0, 7)} · {worktreeFolder(tree.path)}
            </option>
          ))}
        </select>
      )}
      <select className="rebase-action" value={agentId} disabled={!!busy} aria-label={t("agents.codingAgent")}
        onChange={(event) => setAgent(event.target.value)}>
        {available.map((agent) => <option key={agent.id} value={agent.id}>{agent.name}</option>)}
      </select>
      <button type="submit" className="tbtn" disabled={!!busy}>{t("agents.startHere")}</button>
      {onCancel && <button type="button" className="tbtn" onClick={onCancel}>{t("common.cancel")}</button>}
    </form>
  );
}
