import { gitKrakenReviewUrl } from "../forge/gitKrakenReview";
import { branchStackPull } from "../forge/pullStack";
import { WorktreeIndicators } from "../WorktreeIndicators";
import { matchesWorktree, worktreeFolder } from "../../lib/worktrees";
import { bitbucketSshMigration, splitRemoteBranch } from "../../lib/remotes";
import {
  Fragment,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";
import { useRepos } from "../../store/repos";
import { getSetting, setSetting, openExternal } from "../../ipc/commands";
import { remoteMergeItems } from "../remoteMergeItems";
import { ContextMenu, type MenuItem } from "../ContextMenu";
import { PromptModal } from "../PromptModal";
import { Icon, type IconName } from "../Icon";
import { AgentsPanel } from "../agents/AgentsPanel";
import { AgentBaseSelect } from "../agents/AgentBaseSelect";
import { StartAgentInWorktree } from "../agents/StartAgentInWorktree";
import { ExplorerIssues } from "./ExplorerIssues";
import { useT } from "../../i18n/useT";
import { buildTree, type TreeNode } from "./tree";
import type { LocalBranch } from "../../types/git";

const LAYOUT_SETTING = "explorer.layout";
const DEFAULT_H = 200;
const DEFAULT_OPEN = new Set(["local", "remote", "pulls"]);

const SECTION_ICON: Record<string, IconName> = {
  local: "branch",
  remote: "remote",
  tags: "tag",
  pulls: "pr",
  stashes: "stash",
  worktrees: "worktree",
  submodules: "submodule",
  agents: "agent",
  gitflow: "gitflow",
  lfs: "lfs",
};

type Conf = { open: boolean; h: number };
type Layout = Record<string, Conf>;

const inputProps = {
  autoComplete: "off",
  autoCorrect: "off",
  autoCapitalize: "off",
  spellCheck: false,
} as const;

const SM_GLYPH: Record<string, string> = {
  ok: "✓",
  modified: "±",
  uninitialized: "○",
  conflict: "⚠",
};

interface PromptState {
  title: string;
  placeholder?: string;
  initial?: string;
  submitLabel?: string;
  onSubmit: (v: string) => void;
}

/**
 * GitKraken-style repository explorer: collapsible, individually resizable
 * sections for local/remote branches, pull requests, stashes, worktrees,
 * submodules, agents, gitflow and LFS. Replaces the former "Repo ▾" toolbar
 * menu and folds the branch picker / agents tab into one panel.
 */
export function Explorer() {
  const t = useT();
  const selected = useRepos((s) => s.selected)!;
  const status = useRepos((s) => s.status);
  const branchTree = useRepos((s) => s.branchTree);
  const tags = useRepos((s) => s.tags);
  const remotes = useRepos((s) => s.remotes);
  const stashes = useRepos((s) => s.stashes);
  const worktrees = useRepos((s) => s.worktrees);
  const submodules = useRepos((s) => s.submodules);
  const lfs = useRepos((s) => s.lfs);
  const gitflow = useRepos((s) => s.gitflow);
  const forge = useRepos((s) => s.forge);
  const pulls = useRepos((s) => s.pulls);
  const issueCount = useRepos((s) => s.issues.length);
  const loadIssues = useRepos((s) => s.loadIssues);
  const pullList = useRepos((s) => s.forgeLists.pulls);
  const sessions = useRepos((s) => s.sessions);
  const canStartAgent = useRepos((s) => s.agents.some((agent) => agent.available));
  const reposDrawerOpen = useRepos((s) => s.reposDrawerOpen);
  const toggleReposDrawer = useRepos((s) => s.toggleReposDrawer);
  const closeRepo = useRepos((s) => s.closeRepo);
  const pinnedRefs = useRepos((s) => s.pinnedRefs);
  const togglePin = useRepos((s) => s.togglePin);
  const soloBranch = useRepos((s) => s.soloBranch);

  const checkout = useRepos((s) => s.checkout);
  const merge = useRepos((s) => s.merge);
  const rebase = useRepos((s) => s.rebase);
  const createBranch = useRepos((s) => s.createBranch);
  const branchDelete = useRepos((s) => s.branchDelete);
  const deleteRemoteBranch = useRepos((s) => s.deleteRemoteBranch);
  const branchRename = useRepos((s) => s.branchRename);
  const createBranchAt = useRepos((s) => s.createBranchAt);
  const tagDelete = useRepos((s) => s.tagDelete);
  const addRemote = useRepos((s) => s.addRemote);
  const removeRemote = useRepos((s) => s.removeRemote);
  const renameRemote = useRepos((s) => s.renameRemote);
  const setRemoteUrl = useRepos((s) => s.setRemoteUrl);
  const stashApply = useRepos((s) => s.stashApply);
  const stashPop = useRepos((s) => s.stashPop);
  const stashDrop = useRepos((s) => s.stashDrop);
  const addWorktree = useRepos((s) => s.addWorktree);
  const openRepo = useRepos((s) => s.openRepo);
  const removeWorktree = useRepos((s) => s.removeWorktree);
  const updateSubmodule = useRepos((s) => s.updateSubmodule);
  const syncSubmodules = useRepos((s) => s.syncSubmodules);
  const lfsPull = useRepos((s) => s.lfsPull);
  const lfsTrack = useRepos((s) => s.lfsTrack);
  const lfsLock = useRepos((s) => s.lfsLock);
  const gitflowInit = useRepos((s) => s.gitflowInit);
  const gitflowStart = useRepos((s) => s.gitflowStart);
  const gitflowSetUpdateSubmodules = useRepos((s) => s.gitflowSetUpdateSubmodules);
  const gitflowFinish = useRepos((s) => s.gitflowFinish);
  const toggleForge = useRepos((s) => s.toggleForge);
  const loadPulls = useRepos((s) => s.loadPulls);
  const viewPullDiff = useRepos((s) => s.viewPullDiff);
  const setPrOpen = useRepos((s) => s.setPrOpen);

  const [worktreeQuery, setWorktreeQuery] = useState("");
  const [branchQuery, setBranchQuery] = useState("");
  const [worktreeSource, setWorktreeSource] = useState<{ path: string; ref: string }>();
  const [agentWorktree, setAgentWorktree] = useState<{ repo: string; path: string }>();
  const [layout, setLayout] = useState<Layout>({});
  const layoutRef = useRef(layout);
  layoutRef.current = layout;
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null);
  const [prompt, setPrompt] = useState<PromptState | null>(null);

  // Per-section open/height layout persists across runs.
  useEffect(() => {
    getSetting(LAYOUT_SETTING)
      .then((raw) => {
        if (raw) setLayout(JSON.parse(raw));
      })
      .catch(() => {});
  }, []);

  // Lazily load PRs once a token is connected (the section is only shown then).
  useEffect(() => {
    if (forge?.hasToken && !pullList.loaded && pulls.length === 0) void loadPulls();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [forge?.hasToken]);

  const conf = (id: string): Conf => layout[id] ?? { open: DEFAULT_OPEN.has(id), h: DEFAULT_H };
  const toggleSec = (id: string) => {
    const c = conf(id);
    const next = { ...layoutRef.current, [id]: { ...c, open: !c.open } };
    setLayout(next);
    setSetting(LAYOUT_SETTING, JSON.stringify(next)).catch(() => {});
  };
  const startResize = (id: string, e: ReactMouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const startY = e.clientY;
    const startH = conf(id).h;
    let raf = 0;
    const onMove = (ev: MouseEvent) => {
      if (raf) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        const h = Math.max(60, Math.min(800, startH + (ev.clientY - startY)));
        setLayout((prev) => ({ ...prev, [id]: { open: true, h } }));
      });
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      setSetting(LAYOUT_SETTING, JSON.stringify(layoutRef.current)).catch(() => {});
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const filter = branchQuery.trim().toLowerCase();
  const folderOpen = (key: string) => !!filter || !collapsed.has(key);
  const toggleFolder = (key: string) =>
    setCollapsed((prev) => {
      const next = new Set(prev);
      next.has(key) ? next.delete(key) : next.add(key);
      return next;
    });

  const current = status?.branch ?? null;
  const closeMenu = () => setMenu(null);

  // ---- branch trees -------------------------------------------------------
  const visibleLocal = useMemo(
    () => branchTree.local.filter(({ name }) => name.toLowerCase().includes(filter)),
    [branchTree.local, filter],
  );
  const localTree = useMemo(
    () =>
      buildTree<LocalBranch>(
        visibleLocal.map((b) => ({ segments: b.name.split("/"), data: b })),
      ),
    [visibleLocal],
  );

  const remoteGroups = useMemo(() => {
    const map = new Map<string, TreeNode<string>[]>();
    const raw = new Map<string, { segments: string[]; data: string }[]>();
    const names = remotes.map(({ name }) => name);
    for (const full of branchTree.remote) {
      const tracking = splitRemoteBranch(full, names);
      if (!tracking) continue;
      const { remote: name, branch: sub } = tracking;
      if (!full.toLowerCase().includes(filter) && !`${name}:${sub}`.toLowerCase().includes(filter)) continue;
      if (!raw.has(name)) raw.set(name, []);
      raw.get(name)!.push({ segments: sub.split("/"), data: full });
    }
    for (const [name, items] of raw) map.set(name, buildTree(items));
    return map;
  }, [branchTree.remote, remotes, filter]);

  const remoteNames = useMemo(() => {
    const set = new Set<string>();
    for (const r of remotes) if (r.name.toLowerCase().includes(filter)) set.add(r.name);
    for (const k of remoteGroups.keys()) set.add(k);
    return [...set].sort();
  }, [remotes, remoteGroups, filter]);

  // ---- context menus ------------------------------------------------------
  function localMenu(e: ReactMouseEvent, name: string, b: LocalBranch) {
    e.preventDefault();
    e.stopPropagation();
    const items: MenuItem[] = [];
    if (!b.current) items.push({ label: `Checkout ${name}`, onClick: () => checkout(name) });
    const state = useRepos.getState();
    const path = state.selected?.path;
    const pull = state.forge?.provider === "github"
      ? branchStackPull(state.pulls, `${state.forge.owner}/${state.forge.repo}`, name) : null;
    if (path && pull) {
      items.push({ label: t("pr.rebaseBranchStack"), onClick: () => void state.rebasePullStack(path, pull.number, true) });
    }
    if (!b.current && current) {
      items.push({ label: `Merge into ${current}`, onClick: () => merge(name) });
      items.push({ label: `Rebase ${current} onto ${name}`, onClick: () => rebase(name) });
    }
    items.push({ label: t("graph.solo"), onClick: () => soloBranch(name) });
    items.push({
      label: pinnedRefs.includes(name) ? t("graph.unpin") : t("graph.pin"),
      onClick: () => togglePin(name),
    });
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
    if (!b.current)
      items.push({ label: "Delete branch", danger: true, onClick: () => branchDelete(name, false) });
    setMenu({ x: e.clientX, y: e.clientY, items });
  }

  function remoteBranchMenu(e: ReactMouseEvent, full: string, short: string) {
    e.preventDefault();
    e.stopPropagation();
    const items: MenuItem[] = [
      { label: `Checkout ${short}`, onClick: () => checkout(short, full) },
    ];
    if (current) {
      items.push({ label: `Rebase ${current} onto ${full}`, onClick: () => rebase(`refs/remotes/${full}`) });
    }
    items.push({ label: t("graph.solo"), onClick: () => soloBranch(full) });
    items.push({
      label: pinnedRefs.includes(full) ? t("graph.unpin") : t("graph.pin"),
      onClick: () => togglePin(full),
    });
    const tracking = splitRemoteBranch(full, remotes.map(({ name }) => name));
    if (tracking) {
      const { remote, branch } = tracking;
      const configured = remotes.some(({ name }) => name === remote);
      items.push({
        label: configured ? `Delete ${branch} on ${remote}` : `Delete local reference ${full}`,
        danger: true,
        onClick: () => deleteRemoteBranch(remote, branch, !configured),
      });
    }
    const opened = { x: e.clientX, y: e.clientY, items };
    setMenu(opened);
    const path = useRepos.getState().selected?.path;
    if (path && current) {
      void remoteMergeItems(path, full, current).then((mergeItems) => {
        if (useRepos.getState().selected?.path !== path) return;
        setMenu((previous) => previous === opened
          ? { ...opened, items: [items[0], ...mergeItems, ...items.slice(1)] } : previous);
      }).catch(() => {});
    }
  }

  function tagMenu(e: ReactMouseEvent, tag: string) {
    e.preventDefault();
    e.stopPropagation();
    setMenu({
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: `Checkout ${tag}`, onClick: () => checkout(tag) },
        {
          label: "Create branch here…",
          onClick: () =>
            setPrompt({
              title: `New branch at ${tag}`,
              placeholder: "branch name",
              submitLabel: "Create",
              onSubmit: (n) => createBranchAt(n, tag, true),
            }),
        },
        { label: "Delete tag", danger: true, onClick: () => tagDelete(tag) },
      ],
    });
  }

  function remoteMenu(e: ReactMouseEvent, name: string) {
    e.preventDefault();
    e.stopPropagation();
    const r = remotes.find((x) => x.name === name);
    const update = r && bitbucketSshMigration(r.url);
    setMenu({
      x: e.clientX,
      y: e.clientY,
      items: [
        ...(update ? [{
          label: t("remote.migrateBitbucket"),
          onClick: () => setPrompt({
            title: t("remote.migrateBitbucket"),
            initial: update,
            submitLabel: "Save",
            onSubmit: (url) => setRemoteUrl(name, url),
          }),
        }] : []),
        {
          label: "Set URL…",
          onClick: () =>
            setPrompt({
              title: `Set ${name} URL`,
              initial: r?.url,
              submitLabel: "Save",
              onSubmit: (u) => setRemoteUrl(name, u),
            }),
        },
        {
          label: "Rename…",
          onClick: () =>
            setPrompt({
              title: "Rename remote",
              initial: name,
              submitLabel: "Rename",
              onSubmit: (nn) => renameRemote(name, nn),
            }),
        },
        { label: "Remove remote", danger: true, onClick: () => removeRemote(name) },
      ],
    });
  }

  function addRemoteFlow() {
    setPrompt({
      title: "New remote — name",
      placeholder: "origin",
      submitLabel: "Next",
      onSubmit: (name) =>
        setPrompt({
          title: `New remote — URL for "${name}"`,
          placeholder: "https://… or git@…",
          submitLabel: "Add",
          onSubmit: (url) => addRemote(name, url),
        }),
    });
  }

  // ---- tree row renderers -------------------------------------------------
  function renderTree<T>(
    nodes: TreeNode<T>[],
    depth: number,
    keyPrefix: string,
    leaf: (data: T, node: TreeNode<T>, depth: number) => ReactNode,
  ): ReactNode {
    return nodes.map((n) => {
      const pad = 10 + depth * 13;
      const isFolder = n.children.length > 0;
      if (!isFolder && n.leaf !== undefined) return <Fragment key={n.path}>{leaf(n.leaf, n, depth)}</Fragment>;
      const key = `${keyPrefix}:${n.path}`;
      const open = folderOpen(key);
      return (
        <Fragment key={n.path}>
          <div className="exp-folder" style={{ paddingLeft: pad }} onClick={() => toggleFolder(key)}>
            <span className="exp-caret">{open ? "▾" : "▸"}</span>
            <span className="exp-folder__name">{n.name}</span>
          </div>
          {n.leaf !== undefined && leaf(n.leaf, n, depth)}
          {open && renderTree(n.children, depth + 1, keyPrefix, leaf)}
        </Fragment>
      );
    });
  }

  const pinBtn = (ref: string) => {
    const pinned = pinnedRefs.includes(ref);
    return (
      <button
        className={"exp-pin" + (pinned ? " exp-pin--on" : "")}
        title={pinned ? t("graph.unpin") : t("graph.pin")}
        aria-label={pinned ? t("graph.unpin") : t("graph.pin")}
        onClick={(e) => {
          e.stopPropagation();
          void togglePin(ref);
        }}
      >
        <Icon name="pin" size={12} />
      </button>
    );
  };

  const localLeaf = (b: LocalBranch, node: TreeNode<LocalBranch>, depth: number) => (
    <div
      className={
        "exp-branch" +
        (b.current ? " exp-branch--current" : "") +
        (pinnedRefs.includes(node.path) ? " exp-branch--pinned" : "")
      }
      style={{ paddingLeft: 10 + depth * 13 }}
      title={node.path}
      onDoubleClick={() => !b.current && checkout(node.path)}
      onContextMenu={(e) => localMenu(e, node.path, b)}
    >
      <span className="exp-branch__dot">{b.current ? "●" : ""}</span>
      <span className="exp-branch__name">{node.name}</span>
      <span className="exp-branch__track">
        {b.ahead > 0 && <span className="trk trk--ahead">↑{b.ahead}</span>}
        {b.behind > 0 && <span className="trk trk--behind">↓{b.behind}</span>}
      </span>
      {pinBtn(node.path)}
    </div>
  );

  const remoteLeaf = (full: string, node: TreeNode<string>, depth: number) => (
    <div
      className={"exp-branch" + (pinnedRefs.includes(full) ? " exp-branch--pinned" : "")}
      style={{ paddingLeft: 10 + depth * 13 }}
      title={full}
      onDoubleClick={() => checkout(node.path, full)}
      onContextMenu={(e) => remoteBranchMenu(e, full, node.path)}
    >
      <span className="exp-branch__dot" />
      <span className="exp-branch__name">{node.name}</span>
      {pinBtn(full)}
    </div>
  );

  // ---- sections -----------------------------------------------------------
  const sec = (
    id: string,
    title: string,
    body: ReactNode,
    opts: { count?: number; actions?: ReactNode } = {},
  ) => {
    const c = conf(id);
    const open = c.open || !!filter && (id === "local" || id === "remote");
    return (
      <div className="exp-sec">
        <div className="exp-sec__head" onClick={() => toggleSec(id)}>
          <span className="exp-caret">{open ? "▾" : "▸"}</span>
          {SECTION_ICON[id] && (
            <span className="exp-sec__icon">
              <Icon name={SECTION_ICON[id]} size={13} />
            </span>
          )}
          <span className="exp-sec__title">{title}</span>
          {opts.count != null && opts.count > 0 && (
            <span className="exp-sec__count">{opts.count}</span>
          )}
          <span className="exp-sec__spacer" />
          {opts.actions && (
            <span className="exp-sec__actions" onClick={(e) => e.stopPropagation()}>
              {opts.actions}
            </span>
          )}
        </div>
        {open && (
          <div className="exp-sec__wrap">
            <div className="exp-sec__body" style={{ height: c.h }}>
              {body}
            </div>
            <div className="exp-sec__resize" onMouseDown={(e) => startResize(id, e)} />
          </div>
        )}
      </div>
    );
  };

  const plus = (label: string, onClick: () => void) => (
    <button className="exp-add" title={label} aria-label={label} onClick={onClick}>
      <Icon name="add" size={14} />
    </button>
  );

  return (
    <aside className="explorer">
      <div className="exp-head">
        <button
          className="exp-drawer-toggle"
          title={reposDrawerOpen ? "Hide repositories" : "Show repositories"}
          aria-label={reposDrawerOpen ? "Hide repositories" : "Show repositories"}
          onClick={() => toggleReposDrawer()}
        >
          <Icon name={reposDrawerOpen ? "drawerOpen" : "drawerClosed"} size={16} />
        </button>
        <div className="exp-head__main">
          <span className="exp-head__name" title={selected.path}>
            {selected.alias ?? selected.name}
          </span>
          <span className="exp-head__branch">{current ?? "—"}</span>
        </div>
        {forge?.provider && !forge.hasToken && (
          <button className="link-btn" onClick={() => toggleForge(true)} title="Connect access token">
            {t("exp.connect")}
          </button>
        )}
        <button
          className="exp-drawer-toggle"
          title="Close repository"
          aria-label="Close repository"
          onClick={() => closeRepo()}
        >
          <Icon name="close" size={15} />
        </button>
      </div>

      <div className="exp-search">
        <input type="search" className="new-branch__input" value={branchQuery}
          aria-label={t("exp.searchBranches")} placeholder={t("exp.searchBranches")}
          onChange={(event) => setBranchQuery(event.target.value)} />
      </div>
      <div className="exp-sections">
        {sec(
          "local",
          "LOCAL",
          visibleLocal.length === 0 ? (
            <div className="exp-empty">{t(filter ? "sidebar.noMatch" : "exp.noBranches")}</div>
          ) : (
            <div className="exp-tree">{renderTree(localTree, 0, "local", localLeaf)}</div>
          ),
          {
            count: visibleLocal.length,
            actions: plus("New branch", () =>
              setPrompt({
                title: "New branch",
                placeholder: "branch name",
                submitLabel: "Create",
                onSubmit: (n) => createBranch(n, true),
              }),
            ),
          },
        )}

        {sec(
          "remote",
          "REMOTE",
          remoteNames.length === 0 ? (
            <div className="exp-empty">{t(filter ? "sidebar.noMatch" : "exp.noRemotes")}</div>
          ) : (
            <div className="exp-tree">
              {remoteNames.map((rn) => {
                const r = remotes.find((x) => x.name === rn);
                const tree = remoteGroups.get(rn) ?? [];
                const key = `remoteg:${rn}`;
                const open = folderOpen(key);
                return (
                  <Fragment key={rn}>
                    <div
                      className="exp-folder exp-folder--remote"
                      style={{ paddingLeft: 10 }}
                      onClick={() => toggleFolder(key)}
                      onContextMenu={(e) => remoteMenu(e, rn)}
                      title={r?.url}
                    >
                      <span className="exp-caret">{open ? "▾" : "▸"}</span>
                      <span className="exp-folder__name">{rn}</span>
                    </div>
                    {open && renderTree(tree, 1, "remote", remoteLeaf)}
                  </Fragment>
                );
              })}
            </div>
          ),
          { count: remoteNames.length, actions: plus("Add remote", addRemoteFlow) },
        )}

        {sec(
          "tags",
          "TAGS",
          tags.length === 0 ? (
            <div className="exp-empty">{t("exp.noTags")}</div>
          ) : (
            tags.map((tag) => (
              <div
                key={tag}
                className="exp-branch"
                title={tag}
                onDoubleClick={() => checkout(tag)}
                onContextMenu={(e) => tagMenu(e, tag)}
              >
                <span className="exp-branch__dot" />
                <span className="exp-branch__name">{tag}</span>
              </div>
            ))
          ),
          { count: tags.length },
        )}

        {forge?.hasToken &&
          sec(
            "pulls",
            "PULL REQUESTS",
            pullList.loading && pulls.length === 0 ? (
              <div className="exp-empty">Loading…</div>
            ) : pulls.length === 0 ? (
              <div className="exp-empty">{pullList.error ?? t("exp.noPulls")}</div>
            ) : (
              <div className="exp-tree">
                {pulls.map((p) => (
                  <div
                    key={p.number}
                    className="exp-pr"
                    title={`${p.source} → ${p.target} · ${p.author}`}
                    onClick={() => openExternal(p.url)}
                    onContextMenu={(event) => {
                      const reviewUrl = gitKrakenReviewUrl(p.url);
                      const items: MenuItem[] = [];
                      if (forge.provider === "github") items.push({ label: t("pr.viewDiff"), onClick: () => viewPullDiff(p) });
                      if (reviewUrl) items.push({ label: t("pr.reviewOnGitKraken"), onClick: () => openExternal(reviewUrl) });
                      if (!items.length) return;
                      event.preventDefault();
                      event.stopPropagation();
                      setMenu({ x: event.clientX, y: event.clientY, items });
                    }}
                  >
                    <span className={"forge-state forge-state--" + (p.draft ? "draft" : p.state)}>
                      {p.draft ? "draft" : p.state}
                    </span>
                    <span className="exp-pr__num">#{p.number}</span>
                    <span className="exp-pr__title">{p.title}</span>
                  </div>
                ))}
              </div>
            ),
            { count: pulls.length, actions: plus("New pull request", () => setPrOpen(true)) },
          )}

        {forge?.hasToken && sec(
          "issues", t("forge.issues"),
          <ExplorerIssues key={selected.path} path={selected.path} />,
          { count: issueCount, actions: <button type="button" className="link-btn"
            onClick={() => void loadIssues()}>{t("common.refresh")}</button> },
        )}

        {sec(
          "stashes",
          "STASHES",
          stashes.length === 0 ? (
            <div className="exp-empty">{t("exp.noStashes")}</div>
          ) : (
            stashes.map((s) => (
              <div key={s.id} className="exp-row" title={s.message}>
                <span className="exp-row__main">{s.message}</span>
                <span className="exp-row__actions">
                  <button className="link-btn" onClick={() => stashApply(s.id)}>
                    Apply
                  </button>
                  <button className="link-btn" onClick={() => stashPop(s.id)}>
                    Pop
                  </button>
                  <button className="link-btn link-btn--danger" onClick={() => stashDrop(s.id)}>
                    Drop
                  </button>
                </span>
              </div>
            ))
          ),
          { count: stashes.length },
        )}

        {sec(
          "worktrees",
          "WORKTREES",
          <>
            {worktrees.length > 1 && (
              <input className="exp-search" type="search" value={worktreeQuery}
                aria-label={t("worktrees.search")} placeholder={t("worktrees.search")}
                onChange={(event) => setWorktreeQuery(event.target.value)} />
            )}
            {worktrees.filter((w) => matchesWorktree(worktreeQuery, w.branch, w.path)).map((w) => {
              const label = w.branch ?? w.head.slice(0, 7);
              const folder = worktreeFolder(w.path);
              return (
                <div key={w.path}>
                  <div className="exp-row" title={w.path} onContextMenu={canStartAgent ? (event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    setMenu({
                      x: event.clientX, y: event.clientY,
                      items: [{
                        label: t("agents.startHere"),
                        onClick: () => setAgentWorktree({ repo: selected.path, path: w.path }),
                      }],
                    });
                  } : undefined}>
                    <span className="exp-row__main">
                      <button className="link-btn" aria-current={w.path === selected.path ? "page" : undefined}
                        onClick={() => void openRepo(w.path)}>
                        {label}
                      </button>
                      {folder && folder !== label && <span className="wt-tag">{folder}</span>}
                      {w.isMain && <span className="wt-tag">main</span>}
                      {w.locked && <span className="wt-tag">🔒</span>}
                      <WorktreeIndicators path={w.path} />
                    </span>
                    {!w.isMain && (
                      <span className="exp-row__actions">
                        <button
                          className="link-btn link-btn--danger"
                          onClick={() => removeWorktree(w.path, true)}
                          title="Remove worktree (keep branch)"
                        >
                          Remove
                        </button>
                        {w.branch && (
                          <button
                            className="link-btn link-btn--danger"
                            onClick={() => removeWorktree(w.path, true, w.branch!)}
                            title="Remove worktree and delete its branch"
                          >
                            +branch
                          </button>
                        )}
                      </span>
                    )}
                  </div>
                  {agentWorktree?.repo === selected.path && agentWorktree.path === w.path && (
                    <StartAgentInWorktree fixedPath={w.path} onStarted={() => setAgentWorktree(undefined)}
                      onCancel={() => setAgentWorktree(undefined)} />
                  )}
                </div>
              );
            })}
          </>,
          {
            count: worktrees.length,
            actions: plus("New worktree", () => setWorktreeSource({ path: selected.path, ref: "HEAD" })),
          },
        )}

        {submodules.length > 0 &&
          sec(
            "submodules",
            "SUBMODULES",
            <>
              <div className="exp-subhead">
                <button className="link-btn" onClick={() => updateSubmodule(null, true)}>
                  Update all
                </button>
                <button className="link-btn" onClick={() => syncSubmodules()}>
                  Sync
                </button>
              </div>
              {submodules.map((sm) => (
                <div key={sm.path} className="exp-row" title={`${sm.status} · ${sm.sha} ${sm.describe}`}>
                  <span className={"gmark gmark--" + sm.status}>{SM_GLYPH[sm.status] ?? "•"}</span>
                  <span className="exp-row__main">{sm.path}</span>
                  <span className="exp-row__actions">
                    <button
                      className="link-btn"
                      onClick={() => updateSubmodule(sm.path, sm.status === "uninitialized")}
                    >
                      {sm.status === "uninitialized" ? "Init" : "Update"}
                    </button>
                  </span>
                </div>
              ))}
            </>,
            { count: submodules.length },
          )}

        {sec("agents", "AGENTS", <AgentsPanel />, { count: sessions.length })}

        {sec(
          "gitflow",
          "GITFLOW",
          !gitflow?.initialized ? (
            <div className="exp-pad">
              <div className="exp-empty">
                No <code>develop</code> branch. Initialize gitflow to create it from{" "}
                <code>{gitflow?.main ?? "main"}</code>.
              </div>
              <button className="tbtn tbtn--primary" onClick={() => gitflowInit()}>
                Initialize
              </button>
            </div>
          ) : (
            <div className="exp-pad">
              <div className="flow-bases">
                <span className="ref ref--local">{gitflow.main}</span>
                <span className="ref ref--local">{gitflow.develop}</span>
              </div>
              {gitflow.currentKind && (
                <div className="exp-row">
                  <span className="exp-row__main">
                    On {gitflow.currentKind} <b>{gitflow.currentName}</b>
                  </span>
                  <button
                    className="tbtn tbtn--primary"
                    onClick={() => gitflowFinish(gitflow.currentKind, gitflow.currentName)}
                  >
                    Finish
                  </button>
                </div>
              )}
              {gitflow.currentKind === "feature" && !status?.rebaseInProgress && (
                <button className="tbtn"
                  onClick={() => void gitflowFinish("feature", gitflow.currentName, true)}>
                  {t("gitflow.rebaseFinish")}
                </button>
              )}
              <FlowStart onStart={gitflowStart} />
              <label>
                <input type="checkbox" checked={gitflow.updateSubmodules ?? false}
                  onChange={(event) => void gitflowSetUpdateSubmodules(event.target.checked)} />
                {t("gitflow.updateSubmodules")}
              </label>
            </div>
          ),
        )}

        {lfs?.used &&
          sec(
            "lfs",
            "LFS",
            <>
              <div className="exp-subhead">
                <span className="lfs-ver" title={lfs.version}>
                  {lfs.version.split(" ")[0] || "git-lfs"}
                </span>
                <button className="link-btn" onClick={() => lfsPull()}>
                  Pull
                </button>
              </div>
              <LfsTrack onTrack={lfsTrack} />
              {lfs.patterns.length > 0 && (
                <div className="lfs-patterns">
                  {lfs.patterns.map((p) => (
                    <span key={p} className="lfs-pat">
                      {p}
                    </span>
                  ))}
                </div>
              )}
              {lfs.files.length === 0 && <div className="exp-empty">No LFS files</div>}
              {lfs.files.map((f) => (
                <div key={f.path} className="exp-row" title={f.oid}>
                  <span className={"gmark " + (f.downloaded ? "gmark--ok" : "gmark--pointer")}>
                    {f.downloaded ? "●" : "○"}
                  </span>
                  <span className="exp-row__main">{f.path}</span>
                  {f.lockOwner && <span className="lfs-lock">🔒 {f.lockOwner}</span>}
                  <span className="exp-row__actions">
                    <button className="link-btn" onClick={() => lfsLock(f.path, !f.lockOwner)}>
                      {f.lockOwner ? "Unlock" : "Lock"}
                    </button>
                  </span>
                </div>
              ))}
            </>,
            { count: lfs.files.length },
          )}
      </div>

      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={closeMenu} />}
      {worktreeSource?.path === selected.path && (
        <PromptModal
          title="New worktree"
          placeholder="New branch name"
          submitLabel="Create"
          onSubmit={(name) => {
            const ref = worktreeSource.ref;
            setWorktreeSource(undefined);
            if (useRepos.getState().selected?.path === worktreeSource.path) {
              void addWorktree(name, true, ref === "HEAD" ? undefined : ref);
            }
          }}
          onCancel={() => setWorktreeSource(undefined)}
        >
          <label>Start from{" "}
            <AgentBaseSelect label="Worktree start ref" value={worktreeSource.ref}
              onChange={(ref) => setWorktreeSource({ path: worktreeSource.path, ref })} disabled={false} />
          </label>
        </PromptModal>
      )}
      {prompt && (
        <PromptModal
          title={prompt.title}
          placeholder={prompt.placeholder}
          initial={prompt.initial}
          submitLabel={prompt.submitLabel}
          onSubmit={(v) => {
            const fn = prompt.onSubmit;
            setPrompt(null);
            fn(v);
          }}
          onCancel={() => setPrompt(null)}
        />
      )}
    </aside>
  );
}

