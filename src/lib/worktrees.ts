export function worktreeFolder(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

export function matchesWorktree(query: string, branch: string | null, path: string): boolean {
  const needle = query.trim().toLowerCase();
  return !needle
    || (branch?.toLowerCase().includes(needle) ?? false)
    || worktreeFolder(path).toLowerCase().includes(needle);
}
