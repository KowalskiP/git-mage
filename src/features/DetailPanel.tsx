import { type MouseEvent, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useRepos } from "../store/repos";
import { aiCommitDraft, aiCommitPlan, commitDetail as fetchDetail, discardAll, discardStaged, hasStagedDiscard, ignoreAndUntrack, undoStagedDiscard } from "../ipc/commands";
import { ask } from "@tauri-apps/plugin-dialog";
import { ContextMenu } from "./ContextMenu";
import { CommitPlanPreview } from "./CommitPlanPreview";
import type { CommitDetail, FileEntry } from "../types/git";
import { DraftText, AiDraftPanel } from "./AiDraftPanel";
import { FileTree } from "./FileTree";
import { useT } from "../i18n/useT";

interface Props {
  onOpenFile: (file: string, sha: string, wip: boolean, staged: boolean, oldPath?: string) => void;
  onOpenConflict: (file: string) => void;
  selectedFile: string | null;
}

const STATUS_KEY: Record<string, string> = {
  M: "status.modified",
  A: "status.added",
  D: "status.deleted",
  R: "status.renamed",
  C: "status.copied",
  T: "status.typeChanged",
};

const code = (status: string) => (status === "??" ? "U" : status[0]);

function Section({ title, count, children }: { title: string; count: number; children: ReactNode }) {
  if (count === 0) return null;
  return (
    <section className="status-section">
      <h3>
        {title} <span className="count">{count}</span>
      </h3>
      {children}
    </section>
  );
}

