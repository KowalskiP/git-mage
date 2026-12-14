import { expect, it } from "vitest";
import type { ForgePull } from "../../types/git";
import { pullAncestors, rebasePlan } from "./pullStack";

function pull(number: number, source: string, target: string, head = "org/repo"): ForgePull {
  return {
    number, source, target, headRepository: head, baseRepository: "org/repo",
    title: source, author: "dev", state: "open", draft: false, url: "", updated: "",
  };
}

it("follows the same-repository chain and excludes matching fork branch names", () => {
  const parent = pull(10, "middle", "base");
  const root = pull(9, "base", "main");
  const fork = pull(11, "middle", "main", "someone/repo");
  expect(pullAncestors([fork, root, parent], "Org/Repo", "top", "middle")).toEqual([parent, root]);
  expect(pullAncestors([fork], "org/repo", "top", "middle")).toEqual([]);
});

it("rejects a cycle or ambiguous immediate parent", () => {
  const parent = pull(10, "middle", "top");
  expect(pullAncestors([parent], "org/repo", "top", "middle")).toEqual([]);
  expect(pullAncestors([parent, pull(11, "middle", "main")], "org/repo", "top", "middle")).toEqual([]);
});

it("plans the whole linear stack from the bottom, middle, and top PR", () => {
  const lower = pull(10, "lower", "main");
  const middle = pull(11, "middle", "lower");
  const top = pull(12, "top", "middle");
  const pulls = [top, lower, middle];
  for (const selected of pulls) {
    expect(rebasePlan(pulls, "org/repo", selected)).toEqual({
      base: "main", branches: ["lower", "middle", "top"], parents: ["main", "lower", "middle"], pulls: [10, 11, 12], remoteHeads: [null, null, null],
    });
  }
});

it("includes siblings under the same root without pulling in unrelated PRs", () => {
  const lower = pull(10, "lower", "main");
  const left = pull(11, "left", "lower");
  const right = pull(12, "right", "lower");
  const standalone = pull(13, "other", "main");
  for (const selected of [lower, left, right]) {
    expect(rebasePlan([lower, left, right, standalone], "org/repo", selected)).toEqual({
      base: "main", branches: ["lower", "left", "right"], parents: ["main", "lower", "lower"], pulls: [10, 11, 12], remoteHeads: [null, null, null],
    });
  }
});
