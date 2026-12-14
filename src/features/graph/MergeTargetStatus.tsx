import { useEffect, useState } from "react";
import { useT } from "../../i18n/useT";
import { getSetting, previewRemoteMerge, remoteMergeRelation, setSetting, type RemoteMergeRelation } from "../../ipc/commands";
import { splitRemoteBranch } from "../../lib/remotes";
import { useRepos } from "../../store/repos";
import { TeamConflictStatus } from "./TeamConflictStatus";

export function MergeTargetStatus({ path }: { path: string }) {
  const t = useT();
  const branches = useRepos((state) => state.branchTree.remote);
  const branch = useRepos((state) => state.status?.branch);
  const graphTip = useRepos((state) => state.graph[0]);
  const showPreview = useRepos((state) => state.setRemoteMergePreview);
  const remotes = useRepos((state) => state.remotes);
  const busy = useRepos((state) => state.busy);
  const forge = useRepos((state) => state.forge);
  const openPullForm = useRepos((state) => state.setPrOpen);
  const hasBranch = !!branch;
  const key = `conflict.target.${path}`;
  const [target, setTarget] = useState<string>();
  const [saving, setSaving] = useState(false);
  const [settingsError, setSettingsError] = useState("");
  const [result, setResult] = useState<{
    target: string; branch: string; tip: typeof graphTip; branches: typeof branches; relation?: RemoteMergeRelation; conflict?: boolean; error?: string;
  }>();

  useEffect(() => {
    if (!hasBranch) return;
    let active = true;
    void getSetting(key).then(
      (saved) => { if (active) setTarget(saved ?? ""); },
      (error: unknown) => { if (active) setSettingsError(String(error)); },
    );
    return () => { active = false; };
  }, [key, hasBranch]);

  const configured = !!target && branches.includes(target);
  useEffect(() => {
    if (!target || !branch || !configured) return;
    let active = true;
    void (async () => {
      try {
        const relation = await remoteMergeRelation(path, target, branch);
        if (!active) return;
        const conflict = relation === "diverged" && (await previewRemoteMerge(path, target, branch, true)).conflicts;
        if (active) setResult({ target, branch, tip: graphTip, branches, relation, conflict });
      } catch (error) {
        if (active) setResult({ target, branch, tip: graphTip, branches, error: String(error) });
      }
    })();
    return () => { active = false; };
  }, [path, target, branch, configured, graphTip, branches]);

  async function changeTarget(remote: string) {
    setSaving(true);
    setSettingsError("");
    try {
      await setSetting(key, remote);
      setResult(undefined);
      setTarget(remote);
    } catch (error) {
      setSettingsError(String(error));
    } finally {
      setSaving(false);
    }
  }

  if (!branch || (!branches.length && !target && !settingsError)) return null;
  const current = configured && result?.target === target && result?.branch === branch ? result : undefined;
  const checking = configured && (current?.tip !== graphTip || current?.branches !== branches);
  const canUpdate = !!target && current?.relation && current.relation !== "contained";

  const remoteNames = remotes.map(({ name }) => name);
  const forgeRemote = forge?.remoteName;
  const targetRef = target && splitRemoteBranch(target, remoteNames);
  const pullTarget = !checking && !busy && current?.conflict === false && forge?.hasToken
    && targetRef && targetRef.remote === forgeRemote && targetRef.branch !== branch
    && branches.includes(`${forgeRemote}/${branch}`) ? targetRef.branch : null;

  return (
    <div className="merge-target-status" aria-busy={checking}>
      <label>
        {t("merge.target")} {" "}
        <select value={target ?? ""} title={target || undefined} disabled={target === undefined || saving}
          onChange={(event) => void changeTarget(event.target.value)}>
          <option value="">{t("merge.targetNone")}</option>
          {target && !configured && <option value={target}>{target}</option>}
          {branches.map((remote) => <option key={remote} value={remote}>{remote}</option>)}
        </select>
      </label>
      {settingsError && <span role="alert">{settingsError}</span>}
      {target && !configured && <span role="status">{t("merge.targetMissing")}</span>}
      {current?.error && <span role="status">{current.error}</span>}
      {current?.conflict === false && !canUpdate && <span role="status" title={t("merge.previewClean")}>
        {t("merge.targetClean")}
      </span>}
      {(canUpdate || current?.error) && target && (
        <button className="gbtn" title={current.error ? undefined : t(current.conflict ? "merge.previewConflict" : "merge.previewClean")}
          onClick={() => showPreview({ path, remote: target, into: branch })}>
          {t(current.error ? "merge.preview" : current.conflict ? "merge.targetConflict" : "merge.targetClean")}
        </button>
      )}
      {pullTarget && <button type="button" className="gbtn" onClick={() => openPullForm(true, pullTarget)}>
        {t("pr.title")}
      </button>}
      {configured && target && (
        <TeamConflictStatus path={path} target={target} branch={branch} targetConflict={current?.conflict === true} />
      )}
    </div>
  );
}
