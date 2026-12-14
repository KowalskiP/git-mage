import { useT } from "../i18n/useT";
import { useRepos } from "../store/repos";

export function WorktreeIndicators({ path }: { path: string }) {
  const t = useT();
  const status = useRepos((state) => state.selected?.path === path ? state.status : null);
  const worktree = useRepos((state) => state.worktrees.find((tree) => tree.path === path));
  if (!status && !worktree) return null;

  const ahead = status?.ahead ?? worktree?.ahead ?? 0;
  const behind = status?.behind ?? worktree?.behind ?? 0;
  const dirty = status
    ? status.staged.length + status.unstaged.length + status.untracked.length + status.conflicted.length > 0
    : !!worktree?.changes;

  return (
    <span className="worktree-indicators">
      {ahead > 0 && <span className="trk trk--ahead" title={t("worktrees.ahead", { count: ahead })}>↑{ahead}</span>}
      {behind > 0 && <span className="trk trk--behind" title={t("worktrees.behind", { count: behind })}>↓{behind}</span>}
      {dirty && <span className="worktree-indicators__dirty" role="img"
        aria-label={t("worktrees.dirty")} title={t("worktrees.dirty")} />}
    </span>
  );
}
