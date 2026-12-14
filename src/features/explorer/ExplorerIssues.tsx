import { useEffect, useState } from "react";
import { useT } from "../../i18n/useT";
import { openExternal } from "../../ipc/commands";
import { useRepos } from "../../store/repos";
import type { ForgeIssue } from "../../types/git";
import { IssueAgentLauncher } from "../forge/IssueAgentLauncher";

export function ExplorerIssues({ path }: { path: string }) {
  const t = useT();
  const issues = useRepos((s) => s.issues);
  const { loading, error: listError } = useRepos((s) => s.forgeLists.issues);
  const error = useRepos((s) => s.error);
  const canStartAgent = useRepos((s) => s.agents.some((agent) => agent.available));
  const [action, setAction] = useState<{ issue: ForgeIssue; mode: "agent" | "branch" }>();

  useEffect(() => {
    const state = useRepos.getState();
    if (state.selected?.path === path && !state.forgeLists.issues.loaded && !state.issues.length) {
      void state.loadIssues();
    }
  }, [path]);

  return (
    <>
      {loading && !issues.length && <div className="exp-empty" role="status">{t("common.loading")}</div>}
      {!loading && listError && <div className="exp-empty" role="alert">{listError}</div>}
      {!loading && !listError && !issues.length && <div className="exp-empty">{t("forge.noIssues")}</div>}
      {issues.map((issue) => (
        <div className="exp-row" key={issue.number}>
          <button type="button" className="link-btn exp-pr__title" title={issue.title}
            onClick={() => void openExternal(issue.url)}>#{issue.number} {issue.title}</button>
          <span className="exp-row__actions">
            <button type="button" className="link-btn" onClick={() => setAction({ issue, mode: "branch" })}>
              {t("forge.createIssueBranch")}
            </button>
            {canStartAgent && <button type="button" className="link-btn"
              onClick={() => setAction({ issue, mode: "agent" })}>{t("agents.start")}</button>}
          </span>
        </div>
      ))}
      {action && (
        <div className="modal-backdrop" onClick={() => setAction(undefined)}>
          <div className="modal" role="dialog" aria-modal="true"
            aria-label={t(action.mode === "agent" ? "agents.start" : "forge.createIssueBranch")}
            onClick={(event) => event.stopPropagation()}
            onKeyDown={(event) => { if (event.key === "Escape") setAction(undefined); }}>
            {error && <div role="alert">{error}</div>}
            <IssueAgentLauncher key={JSON.stringify([action.issue.number, action.mode])} mode={action.mode}
              issue={{ key: `#${action.issue.number}`, summary: action.issue.title,
                description: action.issue.description, url: action.issue.url }}
              initialBranch={`issue-${action.issue.number}`}
              onStart={() => setAction(undefined)} onCancel={() => setAction(undefined)} />
          </div>
        </div>
      )}
    </>
  );
}
