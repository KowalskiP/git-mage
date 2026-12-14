import { expect, it } from "vitest";
import type { GraphRow, Worktree } from "../../types/git";
import { withWorktreeRows } from "./worktreeRows";

it("inserts only dirty sibling worktrees above their displayed tips and keeps other lanes connected", () => {
  const commit = (sha: string, column: number, edges: GraphRow["edges"] = []): GraphRow => ({
    sha, column, color: column, edges, author: "", summary: "", refs: [], time: 0, wip: false,
  });
  const primary = commit("main", 0, [{ from: 0, to: 0, color: 0 }, { from: 2, to: 2, color: 2 }]);
  const secondary = commit("feature", 2);
  const history = [primary, secondary];
  const tree = (path: string, head: string, other: Partial<Worktree> = {}): Worktree => ({
    path, head, branch: "feature", ahead: 0, behind: 0, changes: 2, isMain: false, locked: false, ...other,
  });
  const worktrees = [
    tree("/main", "main"),
    tree("/one", "feature"),
    tree("/detached", "feature", { branch: null }),
    tree("/clean", "feature", { changes: 0 }),
    tree("/outside-filter", "another-sha"),
  ];

  const rows = withWorktreeRows(history, worktrees, "/main");
  expect(rows.map((row) => row.sha)).toEqual(["main", "worktree:/one", "worktree:/detached", "feature"]);
  expect(rows[1]).toMatchObject({ column: 2, wip: true, edges: primary.edges });
  expect(rows[2].worktree).toMatchObject({ path: "/detached", branch: null, head: "feature" });
  expect(rows[3]).toBe(secondary);
  expect(history).toEqual([primary, secondary]);
});
