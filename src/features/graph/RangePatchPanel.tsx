import { useEffect, useState } from "react";
import { AiDraftPanel } from "../AiDraftPanel";
import { CommitPlanPreview } from "../CommitPlanPreview";
import { useT } from "../../i18n/useT";
import { useDiffSearch } from "../useDiffSearch";
import { aiHistoryPlan, rangePatch } from "../../ipc/commands";
import { useRepos } from "../../store/repos";
import type { RepoStatus } from "../../types/git";
import { savePatch } from "./patchExport";

export interface CommitRange {
  commits: string[];
  workingTree: boolean;
  continuous: boolean;
}

export function RangePatchPanel({ path, commits, workingTree, continuous, onClose }: CommitRange & {
  path: string;
  onClose: () => void;
}) {
  const t = useT();
  const workingStatus = useRepos((s) => workingTree ? s.status : null);
  const [result, setResult] = useState<{ bytes: number[]; text: string; status: RepoStatus | null }>();
  const patch = result?.status === workingStatus ? result : undefined;
  const search = useDiffSearch<HTMLPreElement>(patch);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const [compose, setCompose] = useState(false);
  const canCompose = continuous && !workingTree && commits.length > 1;
  const unsupported = !continuous && (workingTree || commits.length > 2);

  useEffect(() => {
    if (unsupported) return;
    let cancelled = false;
    setError("");
    void rangePatch(path, commits, workingTree).then(
      (bytes) => {
        if (!cancelled) {
          setResult({ bytes, text: new TextDecoder().decode(Uint8Array.from(bytes)), status: workingStatus });
        }
      },
      (failure: unknown) => { if (!cancelled) setError(String(failure)); },
    );
    return () => { cancelled = true; };
  }, [path, commits, workingTree, unsupported, workingStatus]);

  async function exportPatch() {
    if (!patch?.bytes.length || saving) return;
    setSaving(true);
    setError("");
    try {
      await savePatch(patch.bytes);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="detail-panel range-patch-panel" aria-labelledby="range-patch-title"
      onKeyDown={(event) => {
        search.onKeyDown(event);
        if (!event.defaultPrevented && event.key === "Escape") onClose();
      }}>
      <h3 id="range-patch-title">{t("graph.rangeDiff")}</h3>
      <p>{commits[commits.length - 1].slice(0, 7)} → {workingTree ? "WIP" : commits[0].slice(0, 7)}</p>
      {error && <div role="alert">{error}</div>}
      {search.searchBar}
      {patch && <pre ref={search.viewport} tabIndex={0} autoFocus>
        {patch.text ? <span data-diff-text>{patch.text}</span> : t("graph.emptyRange")}
      </pre>}
      {unsupported && <p role="status">{t("graph.nonConsecutiveRange")}</p>}
      {!unsupported && !patch && !error && <p role="status">{t("common.loading")}</p>}
      {compose && canCompose && (
        <AiDraftPanel createDraft={(model, progress) => aiHistoryPlan(path, model, commits, progress)}
          generateLabel={t("commit.generatePlan")}
          renderDraft={(plan) => <CommitPlanPreview key={JSON.stringify(plan)} path={path}
            plan={plan} onApplied={onClose} />} />
      )}
      <div className="modal-actions">
        {canCompose && <button className="btn" aria-expanded={compose}
          onClick={() => setCompose((value) => !value)}>{t("commit.compose")}</button>}
        <button className="btn" disabled={!patch?.bytes.length || saving}
          onClick={() => void exportPatch()}>{t("graph.savePatch")}</button>
        <button className="btn" onClick={onClose}>{t("common.cancel")}</button>
      </div>
    </section>
  );
}
