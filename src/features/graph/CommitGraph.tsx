import { gitKrakenReviewUrl } from "../forge/gitKrakenReview";
import { branchStackPull } from "../forge/pullStack";
import { worktreeFolder } from "../../lib/worktrees";
import { withWorktreeRows, type WorktreeGraphRow } from "./worktreeRows";
import { splitRemoteBranch } from "../../lib/remotes";
import { type MouseEvent, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { graphReachable, openExternal, remoteMergeRelation } from "../../ipc/commands";
import { remoteMergeItems } from "../remoteMergeItems";
import { useRepos } from "../../store/repos";
import { useT } from "../../i18n/useT";
import type { GraphRow } from "../../types/git";
import { ContextMenu, type MenuItem } from "../ContextMenu";
import { PromptModal } from "../PromptModal";
import { RebaseModal } from "../RebaseModal";
import type { CommitRange } from "./RangePatchPanel";
import { exportRepoPatch } from "./patchExport";
import { PublishCloudPatchModal } from "../forge/PublishCloudPatchModal";
import { GraphActions } from "./GraphActions";
import { MergeTargetStatus } from "./MergeTargetStatus";
import { buildDropMenu, type DragRef, type DropAction } from "./dnd";

const ROW_H = 26;
const COL_W = 14;
const PAD_X = 12;
const DOT_R = 4.5;

// Lane palette — index must match the backend's color_of (col % 8).
const PALETTE = [
  "#8b5cf6", "#61afef", "#5ec27a", "#d6a35c",
  "#e06c75", "#56b6c2", "#c678dd", "#e5c07b",
];

const shortSha = (sha: string) => sha.slice(0, 7);

function relTime(epoch: number) {
  const s = Math.max(0, Math.floor(Date.now() / 1000 - epoch));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h`;
  const d = Math.floor(h / 24);
  if (d < 30) return `${d}d`;
  const mo = Math.floor(d / 30);
  if (mo < 12) return `${mo}mo`;
  return `${Math.floor(mo / 12)}y`;
}

function refKind(name: string): string {
  if (name.startsWith("tag:")) return "ref--tag";
  if (name.startsWith("HEAD")) return "ref--head";
  if (name.includes("/")) return "ref--remote";
  return "ref--local";
}

type RefKind = "tag" | "remote" | "local" | "head";

function parseRef(r: string): { kind: RefKind; name: string } {
  if (r.startsWith("tag:")) return { kind: "tag", name: r.slice(4).trim() };
  if (r.startsWith("HEAD ->")) return { kind: "local", name: r.slice(7).trim() };
  if (r === "HEAD") return { kind: "head", name: "HEAD" };
  if (r.includes("/")) return { kind: "remote", name: r };
  return { kind: "local", name: r };
}

export function CommitGraph({ range, onRangeChange }: {
  range?: CommitRange;
  onRangeChange?: (range?: CommitRange) => void;
} = {}) {
  const t = useT();
  const history = useRepos((s) => s.graph);
  const worktrees = useRepos((s) => s.worktrees);
  const openRepo = useRepos((s) => s.openRepo);
  const loadWorktrees = useRepos((s) => s.loadWorktrees);
  const graphLoading = useRepos((s) => s.graphLoading);
  const selectedSha = useRepos((s) => s.selectedSha);
  const pullGraphSelection = useRepos((s) => s.pullGraphSelection);
  const rangeCommits = useMemo(() => new Set(range?.commits), [range?.commits]);
  const selectNode = useRepos((s) => s.selectNode);
  const loadMoreGraph = useRepos((s) => s.loadMoreGraph);
  const status = useRepos((s) => s.status);
  const error = useRepos((s) => s.error);
  const checkout = useRepos((s) => s.checkout);
  const merge = useRepos((s) => s.merge);
  const rebase = useRepos((s) => s.rebase);
  const mergeBranches = useRepos((s) => s.mergeBranches);
  const rebaseBranchOnto = useRepos((s) => s.rebaseBranchOnto);
  const resetBranchTo = useRepos((s) => s.resetBranchTo);
  const cherryPickOnto = useRepos((s) => s.cherryPickOnto);
  const cherryPick = useRepos((s) => s.cherryPick);
  const revert = useRepos((s) => s.revert);
  const dropHead = useRepos((s) => s.dropHead);
  const reset = useRepos((s) => s.reset);
  const createBranchAt = useRepos((s) => s.createBranchAt);
  const branchDelete = useRepos((s) => s.branchDelete);
  const branchRename = useRepos((s) => s.branchRename);
  const tagCreate = useRepos((s) => s.tagCreate);
  const tagDelete = useRepos((s) => s.tagDelete);
  const repoPath = useRepos((s) => s.selected?.path ?? "");
  const currentBranch = status?.branch ?? null;
  const graph = useMemo(() => withWorktreeRows(history, worktrees, repoPath), [history, worktrees, repoPath]);
  const [selectedWorktree, setSelectedWorktree] = useState<{ repo: string; path: string }>();
  const worktreeSelection = selectedWorktree?.repo === repoPath
    && graph.some((row) => row.worktree?.path === selectedWorktree.path) ? selectedWorktree.path : undefined;

  useEffect(() => {
    const refresh = () => { if (repoPath) void loadWorktrees(); };
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [repoPath, loadWorktrees]);

  const scrollRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const draggedRef = useRef<DragRef | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportH, setViewportH] = useState(0);
  const rafRef = useRef<number | null>(null);

  const pullHeadIndex = pullGraphSelection ? graph.findIndex((row) => row.sha === pullGraphSelection.head) : -1;
  const pullBaseIndex = pullGraphSelection ? graph.findIndex((row) => row.sha === pullGraphSelection.base) : -1;
  const pullFocusIndex = pullHeadIndex >= 0 ? pullHeadIndex : pullBaseIndex;
  const [reachability, setReachability] = useState<{ selection: typeof pullGraphSelection; commits: string[] }>();
  const bothRevisionsVisible = pullHeadIndex >= 0 && pullBaseIndex >= 0;
  useEffect(() => {
    if (!repoPath || !pullGraphSelection || bothRevisionsVisible) return;
    let active = true;
    const commits = [...new Set([pullGraphSelection.base, pullGraphSelection.head])];
    void graphReachable(repoPath, commits).then((commits) => {
      if (active) setReachability({ selection: pullGraphSelection, commits });
    }).catch(() => {});
    return () => { active = false; };
  }, [repoPath, pullGraphSelection, bothRevisionsVisible]);

  useEffect(() => {
    if (!pullGraphSelection || reachability?.selection !== pullGraphSelection) return;
    const missingHead = pullHeadIndex < 0 && reachability.commits.includes(pullGraphSelection.head);
    const missingBase = pullBaseIndex < 0 && reachability.commits.includes(pullGraphSelection.base);
    if (!missingHead && !missingBase) return;
    const state = useRepos.getState();
    if (!history.length || state.graphAtEnd || state.graphLoading || state.pinnedRefs.length) return;
    void loadMoreGraph();
  }, [history, loadMoreGraph, pullBaseIndex, pullGraphSelection, pullHeadIndex, reachability]);

  useEffect(() => {
    const viewport = scrollRef.current;
    if (!viewport || pullFocusIndex < 0 || !viewport.clientHeight) return;
    const height = viewport.clientHeight;
    const topIndex = Math.min(pullHeadIndex, pullBaseIndex);
    const endIndex = Math.max(pullHeadIndex, pullBaseIndex);
    const showBoth = topIndex >= 0 && (endIndex - topIndex + 1) * ROW_H <= height;
    const top = (showBoth ? topIndex : pullFocusIndex) * ROW_H;
    const bottom = ((showBoth ? endIndex : pullFocusIndex) + 1) * ROW_H;
    if (top < viewport.scrollTop || bottom > viewport.scrollTop + height) {
      viewport.scrollTo({ top, behavior: "smooth" });
    }
  }, [pullGraphSelection, pullHeadIndex, pullBaseIndex, pullFocusIndex, viewportH]);

  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null);
  const [prompt, setPrompt] = useState<{
    title: string;
    placeholder?: string;
    initial?: string;
    submitLabel?: string;
    onSubmit: (v: string) => void;
  } | null>(null);
  const [rebaseBase, setRebaseBase] = useState<string | null>(null);
  const [cloudPatchSource, setCloudPatchSource] = useState<{ path: string; commit: string }>();
  const [dropSha, setDropSha] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [matchPos, setMatchPos] = useState(0);

  // Commit search: indices of rows matching summary / author / sha. Does not
  // alter the lane layout — just highlights and scrolls to matches.
  const matches = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return [] as number[];
    const out: number[] = [];
    graph.forEach((r, i) => {
      if (r.wip) return;
      if (
        r.summary.toLowerCase().includes(q) ||
        r.author.toLowerCase().includes(q) ||
        r.sha.toLowerCase().includes(q)
      ) {
        out.push(i);
      }
    });
    return out;
  }, [graph, query]);

  useEffect(() => setMatchPos(0), [query]);

  const currentMatch = matches.length ? matches[Math.min(matchPos, matches.length - 1)] : -1;

  // Scroll the current match into view and select it.
  useEffect(() => {
    if (currentMatch < 0) return;
    const el = scrollRef.current;
    if (el) {
      const target = currentMatch * ROW_H - el.clientHeight / 2 + ROW_H / 2;
      el.scrollTo({ top: Math.max(0, target), behavior: "smooth" });
    }
    const sha = graph[currentMatch]?.sha;
    if (sha) {
      setSelectedWorktree(undefined);
      onRangeChange?.();
      selectNode(sha);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [currentMatch]);

  const stepMatch = (d: number) => {
    if (matches.length === 0) return;
    setMatchPos((p) => (p + d + matches.length) % matches.length);
  };

  function showRange(entries: GraphRow[]) {
    const commits = entries.filter((entry) => !entry.wip).map((entry) => entry.sha);
    const workingTree = entries.some((entry) => entry.wip);
    const indices = entries.map((entry) => history.indexOf(entry));
    const continuous = indices.every((index, position) => position === 0 || index === indices[position - 1] + 1);
    if (commits.length) onRangeChange?.({ commits, workingTree, continuous });
  }

  function openRange(row: GraphRow) {
    const target = history.findIndex((entry) => entry.sha === row.sha);
    const anchor = history.findIndex((entry) => entry.sha === selectedSha);
    const start = anchor < 0 ? target : Math.min(anchor, target);
    const stop = anchor < 0 ? target : Math.max(anchor, target);
    showRange(history.slice(start, stop + 1));
  }

  function selectGraphRow(event: MouseEvent, row: GraphRow) {
    if (pullGraphSelection) useRepos.setState({ pullGraphSelection: null });
    setSelectedWorktree(undefined);
    if (event.shiftKey && selectedSha && selectedSha !== row.sha) {
      event.preventDefault();
      openRange(row);
    } else if ((event.metaKey || event.ctrlKey) && selectedSha && (range || selectedSha !== row.sha)) {
      event.preventDefault();
      const selection = new Set(range
        ? [...range.commits, ...(range.workingTree ? history.filter((entry) => entry.wip).map((entry) => entry.sha) : [])]
        : [selectedSha]);
      if (selection.has(row.sha)) selection.delete(row.sha);
      else selection.add(row.sha);
      if (selection.size === 1) {
        onRangeChange?.();
        selectNode([...selection][0]);
      } else {
        showRange(history.filter((entry) => selection.has(entry.sha)));
      }
    } else {
      onRangeChange?.();
      selectNode(row.sha);
    }
  }

  function commitMenu(e: MouseEvent, row: GraphRow) {
    e.preventDefault();
    e.stopPropagation();
    const sha = row.sha;
    const patch = range && rangeCommits.has(sha)
      ? range
      : { commits: [sha], workingTree: false, continuous: true };
    setMenu({
      x: e.clientX,
      y: e.clientY,
      items: [
        {
          label: "Create branch here…",
          onClick: () =>
            setPrompt({
              title: "New branch",
              placeholder: "branch name",
              submitLabel: "Create",
              onSubmit: (n) => createBranchAt(n, sha, true),
            }),
        },
        {
          label: "Create tag here…",
          onClick: () =>
            setPrompt({
              title: "New tag",
              placeholder: "tag name",
              submitLabel: "Create",
              onSubmit: (n) => tagCreate(n, sha),
            }),
        },
        { label: "Checkout commit", onClick: () => checkout(sha) },
        { label: "Cherry-pick commit", onClick: () => cherryPick(sha) },
        { label: "Cherry-pick without committing", onClick: () => cherryPick(sha, true) },
        { label: "Revert commit", onClick: () => revert(sha) },
        { label: "Revert without committing", onClick: () => revert(sha, true) },
        { label: "Interactive rebase from here…", onClick: () => setRebaseBase(sha) },
        { label: `Reset ${currentBranch ?? "branch"} here (soft)`, onClick: () => reset(sha, "soft") },
        { label: `Reset ${currentBranch ?? "branch"} here (mixed)`, onClick: () => reset(sha, "mixed") },
        {
          label: `Reset ${currentBranch ?? "branch"} here (hard)`,
          danger: true,
          onClick: () => reset(sha, "hard"),
        },
        ...(row.refs.some((ref) => ref === "HEAD" || ref.startsWith("HEAD -> "))
          ? [{ label: t("headDrop.title"), danger: true, onClick: () => void dropHead(sha) }]
          : []),
        { label: t("graph.rangeDiff"), onClick: () => openRange(row) },
        ...(patch.continuous || (!patch.workingTree && patch.commits.length === 2)
          ? [{ label: t("graph.savePatch"), onClick: () => void exportRepoPatch(repoPath, patch.commits, patch.workingTree) }]
          : []),
        { label: "Publish commit as Cloud Patch…", onClick: () => setCloudPatchSource({ path: repoPath, commit: sha }) },
        { label: "Copy SHA", onClick: () => navigator.clipboard?.writeText(sha) },
      ],
    });
  }


  function refMenu(e: MouseEvent, refString: string, sha: string) {
    e.preventDefault();
    e.stopPropagation();
    const { kind, name } = parseRef(refString);
    const items: MenuItem[] = [];
    const { forge, pulls, viewPullDiff } = useRepos.getState();
    if (kind === "local" || kind === "remote") {
      for (const pull of pulls) {
        if (pull.headSha !== sha || (name !== pull.source && !name.endsWith(`/${pull.source}`))) continue;
        if (forge?.provider === "github") items.push({ label: `${t("pr.viewDiff")} #${pull.number}`, onClick: () => viewPullDiff(pull) });
        const reviewUrl = gitKrakenReviewUrl(pull.url);
        if (reviewUrl) items.push({ label: `${t("pr.reviewOnGitKraken")} #${pull.number}`, onClick: () => openExternal(reviewUrl) });
      }
    }
    if (kind === "local") {
      items.push({ label: `Checkout ${name}`, onClick: () => checkout(name) });
      const stack = forge?.provider === "github"
        ? branchStackPull(pulls, `${forge.owner}/${forge.repo}`, name) : null;
      if (repoPath && stack) {
        items.push({
          label: t("pr.rebaseBranchStack"),
          onClick: () => void useRepos.getState().rebasePullStack(repoPath, stack.number, true),
        });
      }
      if (name !== currentBranch) {
        items.push({ label: `Merge into ${currentBranch ?? "current"}`, onClick: () => merge(name) });
        items.push({
          label: `Rebase ${currentBranch ?? "current"} onto ${name}`,
          onClick: () => rebase(name),
        });
      }
      items.push({
        label: "Rename…",
        onClick: () =>
          setPrompt({
            title: "Rename branch",
            initial: name,
            submitLabel: "Rename",
            onSubmit: (nn) => branchRename(name, nn),
          }),
      });
      items.push({ label: "Delete branch", danger: true, onClick: () => branchDelete(name, false) });
    } else if (kind === "remote") {
      const remotes = useRepos.getState().remotes.map((remote) => remote.name);
      const short = splitRemoteBranch(name, remotes)?.branch ?? name;
      items.push({ label: `Checkout ${short}`, onClick: () => checkout(short, name) });
      items.push({
        label: `Rebase ${currentBranch ?? "current"} onto ${name}`,
        onClick: () => rebase(`refs/remotes/${name}`),
      });
    } else if (kind === "tag") {
      items.push({ label: "Delete tag", danger: true, onClick: () => tagDelete(name) });
    } else {
      return;
    }
    const opened = { x: e.clientX, y: e.clientY, items };
    setMenu(opened);
    if (kind === "remote" && repoPath && currentBranch) {
      void remoteMergeItems(repoPath, name, currentBranch).then((mergeItems) => {
        if (useRepos.getState().selected?.path !== repoPath) return;
        setMenu((previous) => previous === opened
          ? { ...opened, items: [...items, ...mergeItems] } : previous);
      }).catch(() => {});
    }
  }

  // ---- drag & drop: drag a branch ref onto a branch/commit ----
  function onRefDragStart(e: React.DragEvent, ref: DragRef) {
    e.stopPropagation();
    draggedRef.current = ref;
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", ref.name);
  }

  function onRowDragOver(e: React.DragEvent, row: GraphRow) {
    if (!draggedRef.current || row.wip) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    if (dropSha !== row.sha) setDropSha(row.sha);
  }

  function endDrag() {
    draggedRef.current = null;
    setDropSha(null);
  }

  function runDrop(a: DropAction) {
    if (a.type === "merge") mergeBranches(a.from, a.into);
    else if (a.type === "rebase") rebaseBranchOnto(a.branch, a.onto);
    else if (a.type === "cherrypick") cherryPickOnto(a.branch, a.sha);
    else resetBranchTo(a.branch, a.sha, a.mode);
  }

  function onRowDrop(e: React.DragEvent, row: GraphRow) {
    e.preventDefault();
    const src = draggedRef.current;
    endDrag();
    if (!src || row.wip) return;
    let branch: DragRef | undefined;
    for (const r of row.refs) {
      const p = parseRef(r);
      if (p.kind === "local") {
        branch = { name: p.name, kind: "local" };
        break;
      }
      if (p.kind === "remote" && !branch) branch = { name: p.name, kind: "remote" };
    }
    const actions = buildDropMenu(src, { sha: row.sha, branch, current: currentBranch });
    if (actions.length === 0) return;
    const remoteMerge = src.kind === "remote"
      ? actions.find((action) => action.type === "merge") : undefined;
    const opened = {
      x: e.clientX,
      y: e.clientY,
      items: actions.filter((action) => action !== remoteMerge).map((action) => ({
        label: action.label,
        danger: action.type === "reset" && action.mode === "hard",
        onClick: () => runDrop(action),
      })),
    };
    setMenu(opened.items.length ? opened : null);
    if (remoteMerge?.type === "merge") {
      void remoteMergeRelation(repoPath, src.name, remoteMerge.into).then((relation) => {
        if (relation === "contained" || useRepos.getState().selected?.path !== repoPath) return;
        setMenu((previous) => previous === opened ? {
          ...opened,
          items: [{ label: remoteMerge.label, danger: false, onClick: () => {
            if (useRepos.getState().selected?.path === repoPath) {
              void mergeBranches(remoteMerge.from, remoteMerge.into);
            }
          } }, ...opened.items],
        } : previous);
      }).catch(() => {});
    }
  }

  const changeCount = status
    ? status.staged.length + status.unstaged.length + status.untracked.length
    : 0;

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const update = () => setViewportH(el.clientHeight);
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [graphLoading, graph.length]);

  useEffect(() => () => {
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
  }, []);

  function onScroll() {
    const el = scrollRef.current;
    if (!el || rafRef.current != null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      setScrollTop(el.scrollTop);
      // Near the bottom → pull the next page of older commits.
      if (el.scrollHeight - el.scrollTop - el.clientHeight < 600) loadMoreGraph();
    });
  }

  let maxCol = 1;
  for (const r of graph) {
    if (r.column > maxCol) maxCol = r.column;
    for (const e of r.edges) maxCol = Math.max(maxCol, e.from, e.to);
  }
  const graphW = PAD_X * 2 + (maxCol + 1) * COL_W;

  useLayoutEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || viewportH === 0) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = graphW * dpr;
    canvas.height = viewportH * dpr;
    const ctx = canvas.getContext("2d")!;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, graphW, viewportH);
    if (graph.length === 0) return;

    const first = Math.max(0, Math.floor(scrollTop / ROW_H) - 1);
    const last = Math.min(graph.length - 1, Math.ceil((scrollTop + viewportH) / ROW_H) + 1);
    const x = (col: number) => PAD_X + col * COL_W + COL_W / 2;
    const yc = (i: number) => i * ROW_H - scrollTop + ROW_H / 2;

    ctx.lineWidth = 1.6;
    for (let i = first; i <= last; i++) {
      const row = graph[i];
      const y0 = yc(i);
      const y1 = yc(i + 1);
      for (const e of row.edges) {
        ctx.strokeStyle = PALETTE[e.color % PALETTE.length];
        const x0 = x(e.from);
        const x1 = x(e.to);
        ctx.beginPath();
        if (e.from === e.to) {
          ctx.moveTo(x0, y0);
          ctx.lineTo(x0, y1);
        } else {
          const ym = (y0 + y1) / 2;
          ctx.moveTo(x0, y0);
          ctx.bezierCurveTo(x0, ym, x1, ym, x1, y1);
        }
        ctx.stroke();
      }
    }

    for (let i = first; i <= last; i++) {
      const row = graph[i];
      const cx = x(row.column);
      const cy = yc(i);
      const active = graphRowActive(row);
      ctx.beginPath();
      ctx.arc(cx, cy, active ? DOT_R + 1.5 : DOT_R, 0, Math.PI * 2);
      if (row.wip) {
        // Hollow dashed node for uncommitted changes.
        ctx.fillStyle = "#16181d";
        ctx.fill();
        ctx.setLineDash([2, 2]);
        ctx.lineWidth = 1.6;
        ctx.strokeStyle = "#8b5cf6";
        ctx.stroke();
        ctx.setLineDash([]);
      } else {
        ctx.fillStyle = PALETTE[row.color % PALETTE.length];
        ctx.fill();
        ctx.lineWidth = 1.5;
        ctx.strokeStyle = "#16181d";
        ctx.stroke();
      }
    }
  }, [graph, scrollTop, viewportH, graphW, selectedSha, worktreeSelection, range, rangeCommits, pullGraphSelection, pullHeadIndex, pullBaseIndex]);

  function graphRowActive(row: WorktreeGraphRow) {
    if (pullGraphSelection && (pullHeadIndex >= 0 || pullBaseIndex >= 0)) {
      return row.sha === pullGraphSelection.base || row.sha === pullGraphSelection.head;
    }
    if (row.worktree) return row.worktree.path === worktreeSelection;
    if (worktreeSelection) return false;
    return range ? (row.wip ? range.workingTree : rangeCommits.has(row.sha)) : row.sha === selectedSha;
  }

  if (graphLoading && graph.length === 0) return <div className="graph-msg">{t("graph.loading")}</div>;
  if (error && graph.length === 0) return <div className="graph-msg error">{error}</div>;
  if (graph.length === 0) return <div className="graph-msg">{t("graph.empty")}</div>;

  const first = Math.max(0, Math.floor(scrollTop / ROW_H) - 1);
  const last = Math.min(graph.length - 1, Math.ceil((scrollTop + viewportH) / ROW_H) + 1);
  const visibleIdx: number[] = [];
  for (let i = first; i <= last; i++) visibleIdx.push(i);
  const matchesSet = new Set(matches);

  return (
    <div className="graph-wrap">
      <div className="graph-bar">
        <GraphActions />
        <div className="graph-search">
        <input
          className="graph-search__input"
          placeholder={t("graph.search")}
          value={query}
          autoComplete="off"
          autoCorrect="off"
          autoCapitalize="off"
          spellCheck={false}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              stepMatch(e.shiftKey ? -1 : 1);
            } else if (e.key === "Escape") {
              setQuery("");
              (e.target as HTMLInputElement).blur();
            }
          }}
        />
        {query && (
          <span className="graph-search__count">
            {matches.length ? `${matchPos + 1}/${matches.length}` : "0"}
          </span>
        )}
        </div>
      </div>
      {repoPath && <MergeTargetStatus key={repoPath} path={repoPath} />}
      <div className="graph-scroll" ref={scrollRef} onScroll={onScroll}>
      <canvas
        ref={canvasRef}
        className="graph-canvas"
        style={{ top: scrollTop, width: graphW, height: viewportH }}
      />
      <div className="graph-sizer" style={{ height: graph.length * ROW_H }}>
        {visibleIdx.map((i) => {
          const row = graph[i];
          const active = graphRowActive(row);
          if (row.worktree) {
            const worktree = row.worktree;
            const source = worktree.branch ?? shortSha(worktree.head);
            const summary = t(worktree.branch ? "graph.worktreeBranch" : "graph.worktreeDetached", { source });
            return (
              <div key={row.sha} className={"commit-row commit-row--wip" + (active ? " commit-row--active" : "")}
                style={{ top: i * ROW_H, left: graphW, height: ROW_H }}
                onClick={() => {
                  if (pullGraphSelection) useRepos.setState({ pullGraphSelection: null });
                  setSelectedWorktree({ repo: repoPath, path: worktree.path });
                }}>
                <button className="worktree-wip-label" title={`${summary} · ${worktree.path}`}
                  onFocus={() => setSelectedWorktree({ repo: repoPath, path: worktree.path })}
                  onClick={() => setSelectedWorktree({ repo: repoPath, path: worktree.path })}>
                  <span className="wip-label">{worktreeFolder(worktree.path)}</span> · {summary}
                </button>
                <span className="wip-count">{worktree.changes}</span>
                {active && <button className="link-btn worktree-wip-open"
                  onClick={(event) => {
                    event.stopPropagation();
                    void openRepo(worktree.path);
                  }}>{t("graph.worktreeOpen")}</button>}
              </div>
            );
          }
          if (row.wip) {
            return (
              <div
                key="wip"
                className={"commit-row commit-row--wip" + (active ? " commit-row--active" : "")}
                style={{ top: i * ROW_H, left: graphW, height: ROW_H }}
                onClick={(event) => selectGraphRow(event, row)}
                onContextMenu={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  const patch = range?.workingTree ? range : { commits: [], workingTree: true, continuous: true };
                  if (patch.continuous) setMenu({ x: event.clientX, y: event.clientY, items: [
                    { label: t("graph.savePatch"), onClick: () => void exportRepoPatch(repoPath, patch.commits, patch.workingTree) },
                  ] });
                }}
              >
                <span className="wip-label">// WIP — uncommitted changes</span>
                {changeCount > 0 && <span className="wip-count">{changeCount}</span>}
              </div>
            );
          }
          const isMatch = matches.length > 0 && query && currentMatch !== i && matchesSet.has(i);
          const isCurrent = i === currentMatch && !!query;
          return (
            <div
              key={row.sha}
              className={
                "commit-row" +
                (active ? " commit-row--active" : "") +
                (isMatch ? " commit-row--match" : "") +
                (isCurrent ? " commit-row--match-current" : "") +
                (dropSha === row.sha ? " commit-row--drop" : "")
              }
              style={{ top: i * ROW_H, left: graphW, height: ROW_H }}
              onClick={(event) => selectGraphRow(event, row)}
              onContextMenu={(e) => commitMenu(e, row)}
              onDragOver={(e) => onRowDragOver(e, row)}
              onDrop={(e) => onRowDrop(e, row)}
            >
              <div className="commit-row__main">
                {row.refs.map((r) => {
                  const p = parseRef(r);
                  const drag = p.kind === "local" || p.kind === "remote";
                  return (
                    <span
                      key={r}
                      className={"ref " + refKind(r)}
                      draggable={drag}
                      onDragStart={
                        drag
                          ? (e) => onRefDragStart(e, { name: p.name, kind: p.kind as "local" | "remote" })
                          : undefined
                      }
                      onDragEnd={drag ? endDrag : undefined}
                      onContextMenu={(e) => refMenu(e, r, row.sha)}
                    >
                      {r.replace("tag: ", "").replace("HEAD -> ", "")}
                    </span>
                  );
                })}
                <span className="commit-row__summary">{row.summary}</span>
              </div>
              <span className="commit-row__author">{row.author}</span>
              <span className="commit-row__sha">{shortSha(row.sha)}</span>
              <span className="commit-row__time">{relTime(row.time)}</span>
            </div>
          );
        })}
      </div>
      </div>
      {menu && (
        <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => setMenu(null)} />
      )}
      {prompt && (
        <PromptModal
          title={prompt.title}
          placeholder={prompt.placeholder}
          initial={prompt.initial}
          submitLabel={prompt.submitLabel}
          onSubmit={(v) => {
            prompt.onSubmit(v);
            setPrompt(null);
          }}
          onCancel={() => setPrompt(null)}
        />
      )}
      {rebaseBase && (
        <RebaseModal repoPath={repoPath} base={rebaseBase} onClose={() => setRebaseBase(null)} />
      )}
      {cloudPatchSource && (
        <PublishCloudPatchModal {...cloudPatchSource} onClose={() => setCloudPatchSource(undefined)} />
      )}
    </div>
  );
}
