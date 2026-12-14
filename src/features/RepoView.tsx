import { WorktreeIndicators } from "./WorktreeIndicators";
import { worktreeFolder } from "../lib/worktrees";
import { useT } from "../i18n/useT";
import { useState } from "react";
import { useRepos } from "../store/repos";
import { CommitGraph } from "./graph/CommitGraph";
import { RangePatchPanel, type CommitRange } from "./graph/RangePatchPanel";
import { DetailPanel } from "./DetailPanel";
import { DiffView } from "./DiffView";
import { HunkView } from "./HunkView";
import { ConflictEditor } from "./ConflictEditor";
import { Toolbar } from "./Toolbar";

export function RepoView() {
  const selected = useRepos((s) => s.selected);
  const worktrees = useRepos((s) => s.worktrees);
  const tabsEnabled = useRepos((s) => s.appearance.worktreeTabs);
  const openRepo = useRepos((s) => s.openRepo);
  const t = useT();
  if (!selected) return null;

  return (
    <div className="repo-view">
      {tabsEnabled && worktrees.length > 1 && (
        <nav className="repo-view__tabs" aria-label={t("worktrees.group")}>
          {worktrees.map((worktree) => {
            const current = worktree.path === selected.path;
            const folder = worktreeFolder(worktree.path);
            const label = worktree.isMain ? folder : worktree.branch ?? worktree.head.slice(0, 7);
            return (
              <button key={worktree.path} type="button" className={`tab${current ? " tab--active" : ""}`}
                aria-current={current ? "page" : undefined}
                title={worktree.path} onClick={() => { if (!current) void openRepo(worktree.path); }}>
                <span>{label} <WorktreeIndicators path={worktree.path} /></span>
                {folder !== label && <small>{folder}</small>}
              </button>
            );
          })}
        </nav>
      )}
      <Toolbar />
      <RepoContents key={selected.path} path={selected.path} />
    </div>
  );
}

function RepoContents({ path }: { path: string }) {
  const selectedSha = useRepos((s) => s.selectedSha);
  const [rangeSelection, setRangeSelection] = useState<{ anchor: string | null; range: CommitRange }>();
  const [overlay, setOverlay] = useState<
    | { kind: "file"; file: string; sha: string; wip: boolean; staged: boolean; oldPath?: string }
    | { kind: "conflict"; file: string; sha: string | null }
    | null
  >(null);
  const active = overlay?.sha === selectedSha ? overlay : null;
  const open = active?.kind === "file" ? active : null;
  const conflictFile = active?.kind === "conflict" ? active.file : null;
  const range = rangeSelection?.anchor === selectedSha ? rangeSelection.range : undefined;

  // Clear views tied to a previous selection so they cannot reopen when revisiting it.
  if (overlay && !active) setOverlay(null);
  if (rangeSelection && !range) setRangeSelection(undefined);

  return (
    <div className="repo-view__body">
      <CommitGraph range={range} onRangeChange={(selection) => {
        setRangeSelection(selection ? { anchor: selectedSha, range: selection } : undefined);
        setOverlay(null);
      }} />
      {range ? (
        <RangePatchPanel key={JSON.stringify(range)} path={path} {...range} onClose={() => setRangeSelection(undefined)} />
      ) : <DetailPanel
        onOpenFile={(file, sha, wip, staged, oldPath) => {
          setOverlay({ kind: "file", file, sha, wip, staged, oldPath });
        }}
        onOpenConflict={(file) => {
          setOverlay({ kind: "conflict", file, sha: selectedSha });
        }}
        selectedFile={conflictFile ?? open?.file ?? null}
      />}
      {conflictFile ? (
        <ConflictEditor
          key={conflictFile}
          repoPath={path}
          file={conflictFile}
          onClose={() => setOverlay(null)}
        />
      ) : open ? (
        open.wip ? (
          <HunkView
            repoPath={path}
            file={open.file}
            oldPath={open.oldPath}
            staged={open.staged}
            onClose={() => setOverlay(null)}
          />
        ) : (
          <DiffView
            repoPath={path}
            sha={open.sha}
            file={open.file}
            oldPath={open.oldPath}
            onClose={() => setOverlay(null)}
          />
        )
      ) : null}
    </div>
  );
}
