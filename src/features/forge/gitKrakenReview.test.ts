import { expect, it } from "vitest";
import { gitKrakenReviewUrl } from "./gitKrakenReview";

it.each([
  ["https://github.com/org/repo/pull/42?tab=files#review", "github/org/repo/pull/42"],
  ["https://gitlab.com/group/subgroup/project/-/merge_requests/12", "gitlab/group/subgroup/project/-/merge_requests/12"],
  ["https://dev.azure.com/org/Team%20Project/_git/repo/pullrequest/5", "azure/org/Team%20Project/repo/pull/5"],
  ["https://org.visualstudio.com/Project/_git/repo/pullrequest/5", "azure/org/Project/repo/pull/5"],
])("opens a public provider's PR in Code Review (%s)", (pull, route) => {
  expect(gitKrakenReviewUrl(pull)).toBe(`https://gitkraken.dev/review/${route}`);
});

it.each([
  "https://github.example.com/org/repo/pull/42",
  "https://github.com.example.com/org/repo/pull/42",
  "https://gitlab.internal/group/project/-/merge_requests/12",
  "https://bitbucket.org/team/repo/pull-requests/5",
  "https://example.com/collection/project/_git/repo/pullrequest/5",
  "https://github.com:8443/org/repo/pull/42",
  "https://github.com/org/repo/issues/42",
  "https://github.com/org%2Fgroup/repo/pull/42",
  "https://my-user@github.com/org/repo/pull/42",
])("keeps the Code Review action hidden for %s", (pull) => {
  expect(gitKrakenReviewUrl(pull)).toBeNull();
});
