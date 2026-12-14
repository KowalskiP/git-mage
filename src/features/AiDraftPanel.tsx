import { type ReactNode, useState } from "react";
import type { CommitPlanProgress } from "../ipc/commands";
import { useT } from "../i18n/useT";
import { AiModelPicker } from "./AiModelPicker";

export function DraftText({ title, body }: { title?: string; body: string }) {
  return (
    <>
      {title && <strong>{title}</strong>}
      <pre className="detail-body">{body}</pre>
    </>
  );
}

export function AiDraftPanel<Draft>({
  createDraft, renderDraft, onApply, generateLabel,
}: {
  createDraft: (model: string, onProgress: (stage: CommitPlanProgress) => void) => Promise<Draft>;
  renderDraft: (draft: Draft) => ReactNode;
  onApply?: (draft: Draft) => void;
  generateLabel?: string;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [model, setModel] = useState("");
  const [draft, setDraft] = useState<Draft>();
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const [progress, setProgress] = useState<CommitPlanProgress>();

  async function generate() {
    setLoading(true);
    setError("");
    setDraft(undefined);
    setProgress(undefined);
    try {
      setDraft(await createDraft(model, setProgress));
    } catch (failure) {
      setError(String(failure));
    } finally {
      setLoading(false);
    }
  }

  return (
    <div>
      {error && <div role="alert">{error}</div>}
      {open ? (
        <div className="forge-connect">
          <AiModelPicker disabled={loading} onModel={(selection) => {
            setModel(selection);
            setDraft(undefined);
            setError("");
          }} />
          {model && (
            <button type="button" className="tbtn" disabled={loading} onClick={() => void generate()}>
              {loading ? t("common.loading") : generateLabel ?? t("pr.generateDraft")}
            </button>
          )}
          {loading && progress && (
            <p className="detail-sub" role="status">
              {progress.stage === "generating"
                ? progress.commits
                  ? t("commit.planHistoryProgress", { commits: progress.commits, files: progress.files, hunks: progress.hunks })
                  : t("commit.planProgress", { files: progress.files, hunks: progress.hunks })
                : t(`commit.planStage.${progress.stage}`)}
            </p>
          )}
          {draft && (
            <>
              {renderDraft(draft)}
              {onApply && (
                <button type="button" className="tbtn"
                  onClick={() => {
                    onApply(draft);
                    setDraft(undefined);
                    setModel("");
                    setOpen(false);
                  }}>{t("pr.applyDraft")}</button>
              )}
            </>
          )}
        </div>
      ) : (
        <button type="button" className="tbtn" disabled={loading} onClick={() => setOpen(true)}>
          {t("ai.draft")}
        </button>
      )}
    </div>
  );
}
