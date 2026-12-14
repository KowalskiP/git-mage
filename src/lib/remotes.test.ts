import { expect, it } from "vitest";
import { bitbucketSshMigration, failedBitbucketSshRemote, githubRemoteRepository, splitRemoteBranch } from "./remotes";

it("matches GitHub repositories across HTTPS and both SSH forms", () => {
  expect(githubRemoteRepository("https://github.com/Team/Example.git")).toBe("team/example");
  expect(githubRemoteRepository("git@github.com:Team/Example")).toBe("team/example");
  expect(githubRemoteRepository("ssh://git@ssh.github.com:443/Team/Example.git")).toBe("team/example");
  expect(githubRemoteRepository("https://github.com.example.net/Team/Example.git")).toBeNull();
  expect(githubRemoteRepository("https://github.com/Team/Example/issues")).toBeNull();
  expect(githubRemoteRepository("git@git.example.net:Team/Example.git", "git.example.net:8443")).toBe("team/example");
  expect(githubRemoteRepository("https://git.example.net:8443/Team/Example.git", "git.example.net:8443")).toBe("team/example");
  expect(githubRemoteRepository("https://git.example.net/Team/Example.git", "git.example.net:8443")).toBeNull();
  expect(githubRemoteRepository("git@github.com:Team/Example.git", "git.example.net")).toBeNull();
});

it("matches the longest configured remote name including slash boundaries", () => {
  expect(splitRemoteBranch("team/origin/feature/login", ["team", "team/origin"]))
    .toEqual({ remote: "team/origin", branch: "feature/login" });
  expect(splitRemoteBranch("team/origin-alt/main", ["team", "team/origin"]))
    .toEqual({ remote: "team", branch: "origin-alt/main" });
  expect(splitRemoteBranch("old/main", []))
    .toEqual({ remote: "old", branch: "main" });
});

it("offers the migration only for a remote implicated in the SSH failure", () => {
  const origin = { name: "origin", url: "git@bitbucket.org:team/repo.git" };
  const backup = { name: "backup", url: "git@bitbucket.org:team/backup.git" };
  expect(failedBitbucketSshRemote([origin, backup], `fatal: could not read from ${backup.url}`)).toBe(backup);
  expect(failedBitbucketSshRemote([origin, backup], "ssh: connect to host bitbucket.org port 22: refused")).toBeNull();
  expect(failedBitbucketSshRemote([origin], "ssh: connect to host bitbucket.org port 22: refused")).toBe(origin);
  expect(failedBitbucketSshRemote([origin], "ssh: connect to host bitbucket.org.example port 22: refused")).toBeNull();
});

it("migrates only legacy Bitbucket SSH URLs", () => {
  expect(bitbucketSshMigration("git@bitbucket.org:team/repo.git"))
    .toBe("git@ssh.bitbucket.org:team/repo.git");
  expect(bitbucketSshMigration("ssh://git@bitbucket.org:443/team/repo.git"))
    .toBe("ssh://git@ssh.bitbucket.org:443/team/repo.git");
  for (const url of ["https://bitbucket.org/a/b", "git@ssh.bitbucket.org:a/b",
    "git@bitbucket.org.example:a/b", "ssh://bitbucket.org:abc/a/b"]) {
    expect(bitbucketSshMigration(url)).toBeNull();
  }
});

it("migrates the explicit push URL without changing the fetch URL", () => {
  const legacy = "git@bitbucket.org:team/repo.git";
  const origin = { name: "origin", url: "https://bitbucket.org/team/repo.git", pushUrls: [legacy] };
  const error = "ssh: connect to host bitbucket.org port 22: refused";
  expect(failedBitbucketSshRemote([origin], error)).toBeNull();
  expect(failedBitbucketSshRemote([origin], error, true)).toEqual({ name: "origin", url: legacy, push: true });
  const migrated = { ...origin, url: legacy, pushUrls: ["git@ssh.bitbucket.org:team/repo.git"] };
  expect(failedBitbucketSshRemote([migrated], error, true)).toBeNull();
});
