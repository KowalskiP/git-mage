import { useEffect, useState } from "react";
import {
  jiraConnect, jiraConnection, jiraDisconnect, jiraIssues, jiraProjects, openExternal,
  type JiraConnection, type JiraDeployment, type JiraIssue, type JiraIssuePage, type JiraProject,
} from "../../ipc/commands";
import { useRepos } from "../../store/repos";
import { IssueAgentLauncher } from "./IssueAgentLauncher";
import { useT } from "../../i18n/useT";

export function JiraPanel({ onStart }: { onStart: () => void }) {
  const t = useT();
  const [connection, setConnection] = useState<JiraConnection | null>();
  const [deployment, setDeployment] = useState<JiraDeployment>("cloud");
  const [site, setSite] = useState("");
  const [email, setEmail] = useState("");
  const [token, setToken] = useState("");
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const [projects, setProjects] = useState<JiraProject[]>();
  const [query, setQuery] = useState("");
  const [project, setProject] = useState("");
  const [page, setPage] = useState<{ project: string; data: JiraIssuePage }>();
  const [loadingMore, setLoadingMore] = useState(false);
  const [issue, setIssue] = useState<{ row: JiraIssue; path: string; mode: "agent" | "branch" }>();
  const selected = useRepos((s) => s.selected);
  const availableAgents = useRepos((s) => s.agents).filter((entry) => entry.available);

  useEffect(() => {
    setIssue(undefined);
  }, [selected?.path]);

  useEffect(() => {
    let cancelled = false;
    void jiraConnection().then(
      (value) => { if (!cancelled) setConnection(value ?? null); },
      (failure: unknown) => { if (!cancelled) { setConnection(null); setError(String(failure)); } },
    );
    return () => { cancelled = true; };
  }, []);

  useEffect(() => {
    if (!connection) return;
    let cancelled = false;
    void jiraProjects().then(
      (value) => { if (!cancelled) setProjects(value); },
      (failure: unknown) => { if (!cancelled) setError(String(failure)); },
    );
    return () => { cancelled = true; };
  }, [connection]);

  useEffect(() => {
    if (!connection || !project) return;
    let cancelled = false;
    void jiraIssues(project).then(
      (data) => { if (!cancelled) setPage({ project, data }); },
      (failure: unknown) => { if (!cancelled) setError(String(failure)); },
    );
    return () => { cancelled = true; };
  }, [connection, project]);

  async function connect() {
    setSaving(true);
    setError("");
    try {
      setConnection(await jiraConnect(site, email, token, deployment));
      setToken("");
    } catch (failure) {
      setError(String(failure));
    } finally {
      setSaving(false);
    }
  }

  async function disconnect() {
    setSaving(true);
    setError("");
    try {
      await jiraDisconnect();
      setConnection(null);
      setProjects(undefined);
      setProject("");
      setIssue(undefined);
      setPage(undefined);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setSaving(false);
    }
  }

  async function loadMore() {
    const cursor = page?.data.nextPageToken;
    if (!cursor || loadingMore || page?.project !== project) return;
    setLoadingMore(true);
    setError("");
    try {
      const next = await jiraIssues(project, cursor);
      setPage((previous) => previous?.project === project && previous.data.nextPageToken === cursor
        ? { project, data: { ...next, issues: [...previous.data.issues, ...next.issues] } }
        : previous);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setLoadingMore(false);
    }
  }

  if (connection === undefined) return <p role="status">{t("common.loading")}</p>;

  const tokenLabel = t(deployment === "cloud" ? "jira.token" : "jira.pat");
  if (!connection) return (
    <form className="forge-connect" onSubmit={(event) => { event.preventDefault(); void connect(); }}>
      {error && <div role="alert">{error}</div>}
      <select aria-label={t("jira.deployment")} value={deployment} disabled={saving}
        onChange={(event) => {
          setDeployment(event.target.value === "dataCenter" ? "dataCenter" : "cloud");
          setToken("");
          setError("");
        }}>
        <option value="cloud">Jira Cloud</option>
        <option value="dataCenter">Jira Data Center</option>
      </select>
      <input className="new-branch__input" type="url" required value={site}
        aria-label={t("jira.site")} placeholder={deployment === "cloud" ? "https://example.atlassian.net" : "https://jira.example.com"}
        onChange={(event) => setSite(event.target.value)} />
      {deployment === "cloud" && <input className="new-branch__input" type="email" required value={email}
        aria-label={t("jira.email")} placeholder={t("jira.email")}
        onChange={(event) => setEmail(event.target.value)} />}
      <input className="new-branch__input" type="password" required value={token} autoComplete="off"
        aria-label={tokenLabel} placeholder={tokenLabel}
        onChange={(event) => setToken(event.target.value)} />
      <button className="btn" disabled={saving}>{t("exp.connect")}</button>
    </form>
  );

  const needle = query.trim().toLowerCase();
  const matches = projects?.filter(({ key, name }) =>
    key.toLowerCase().includes(needle) || name.toLowerCase().includes(needle)) ?? [];
  const visible = page?.project === project ? page.data : undefined;

  return (
    <div className="jira-panel">
      <div className="forge-tabs">
        <span>{connection.site}</span>
        <button className="link-btn" disabled={saving} onClick={() => void disconnect()}>{t("forge.disconnect")}</button>
      </div>
      {error && <div className="forge-err" role="alert">{error}</div>}
      <input className="exp-search" type="search" value={query} aria-label={t("jira.searchProjects")}
        placeholder={t("jira.searchProjects")} onChange={(event) => setQuery(event.target.value)} />
      <select aria-label={t("jira.project")} disabled={!matches.length} value={project}
        onChange={(event) => { setProject(event.target.value); setIssue(undefined); setPage(undefined); setError(""); }}>
        <option value="">{t(projects ? (matches.length ? "jira.project" : "jira.noProjects") : "common.loading")}</option>
        {matches.map(({ id, key, name }) => <option key={id} value={id}>{key} · {name}</option>)}
      </select>
      {!!project && !visible && !error && <p role="status">{t("common.loading")}</p>}
      {visible && (
        <ul className="forge-list">
          {visible.issues.map((row) => (
            <li className="forge-row" key={row.key}>
              <button className="link-btn" onClick={() => void openExternal(row.url)}>{row.key}</button>
              <span className="forge-title" title={row.summary}>{row.summary}</span>
              <span className="forge-meta">{row.status}</span>
              {selected && (
                <button className="link-btn" onClick={() => setIssue({ row, path: selected.path, mode: "branch" })}>
                  {t("forge.createIssueBranch")}
                </button>
              )}
              {selected && availableAgents.length > 0 && (
                <button className="link-btn" onClick={() => setIssue({ row, path: selected.path, mode: "agent" })}>
                  {t("agents.start")}
                </button>
              )}
            </li>
          ))}
          {!visible.issues.length && <li className="forge-empty">{t("forge.noIssues")}</li>}
        </ul>
      )}
      {visible?.nextPageToken && (
        <button className="link-btn" disabled={loadingMore} onClick={() => void loadMore()}>{t("jira.loadMore")}</button>
      )}
      {issue && selected && selected.path === issue.path && (
        <IssueAgentLauncher key={JSON.stringify([issue.path, issue.row.key, issue.mode])}
          issue={issue.row} initialBranch={issue.row.key} mode={issue.mode}
          onStart={() => {
            setIssue(undefined);
            if (issue.mode === "agent") onStart();
          }} />
      )}
    </div>
  );
}