function FlowStart({ onStart }: { onStart: (kind: string, name: string) => void }) {
  const [kind, setKind] = useState("feature");
  const [name, setName] = useState("");
  const go = () => {
    const n = name.trim();
    if (!n) return;
    setName("");
    onStart(kind, n);
  };
  return (
    <div className="flow-start">
      <select className="sign-select" value={kind} onChange={(e) => setKind(e.target.value)}>
        <option value="feature">feature</option>
        <option value="release">release</option>
        <option value="hotfix">hotfix</option>
      </select>
      <input
        className="new-branch__input"
        {...inputProps}
        placeholder="name"
        value={name}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => e.key === "Enter" && go()}
      />
      <button className="tbtn tbtn--primary" onClick={go}>
        Start
      </button>
    </div>
  );
}

function LfsTrack({ onTrack }: { onTrack: (pattern: string) => void }) {
  const [pat, setPat] = useState("");
  const go = () => {
    const p = pat.trim();
    if (!p) return;
    setPat("");
    onTrack(p);
  };
  return (
    <div className="lfs-track">
      <input
        className="new-branch__input"
        {...inputProps}
        placeholder="track pattern, e.g. *.psd"
        value={pat}
        onChange={(e) => setPat(e.target.value)}
        onKeyDown={(e) => e.key === "Enter" && go()}
      />
      <button className="tbtn tbtn--primary" onClick={go}>
        Track
      </button>
    </div>
  );
}