function CommitBox() {
  const t = useT();
  const repoPath = useRepos((s) => s.selected?.path);
  const staged = useRepos((s) => s.status?.staged);
  const stagedCount = staged?.length ?? 0;
  const commit = useRepos((s) => s.commit);
  const repoBusy = useRepos((s) => s.busy);
  const messageInput = useRef<HTMLTextAreaElement>(null);
  const [msg, setMsg] = useState("");
  const [amend, setAmend] = useState(false);
  const [showPlan, setShowPlan] = useState(false);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const canCommit = (stagedCount > 0 || amend) && msg.trim().length > 0;

  async function doCommit() {
    setBusy(true);
    setErr(null);
    try {
      await commit(msg, amend);
      setMsg("");
      setAmend(false);
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="commit-box">
      <div className="commit-content">
        <textarea
          ref={messageInput}
          className="commit-msg"
          placeholder="Commit message"
          value={msg}
          rows={3}
          onChange={(e) => setMsg(e.target.value)}
        />
        {err && <div className="commit-err">{err}</div>}
        {repoPath && stagedCount > 0 && !amend && (
          <>
            {stagedCount > 1 && (
              <button type="button" className="link-btn" aria-expanded={showPlan}
                onClick={() => setShowPlan((value) => !value)}>{t("commit.compose")}</button>
            )}
            {showPlan && stagedCount > 1 ? (
              <AiDraftPanel key={JSON.stringify([repoPath, staged])}
                createDraft={(model, progress) => aiCommitPlan(repoPath, model, progress)}
                generateLabel={t("commit.generatePlan")}
                renderDraft={(plan) => <CommitPlanPreview key={JSON.stringify(plan)} path={repoPath}
                  plan={plan} onApplied={() => { setShowPlan(false); setMsg(""); }} />} />
            ) : (
              <AiDraftPanel key={JSON.stringify([repoPath, staged, "message"])}
                createDraft={async (model) => ({ body: await aiCommitDraft(repoPath, model) })}
                renderDraft={(draft) => <DraftText body={draft.body} />}
                onApply={(draft) => { setMsg(draft.body); messageInput.current?.focus(); }} />
            )}
          </>
        )}
      </div>
      <div className="commit-actions">
        <label className="amend">
          <input type="checkbox" checked={amend} onChange={(e) => setAmend(e.target.checked)} />
          Amend
        </label>
        <button className="btn" disabled={!canCommit || busy || !!repoBusy} onClick={doCommit}>
          {busy ? "Committing…" : amend ? "Amend commit" : `Commit ${stagedCount} file${stagedCount === 1 ? "" : "s"}`}
        </button>
      </div>
    </div>
  );
}

export function DetailPanel({ onOpenFile, onOpenConflict, selectedFile }: Props) {
  const t = useT();
  const selectedSha = useRepos((s) => s.selectedSha);
  const graph = useRepos((s) => s.graph);
  const status = useRepos((s) => s.status);
  const submodules = useRepos((s) => s.submodules);
  const repoPath = useRepos((s) => s.selected?.path);
  const stage = useRepos((s) => s.stage);
  const unstage = useRepos((s) => s.unstage);
  const stageAll = useRepos((s) => s.stageAll);
  const unstageAll = useRepos((s) => s.unstageAll);
  const resolveConflict = useRepos((s) => s.resolveConflict);
  const markConflictResolved = useRepos((s) => s.markConflictResolved);
  const repoBusy = useRepos((s) => s.busy);
  const mergeContinue = useRepos((s) => s.mergeContinue);
  const mergeAbort = useRepos((s) => s.mergeAbort);
  const rebaseContinue = useRepos((s) => s.rebaseContinue);
  const rebaseAbort = useRepos((s) => s.rebaseAbort);
  const sequencerContinue = useRepos((s) => s.sequencerContinue);
  const sequencerAbort = useRepos((s) => s.sequencerAbort);

  const [marked, setMarked] = useState<Set<string>>(new Set());
  const [fileMenu, setFileMenu] = useState<{ x: number; y: number; files: string[] }>();
  useEffect(() => {
    setMarked(new Set());
    setFileMenu(undefined);
  }, [repoPath]);

  const [discardRepo, setDiscardRepo] = useState<string>();
  useEffect(() => {
    let active = true;
    if (repoPath) {
      void hasStagedDiscard(repoPath).then(
        (available) => { if (active) setDiscardRepo(available ? repoPath : undefined); },
        () => { if (active) setDiscardRepo(undefined); },
      );
    }
    return () => { active = false; };
  }, [repoPath]);

  function markFile(path: string) {
    setMarked((previous) => {
      const next = new Set(previous);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  }

  function showFileMenu(event: MouseEvent, path: string) {
    event.preventDefault();
    event.stopPropagation();
    const visible = new Set([...status?.staged ?? [], ...status?.unstaged ?? [], ...status?.untracked ?? []]
      .map((entry) => entry.path));
    const files = marked.has(path) ? [...marked].filter((file) => visible.has(file)) : [path];
    setFileMenu({ x: event.clientX, y: event.clientY, files });
  }

  async function ignoreFiles(files: string[]) {
    if (!repoPath || !files.length || useRepos.getState().busy) return;
    try {
      if (!await ask(t("ignore.confirm", { n: files.length }), { kind: "warning", title: t("ignore.action") })) return;
      const state = useRepos.getState();
      if (state.selected?.path !== repoPath || state.busy) return;
      useRepos.setState({ busy: t("ignore.action"), error: null });
      try {
        await ignoreAndUntrack(repoPath, files);
        setMarked(new Set());
      } finally {
        const current = useRepos.getState();
        if (current.selected?.path === repoPath) await Promise.all([current.refreshStatus(), current.loadGraph()]);
        useRepos.setState({ busy: null });
      }
    } catch (failure) {
      useRepos.setState({ error: String(failure) });
    }
  }

  const menuStaged = fileMenu?.files.map((file) => status?.staged.find((entry) => entry.path === file));

  async function discardWorkingChanges() {
    if (!repoPath || useRepos.getState().busy) return;
    const label = t("discard.all");
    try {
      if (!await ask(t("discard.confirmAll"), { kind: "warning", title: label })) return;
      const state = useRepos.getState();
      if (state.selected?.path !== repoPath || state.busy) return;
      useRepos.setState({ busy: label, error: null });
      try {
        await discardAll(repoPath);
        setMarked(new Set());
      } finally {
        const current = useRepos.getState();
        try {
          if (current.selected?.path === repoPath) {
            await Promise.all([current.refreshStatus(), current.loadGraph(), current.loadSubmodules()]);
          }
        } finally {
          useRepos.setState({ busy: null });
        }
      }
    } catch (failure) {
      useRepos.setState({ error: String(failure) });
    }
  }

  async function changeStagedDiscard(entries?: FileEntry[]) {
    if (!repoPath || useRepos.getState().busy) return;
    const label = t(entries ? "discard.staged" : "discard.undo");
    try {
      if (entries && !await ask(t("discard.confirm", { n: entries.length }), { kind: "warning", title: label })) return;
      const state = useRepos.getState();
      if (state.selected?.path !== repoPath || state.busy) return;
      useRepos.setState({ busy: label, error: null });
      try {
        if (entries) {
          const paths = entries.flatMap(({ path, status, oldPath }) =>
            status.startsWith("R") && oldPath ? [oldPath, path] : [path]);
          await discardStaged(repoPath, paths);
          setMarked(new Set());
        } else {
          await undoStagedDiscard(repoPath);
        }
      } finally {
        const current = useRepos.getState();
        try {
          if (current.selected?.path === repoPath) {
            await Promise.all([
              current.refreshStatus(),
              current.loadGraph(),
              hasStagedDiscard(repoPath).then(
                (available) => { if (useRepos.getState().selected?.path === repoPath) setDiscardRepo(available ? repoPath : undefined); },
                () => { if (useRepos.getState().selected?.path === repoPath) setDiscardRepo(undefined); },
              ),
            ]);
          }
        } finally {
          useRepos.setState({ busy: null });
        }
      }
    } catch (failure) {
      useRepos.setState({ error: String(failure) });
    }
  }

  const undoDiscardButton = repoPath && discardRepo === repoPath && (
    <button className="link-btn" disabled={!!repoBusy} onClick={() => void changeStagedDiscard()}>
      {t("discard.undo")}
    </button>
  );

  const changeActions = { marked, onMark: markFile, onFileMenu: showFileMenu };

  const [mode, setMode] = useState<"path" | "tree">("path");
  const [result, setResult] = useState<{
    path: string;
    sha: string;
    detail?: CommitDetail;
    error?: string;
  }>();

  const row = useMemo(() => graph.find((r) => r.sha === selectedSha) ?? null, [graph, selectedSha]);
  const hasRow = !!row;
  const isWip = row?.wip ?? false;

  const current = result?.path === repoPath && result?.sha === selectedSha ? result : undefined;
  const detail = current?.detail;
  const loading = !!repoPath && !!selectedSha && !isWip && !current;

  useEffect(() => {
    if (!repoPath || !selectedSha || !hasRow || isWip) {
      setResult(undefined);
      return;
    }
    let alive = true;
    fetchDetail(repoPath, selectedSha).then(
      (detail) => { if (alive) setResult({ path: repoPath, sha: selectedSha, detail }); },
      (failure: unknown) => { if (alive) setResult({ path: repoPath, sha: selectedSha, error: String(failure) }); },
    );
    return () => { alive = false; };
  }, [repoPath, selectedSha, hasRow, isWip]);

  const commitFiles = detail?.files ?? [];
  const commitGroups = useMemo(() => {
    const m = new Map<string, FileEntry[]>();
    for (const f of commitFiles) {
      const k = code(f.status);
      if (!m.has(k)) m.set(k, []);
      m.get(k)!.push(f);
    }
    return [...m.entries()].map(([k, files]) => ({
      title: STATUS_KEY[k] ? t(STATUS_KEY[k]) : k,
      files,
    }));
  }, [commitFiles, t]);

  if (!selectedSha || !row) {
    return <div className="detail-panel detail-panel--empty">{t("detail.selectCommit")}{undoDiscardButton}</div>;
  }

  const openUnstaged = (f: string) => {
    const files = isWip ? status?.unstaged : commitFiles;
    onOpenFile(f, selectedSha, isWip, false, files?.find((entry) => entry.path === f)?.oldPath);
  };
  const openStaged = (f: string) =>
    onOpenFile(f, selectedSha, isWip, true, status?.staged.find((entry) => entry.path === f)?.oldPath);
  const wipTotal = status
    ? status.staged.length + status.unstaged.length + status.untracked.length
    : 0;
  const headerCount = isWip ? wipTotal : commitFiles.length;
  const conflicted = status?.conflicted ?? [];
  const mergeInProgress = status?.mergeInProgress ?? false;
  const rebaseInProgress = status?.rebaseInProgress ?? false;
  const rebaseAbortOnly = status?.rebaseAbortOnly ?? false;
  const sequencer = status?.sequencer ?? "";
  const stageableSubmodules = status?.sequencerStageableSubmodules;
  const canStageAndContinue = !!stageableSubmodules?.length
    && stageableSubmodules.length === conflicted.length
    && conflicted.every(({ path }) => stageableSubmodules.includes(path));
  const opInProgress = mergeInProgress || rebaseInProgress || !!sequencer;
  const opLabel = sequencer || (rebaseInProgress ? "Rebase" : "Merge");
  const opContinue = sequencer
    ? sequencerContinue
    : rebaseInProgress
      ? rebaseContinue
      : mergeContinue;
  const opAbort = sequencer ? sequencerAbort : rebaseInProgress ? rebaseAbort : mergeAbort;
  const opContinueLabel = sequencer
    ? `Continue ${sequencer}`
    : rebaseInProgress
      ? "Continue rebase"
      : "Commit merge";

  return (
    <div className="detail-panel">
      <div className="detail-head">
        {isWip ? (
          <>
            <h3>{t("detail.workingDir")}</h3>
            <div className="detail-sub">
              {wipTotal} uncommitted change{wipTotal === 1 ? "" : "s"}
            </div>
          </>
        ) : (
          <>
            <h3 className="detail-summary">{detail?.summary ?? row.summary}</h3>
            {detail?.body && <pre className="detail-body">{detail.body}</pre>}
            <div className="detail-meta">
              <span>{detail?.author ?? row.author}</span>
              <span className="detail-sha">{row.sha.slice(0, 7)}</span>
              {detail?.signature && (
                <span
                  className={"sig-badge sig-badge--" + detail.signature}
                  title={
                    (detail.signer ? `Signed by ${detail.signer}` : "Signed") +
                    ` · signature ${detail.signature}`
                  }
                >
                  {detail.signature === "good" ? "🔏 Signed" : `🔏 ${detail.signature}`}
                </span>
              )}
            </div>
            {detail && (
              <div className="detail-sub">
                {new Date(detail.time * 1000).toLocaleString()}
                {detail.parents[0] ? ` · parent ${detail.parents[0].slice(0, 7)}` : ""}
              </div>
            )}
          </>
        )}
      </div>

      <div className="detail-toolbar">
        {undoDiscardButton}
        {isWip ? (
          <div className="bulk">
            <button className="link-btn" onClick={() => stageAll()}>
              Stage all
            </button>
            <button className="link-btn" onClick={() => unstageAll()}>
              Unstage all
            </button>
            <button className="link-btn link-btn--danger"
              disabled={!!repoBusy || opInProgress || !status || status.staged.length + status.unstaged.length === 0}
              onClick={() => void discardWorkingChanges()}>
              {t("discard.all")}
            </button>
          </div>
        ) : (
          <span className="detail-count">
            {headerCount} file{headerCount === 1 ? "" : "s"}
          </span>
        )}
        <div className="seg">
          <button
            className={"seg__btn" + (mode === "path" ? " seg__btn--on" : "")}
            onClick={() => setMode("path")}
          >
            {t("detail.path")}
          </button>
          <button
            className={"seg__btn" + (mode === "tree" ? " seg__btn--on" : "")}
            onClick={() => setMode("tree")}
          >
            {t("detail.tree")}
          </button>
        </div>
      </div>

      {opInProgress && (
        <div className="merge-banner">
          <span className="merge-banner__label">
            {t("op.inProgress", { op: opLabel })}
            {rebaseAbortOnly ? ` — ${t("op.rebaseAbortOnly")}` : conflicted.length > 0
              ? ` — ${t("op.conflictsLeft", { n: conflicted.length })}`
              : ` — ${t("op.allResolved")}`}
          </span>
          <div className="merge-banner__actions">
            <button className="tbtn" onClick={() => opAbort()}>
              {t("common.abort")}
            </button>
            {!rebaseAbortOnly && (
              <button
                className="tbtn tbtn--primary"
                disabled={conflicted.length > 0 && !canStageAndContinue}
                title={canStageAndContinue ? stageableSubmodules.join("\n") : undefined}
                onClick={() => canStageAndContinue ? sequencerContinue(stageableSubmodules) : opContinue()}
              >
                {canStageAndContinue ? t("op.stageContinue") : opContinueLabel}
              </button>
            )}
          </div>
        </div>
      )}

      <div className="detail-files" role="region" aria-label={t("detail.files")} tabIndex={0}>
        {loading ? (
          <div className="graph-msg">{t("common.loading")}</div>
        ) : current?.error ? (
          <div className="graph-msg" role="alert">{current.error}</div>
        ) : isWip ? (
          <>
            {conflicted.length > 0 && (
              <section className="status-section">
                <h3>
                  Conflicted <span className="count count--danger">{conflicted.length}</span>
                </h3>
                <ul className="file-list">
                  {conflicted.map((f) => (
                    <li
                      key={f.path}
                      className={"file-row" + (f.path === selectedFile ? " file-row--active" : "")}
                      title={f.path}
                    >
                      <span className="fstat fstat-D">!</span>
                      <span className="file-row__path" onClick={submodules.some(({ path }) => path === f.path)
                        ? undefined : () => onOpenConflict(f.path)}>
                        {f.path}
                      </span>
                      <span className="conflict-actions">
                        <button className="link-btn" disabled={!!repoBusy} onClick={() => resolveConflict(f.path, true)}>
                          ours
                        </button>
                        <button className="link-btn" disabled={!!repoBusy} onClick={() => resolveConflict(f.path, false)}>
                          theirs
                        </button>
                        <button
                          className="link-btn"
                          title="Mark resolved"
                          disabled={!!repoBusy}
                          onClick={() => markConflictResolved(f.path)}
                        >
                          ✓
                        </button>
                      </span>
                    </li>
                  ))}
                </ul>
              </section>
            )}
            <Section title="Staged" count={status?.staged.length ?? 0}>
              <FileTree
                files={status?.staged ?? []}
                mode={mode}
                selected={selectedFile}
                onSelect={openStaged}
                {...changeActions}
                action="unstage"
                onAction={(f) => unstage([f])}
              />
            </Section>
            <Section title="Unstaged" count={status?.unstaged.length ?? 0}>
              <FileTree
                files={status?.unstaged ?? []}
                mode={mode}
                selected={selectedFile}
                onSelect={openUnstaged}
                {...changeActions}
                action="stage"
                onAction={(f) => stage([f])}
              />
            </Section>
            <Section title="Untracked" count={status?.untracked.length ?? 0}>
              <FileTree
                files={status?.untracked ?? []}
                mode={mode}
                selected={selectedFile}
                onSelect={openUnstaged}
                {...changeActions}
                action="stage"
                onAction={(f) => stage([f])}
              />
            </Section>
            {wipTotal === 0 && <div className="clean">✓ Working tree clean</div>}
          </>
        ) : mode === "tree" ? (
          <FileTree files={commitFiles} mode="tree" selected={selectedFile} onSelect={openUnstaged} />
        ) : (
          <>
            {commitGroups.map((g) => (
              <Section key={g.title} title={g.title} count={g.files.length}>
                <FileTree files={g.files} mode="path" selected={selectedFile} onSelect={openUnstaged} />
              </Section>
            ))}
            {commitFiles.length === 0 && <div className="filetree-empty">{t("detail.noFiles")}</div>}
          </>
        )}
      </div>

      {isWip && <CommitBox key={repoPath} />}
      {isWip && fileMenu && (
        <ContextMenu x={fileMenu.x} y={fileMenu.y} onClose={() => setFileMenu(undefined)}
          items={[
            ...(menuStaged?.length && menuStaged.every((entry): entry is FileEntry => !!entry)
              ? [{ label: t("discard.staged"), onClick: () => void changeStagedDiscard(menuStaged) }]
              : []),
            { label: t("ignore.action"), onClick: () => void ignoreFiles(fileMenu.files) },
          ]} />
      )}
    </div>
  );
}
