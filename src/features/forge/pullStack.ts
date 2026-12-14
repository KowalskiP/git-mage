import type { ForgePull } from "../../types/git";

/** Open PRs between branches of the same repository, from the immediate parent downward. */
export function pullAncestors(
  pulls: ForgePull[],
  repository: string,
  source: string,
  target: string,
): ForgePull[] {
  const identity = repository.toLowerCase();
  const candidates = pulls.filter((pull) =>
    pull.state === "open" &&
    pull.headRepository?.toLowerCase() === identity &&
    pull.baseRepository?.toLowerCase() === identity
  );
  const seen = new Set([source]);
  const ancestors: ForgePull[] = [];
  let branch = target;
  while (!seen.has(branch)) {
    const matches = candidates.filter((pull) => pull.source === branch);
    if (matches.length !== 1) return ancestors;
    const [parent] = matches;
    seen.add(branch);
    ancestors.push(parent);
    branch = parent.target;
  }
  return [];
}

export function rebasePlan(pulls: ForgePull[], repository: string, selected: ForgePull) {
  const identity = repository.toLowerCase();
  if (selected.state !== "open" ||
      selected.headRepository?.toLowerCase() !== identity ||
      selected.baseRepository?.toLowerCase() !== identity) return null;

  const candidates = pulls.filter((pull) =>
    pull.state === "open" &&
    pull.headRepository?.toLowerCase() === identity &&
    pull.baseRepository?.toLowerCase() === identity
  );
  if (candidates.filter((pull) => pull.source === selected.source).length !== 1) return null;
  const ancestors = pullAncestors(candidates, repository, selected.source, selected.target);
  const root = ancestors[ancestors.length - 1] ?? selected;
  const base = root.target;
  if (candidates.some((pull) => pull.source === base)) return null;

  const ordered = [root];
  const seen = new Set([root.source]);
  for (const parent of ordered) {
    for (const child of candidates.filter((pull) => pull.target === parent.source)) {
      if (seen.has(child.source) ||
          candidates.filter((pull) => pull.source === child.source).length !== 1) return null;
      ordered.push(child);
      seen.add(child.source);
    }
  }
  if (ordered.length < 2) return null;
  return {
    base,
    branches: ordered.map((pull) => pull.source),
    parents: ordered.map((pull) => pull.target),
    pulls: ordered.map((pull) => pull.number),
    remoteHeads: ordered.map((pull) => pull.headSha ?? null),
  };
}

/** A local branch can match only an unambiguous same-repository stack. */
export function branchStackPull(pulls: ForgePull[], repository: string, branch: string): ForgePull | null {
  const identity = repository.toLowerCase();
  const matches = pulls.filter((pull) =>
    pull.state === "open" && pull.source === branch &&
    pull.headRepository?.toLowerCase() === identity &&
    pull.baseRepository?.toLowerCase() === identity
  );
  const pull = matches.length === 1 ? matches[0] : undefined;
  return pull && rebasePlan(pulls, repository, pull) ? pull : null;
}
