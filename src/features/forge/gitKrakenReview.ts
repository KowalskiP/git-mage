/** Translate a public forge PR URL to the corresponding GitKraken Code Review route. */
export function gitKrakenReviewUrl(pullUrl: string): string | null {
  let url: URL;
  let parts: string[];
  try {
    url = new URL(pullUrl);
    parts = url.pathname.replace(/^\//, "").replace(/\/$/, "").split("/").map(decodeURIComponent);
  } catch {
    return null;
  }
  if (url.protocol !== "https:" || url.port || url.username || url.password
    || parts.some((part) => !part || part === "." || part === ".." || /[/\\\u0000-\u001f]/.test(part))) {
    return null;
  }

  const number = parts[parts.length - 1];
  if (!number || !/^[1-9]\d*$/.test(number)) return null;

  const origin = "https://gitkraken.dev/review";
  const path = (...segments: string[]) => segments.map(encodeURIComponent).join("/");
  if (url.hostname === "github.com" && parts.length === 4 && parts[2] === "pull") {
    return `${origin}/github/${path(parts[0], parts[1])}/pull/${number}`;
  }
  if (url.hostname === "gitlab.com" && parts.length >= 5
    && parts[parts.length - 3] === "-" && parts[parts.length - 2] === "merge_requests") {
    return `${origin}/gitlab/${path(...parts.slice(0, -3))}/-/merge_requests/${number}`;
  }

  const legacyAzureOrg = /^([a-z0-9-]+)\.visualstudio\.com$/.exec(url.hostname)?.[1];
  const azure = legacyAzureOrg ? [legacyAzureOrg, ...parts] : parts;
  if ((url.hostname === "dev.azure.com" || legacyAzureOrg) && azure.length === 6
    && azure[2] === "_git" && azure[4] === "pullrequest") {
    return `${origin}/azure/${path(azure[0], azure[1], azure[3])}/pull/${number}`;
  }
  return null;
}
