import { useState } from "react";
import { ask } from "@tauri-apps/plugin-dialog";
import { useT } from "../i18n/useT";
import { applyCommitPlan, type CommitPlan } from "../ipc/commands";
import { useRepos } from "../store/repos";

export function CommitPlanPreview({ plan, path, onApplied }: {
  plan: CommitPlan;
  path: string;
  onApplied: () => void;
}) {
  const t = useT();
  const busy = useRepos((s) => s.busy);
  const [groups, setGroups] = useState(plan.groups);
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState("");
  const valid = groups.every(({ message }) => {
    const subject = message.trim().split("\n")[0];
    return subject.length > 0 && [...subject].length <= 100 && message.length <= 5_000;
  });

  async function apply() {
    if (!valid || !plan.branchRef || confirming || busy) return;
    setConfirming(true);
    setError("");
    try {
      if (!await ask(t(plan.history ? "commit.confirmRewrite" : "commit.confirmPlan", { n: groups.length }), { title: t("commit.applyPlan") })) return;
      const state = useRepos.getState();
      if (state.selected?.path !== path || state.busy) return;
      useRepos.setState({ busy: t("commit.applyPlan") });
      try {
        await applyCommitPlan(path, { ...plan, groups });
        onApplied();
      } finally {
        const current = useRepos.getState();
        if (current.selected?.path === path) {
          await Promise.all([current.refreshStatus(), current.loadGraph(), current.loadBranches()]);
        }
        useRepos.setState({ busy: null });
      }
    } catch (failure) {
      setError(String(failure));
    } finally {
      setConfirming(false);
    }
  }

  return (
    <>
      <ol className="commit-plan" aria-label={t("commit.compose")}>
        {groups.map((group, index) => (
          <li key={index}>
            <textarea className="commit-msg" rows={2} aria-label={t("commit.groupMessage", { n: index + 1 })}
              value={group.message} disabled={confirming || !!busy}
              onChange={(event) => {
                const message = event.target.value;
                setGroups((previous) => previous.map((item, position) => position === index ? { ...item, message } : item));
              }} />
            <ul>
              {group.changeIds.map((id) => {
                const change = plan.changes.find((item) => item.id === id);
                return change && <li key={id}>{change.status} · {change.paths.join(" → ")}</li>;
              })}
            </ul>
          </li>
        ))}
      </ol>
      {error && <div role="alert">{error}</div>}
      {!plan.branchRef && <p>{t("commit.planNeedsBranch")}</p>}
      <button type="button" className="tbtn tbtn--primary" disabled={!valid || !plan.branchRef || confirming || !!busy}
        onClick={() => void apply()}>{t("commit.applyPlan")}</button>
    </>
  );
}
