import { useEffect, useState } from "react";
import { previewRemoteMerge, type MergePreview } from "../ipc/commands";
import { useT } from "../i18n/useT";
import { PublishCloudPatchModal } from "./forge/PublishCloudPatchModal";
import { useRepos } from "../store/repos";

export function RemoteMergePreview() {
  const t = useT();
  const request = useRepos((state) => state.remoteMergePreview);
  const close = useRepos((state) => state.setRemoteMergePreview);
  const path = useRepos((state) => state.selected?.path);
  const branch = useRepos((state) => state.status?.branch);
  const ahead = useRepos((state) => state.status?.ahead ?? 0);
  const busy = useRepos((state) => state.busy);
  const graphTip = useRepos((state) => state.graph[0]);
  const remoteBranches = useRepos((state) => state.branchTree.remote);
  const [result, setResult] = useState<{
    request: typeof request;
    graphTip: typeof graphTip;
    remoteBranches: typeof remoteBranches;
    data?: MergePreview;
    error?: string;
  }>();
  const [publishRequest, setPublishRequest] = useState<typeof request>(null);
  const [copyResult, setCopyResult] = useState<{ preview: NonNullable<typeof result>; error?: string }>();

  useEffect(() => {
    if (!request || request.path !== path || request.into !== branch) return;
    let active = true;
    void previewRemoteMerge(request.path, request.remote, request.into).then(
      (data) => { if (active) setResult({ request, graphTip, remoteBranches, data }); },
      (failure: unknown) => { if (active) setResult({ request, graphTip, remoteBranches, error: String(failure) }); },
    );
    return () => { active = false; };
  }, [request, path, branch, graphTip, remoteBranches]);

  if (!request || request.path !== path || request.into !== branch) return null;
  if (publishRequest === request) {
    return <PublishCloudPatchModal path={request.path} commit={null}
      mergeTarget={{ branch: request.into, remote: request.teamTarget ?? request.remote }} onClose={() => setPublishRequest(null)} />;
  }
  const current = result?.request === request && result.graphTip === graphTip
    && result.remoteBranches === remoteBranches ? result : undefined;
  const files = current?.data?.files ?? [];
  async function copySummary() {
    if (!request || !current || !files.length) return;
    try {
      await navigator.clipboard.writeText([
        `${request.remote} → ${request.into}`,
        t("merge.previewConflict"),
        ...files,
      ].join("\n"));
      setCopyResult({ preview: current });
    } catch (error) {
      setCopyResult({ preview: current, error: String(error) });
    }
  }
  const apply = (action: "merge" | "rebase" | "push") => {
    const state = useRepos.getState();
    if (state.busy || state.remoteMergePreview !== request || state.selected?.path !== request.path
      || state.status?.branch !== request.into || !current?.data
      || state.graph[0] !== graphTip || state.branchTree.remote !== remoteBranches) return;
    close(null);
    if (action === "push") {
      if ((state.status?.ahead ?? 0) > 0) void state.push();
    } else {
      void state[action](`refs/remotes/${request.remote}`);
    }
  };
  return (
    <div className="modal-backdrop" onClick={() => close(null)}>
      <section className="modal pull-diff-modal" role="dialog" aria-modal="true" aria-labelledby="merge-preview-title"
        onClick={(event) => event.stopPropagation()} onKeyDown={(event) => {
          if (event.key === "Escape") close(null);
        }}>
        <h3 id="merge-preview-title">{t("merge.preview")}</h3>
        <p>{request.remote} → {request.into}</p>
        {current?.error && <div role="alert">{current.error}</div>}
        {!current && <p role="status">{t("common.loading")}</p>}
        {current?.data && (
          <>
            <p role="status">{t(current.data.conflicts ? "merge.previewConflict" : "merge.previewClean")}</p>
            {files.length > 0 && <pre tabIndex={0}>{files.join("\n")}</pre>}
          </>
        )}
        {copyResult && copyResult.preview === current && (
          <p role={copyResult.error ? "alert" : "status"}>{copyResult.error ?? t("merge.summaryCopied")}</p>
        )}
        <div className="modal-actions">
          {files.length > 0 && <button type="button" className="btn" onClick={() => void copySummary()}>{t("merge.copySummary")}</button>}
          {current?.data?.conflicts && <button type="button" className="btn" disabled={!!busy}
            onClick={() => setPublishRequest(request)}>{t("merge.publishBranchPatch")}</button>}
          {current?.data?.conflicts && request.teamTarget && ahead > 0 && (
            <button type="button" className="btn" disabled={!!busy}
              onClick={() => apply("push")}>{t("merge.pushBranch")}</button>
          )}
          {current?.data && <>
            <button type="button" className="btn" disabled={!!busy} onClick={() => apply("merge")}>{t("merge.applyTarget")}</button>
            <button type="button" className="btn" disabled={!!busy} onClick={() => apply("rebase")}>{t("merge.rebaseOntoTarget")}</button>
          </>}
          <button autoFocus className="btn" onClick={() => close(null)}>{t("common.cancel")}</button>
        </div>
      </section>
    </div>
  );
}
