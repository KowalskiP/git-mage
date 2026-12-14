/** Resolve overlapping remote names before splitting off the branch path. */
export function splitRemoteBranch(full: string, remoteNames: readonly string[]) {
  let remote = "";
  for (const name of remoteNames) {
    if (name.length > remote.length && full.startsWith(`${name}/`)) remote = name;
  }
  if (!remote) {
    const slash = full.indexOf("/");
    if (slash < 1) return null;
    remote = full.slice(0, slash);
  }
  return { remote, branch: full.slice(remote.length + 1) };
}

/** GitHub identifies a fork by host, owner and repository, regardless of Git transport. */
export function githubRemoteRepository(url: string, host = "github.com"): string | null {
  const expected = githubRemoteOrigin(host);
  if (!expected) return null;
  const scp = /^git@([^:]+):([\w.-]+\/[\w.-]+)\/?$/i.exec(url);
  let path: string | undefined;
  if (scp) {
    if (scp[1].toLowerCase() !== expected.hostname) return null;
    path = scp[2];
  }
  if (!path) {
    let remote: URL;
    try {
      remote = new URL(url);
    } catch {
      return null;
    }
    if (remote.protocol === "ssh:") {
      const sshHost = remote.hostname.toLowerCase();
      if (sshHost !== expected.hostname && !(expected.host === "github.com" && sshHost === "ssh.github.com")) return null;
    } else if (remote.protocol !== "https:" || remote.host !== expected.host) {
      return null;
    }
    path = /^\/([\w.-]+\/[\w.-]+)\/?$/.exec(remote.pathname)?.[1];
  }
  return path?.replace(/\.git$/i, "").toLowerCase() || null;
}

export function githubRemoteOrigin(host: string): URL | null {
  try {
    const url = new URL(`https://${host}`);
    return url.username || url.password || url.pathname !== "/" || url.search || url.hash ? null : url;
  } catch {
    return null;
  }
}

/** Only migrate the legacy Bitbucket Cloud SSH host, preserving the URL form. */
export function bitbucketSshMigration(url: string): string | null {
  const match = /^(ssh:\/\/(?:[^/@\s]+@)?|[^/@:\s]+@)(bitbucket\.org)(?=[:/])/i.exec(url);
  if (!match) return null;
  const separator = url[match[0].length];
  if (match[1].startsWith("ssh://") ? !/^(?:[:][0-9]+)?\/[^/]/.test(url.slice(match[0].length))
    : separator !== ":") return null;
  return `${match[1]}ssh.bitbucket.org${url.slice(match[0].length)}`;
}

export function failedBitbucketSshRemote(
  remotes: readonly { name: string; url: string; pushUrls?: string[] }[],
  error: string,
  pushing = false,
) {
  const destinations = remotes.flatMap<{ name: string; url: string; push?: true }>((remote) =>
    pushing && remote.pushUrls?.length
      ? remote.pushUrls.map((url) => ({ name: remote.name, url, push: true }))
      : [remote],
  );
  const legacy = destinations.filter(({ url }) => bitbucketSshMigration(url) !== null);
  const exact = legacy.filter(({ url }) => {
    const index = error.indexOf(url);
    return index >= 0
      && (index === 0 || /[\s"'(<]/.test(error[index - 1]))
      && (index + url.length === error.length || /[\s"')>]/.test(error[index + url.length]));
  });
  if (exact.length === 1) return exact[0];
  if (exact.length > 1 || legacy.length !== 1) return null;
  return /(?:\bconnect to host\s+|\bresolve hostname\s+|\bgit@)bitbucket\.org(?=[:\s]|$)/i.test(error)
    ? legacy[0]
    : null;
}
