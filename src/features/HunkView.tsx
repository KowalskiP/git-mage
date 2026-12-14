import { useEffect, useState } from "react";
import { useRepos } from "../store/repos";
import { ask } from "@tauri-apps/plugin-dialog";
import { useT } from "../i18n/useT";
import { discardHunk, fileHunks } from "../ipc/commands";
import { useDiffSearch } from "./useDiffSearch";
import type { Hunk } from "../types/git";

interface Props {
  repoPath: string;
  file: string;
  oldPath?: string;
  /** True when viewing the staged side (buttons unstage); false stages. */
  staged: boolean;
  onClose: () => void;
}

function lineClass(ln: string): string {
  if (ln.startsWith("+")) return "dl dl-add";
  if (ln.startsWith("-")) return "dl dl-del";
  return "dl";
}

export function HunkView({ repoPath, file, oldPath, staged, onClose }: Props) {
  const [hunks, setHunks] = useState<Hunk[] | null>(null);
  const [err, setErr] = useState("");
  const [discarding, setDiscarding] = useState(false);
  const [selectedLines, setSelectedLines] = useState<Record<number, number[]>>({});
  const t = useT();
  const search = useDiffSearch<HTMLDivElement>(hunks);
  const status = useRepos((s) => s.status);
  const stageHunk = useRepos((s) => s.stageHunk);
  const unstageHunk = useRepos((s) => s.unstageHunk);
  const stageFile = useRepos((s) => s.stage);
  const unstageFile = useRepos((s) => s.unstage);
  const openDifftool = useRepos((s) => s.openDifftool);
  const setBlameView = useRepos((s) => s.setBlameView);
  const setHistoryView = useRepos((s) => s.setHistoryView);

  useEffect(() => {
    if (oldPath) return;
    let active = true;
    setHunks(null);
    setSelectedLines({});
    setErr("");
    void fileHunks(repoPath, file, staged).then(
      (result) => { if (active) setHunks(result); },
      (error: unknown) => { if (active) setErr(String(error)); },
    );
    return () => { active = false; };
  }, [repoPath, file, staged, oldPath, status]);

  async function apply(patch: string) {
    if (staged) await unstageHunk(patch);
    else await stageHunk(patch);
  }

  function toggleLine(hunk: number, line: number, checked: boolean) {
    setSelectedLines((previous) => {
      const current = previous[hunk] ?? [];
      return {
        ...previous,
        [hunk]: checked ? [...current, line] : current.filter((value) => value !== line),
      };
    });
  }

  async function discard(patch: string, lines?: number[], lfsPointer = false) {
    setErr("");
    setDiscarding(true);
    try {
      if (!await ask(t(lfsPointer ? "hunk.confirmDiscardLfs" : "hunk.confirmDiscard"), { title: t("hunk.discard"), kind: "warning" })) return;
      await discardHunk(repoPath, file, patch, lines);
      const state = useRepos.getState();
      if (state.selected?.path === repoPath) {
        await Promise.all([state.refreshStatus(), state.loadGraph()]);
      }
    } catch (error) {
      setErr(String(error));
    } finally {
      setDiscarding(false);
    }
  }

  return (
    <div className="diff-overlay" onKeyDown={search.onKeyDown}>
      <div className="diff-header">
        <span className="diff-title">{file}</span>
        <span className="hunk-mode">{staged ? "Staged — unstage hunks" : "Unstaged — stage hunks"}</span>
        <button className="link-btn" onClick={() => setHistoryView({ file, rev: "", oldPath })}>
          {t("diff.history")}
        </button>
        <button className="link-btn" onClick={() => setBlameView({ file, rev: "", oldPath })}>Blame</button>
        <button className="tbtn" onClick={() => openDifftool(file, staged)} title="Open in external diff tool">
          External
        </button>
        <button className="diff-close" onClick={onClose} title="Close">
          ✕
        </button>
      </div>
      {search.searchBar}
      <div className="diff-body hunk-body" ref={search.viewport} tabIndex={0} autoFocus>
        {oldPath && (
          <div className="hunk-empty">
            <code>{oldPath} → {file}</code>
            <button className="tbtn tbtn--primary" onClick={async () => {
              await (staged ? unstageFile : stageFile)([file]);
              onClose();
            }}>{t(staged ? "hunk.unstageMove" : "hunk.stageMove")}</button>
          </div>
        )}
        {err && <div className="graph-msg error">{err}</div>}
        {!oldPath && !err && hunks === null && <div className="graph-msg">Loading…</div>}
        {!oldPath && !err && hunks && hunks.length === 0 && (
          <div className="hunk-empty">
            <div>{staged ? "No staged hunks in this file." : "No unstaged hunks (new/untracked or fully staged)."}</div>
            {!staged && (
              <button
                className="tbtn tbtn--primary"
                onClick={async () => {
                  await stageFile([file]);
                  onClose();
                }}
              >
                Stage entire file
              </button>
            )}
          </div>
        )}
        {!oldPath && hunks &&
          hunks.map((h, i) => (
            <div className="hunk" key={i}>
              <div className="hunk__head">
                <span className="hunk__hdr">{h.header}</span>
                <button className="tbtn" disabled={discarding} onClick={() => apply(h.patch)}>
                  {staged ? "Unstage hunk" : "Stage hunk"}
                </button>
                {!staged && (
                  <button className="tbtn" disabled={discarding} onClick={() => void discard(h.patch, undefined, h.lfsPointer)}>
                    {t("hunk.discard")}
                  </button>
                )}
                {!staged && !!selectedLines[i]?.length && (
                  <button className="tbtn" disabled={discarding}
                    onClick={() => void discard(h.patch, selectedLines[i], h.lfsPointer)}>
                    {t("hunk.discardLines")}
                  </button>
                )}
              </div>
              <pre className="hunk__lines">
                {h.lines.map((ln, j) => (
                  <div key={j} className={lineClass(ln)}>
                    {!staged && (ln.startsWith("+") || ln.startsWith("-")) && (
                      <input type="checkbox" className="hunk__line-select"
                        aria-label={t("hunk.selectLine", { line: j + 1 })}
                        checked={selectedLines[i]?.includes(j) ?? false}
                        disabled={discarding}
                        onChange={(event) => toggleLine(i, j, event.target.checked)} />
                    )}
                    <span data-diff-text>{ln || " "}</span>
                  </div>
                ))}
              </pre>
            </div>
          ))}
      </div>
    </div>
  );
}
