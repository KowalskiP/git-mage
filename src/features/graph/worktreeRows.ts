import type { GraphRow, Worktree } from "../../types/git";

export type WorktreeGraphRow = GraphRow & { worktree?: Worktree };

export function withWorktreeRows(history: GraphRow[], worktrees: Worktree[], activePath: string): WorktreeGraphRow[] {
  const byHead = new Map<string, Worktree[]>();
  for (const worktree of worktrees) {
    if (!worktree.changes || worktree.path === activePath || !worktree.head) continue;
    const siblings = byHead.get(worktree.head) ?? [];
    siblings.push(worktree);
    byHead.set(worktree.head, siblings);
  }
  if (!byHead.size) return history;

  return history.flatMap((row, index) => {
    const siblings = row.wip ? undefined : byHead.get(row.sha);
    if (!siblings) return [row];
    const lanes = new Map(history[index - 1]?.edges.map((edge) => [edge.to, edge.color]));
    lanes.set(row.column, row.color);
    const edges = [...lanes].map(([column, color]) => ({ from: column, to: column, color }));
    return [
      ...siblings.map((worktree) => ({
        sha: `worktree:${worktree.path}`,
        summary: "",
        author: "",
        time: 0,
        refs: [],
        column: row.column,
        color: row.color,
        edges,
        wip: true,
        worktree,
      })),
      row,
    ];
  });
}
