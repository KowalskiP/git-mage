import { gitKrakenReviewUrl } from "./gitKrakenReview";
import { AzureDevOpsPanel } from "./AzureDevOpsPanel";
import { BitbucketMyPulls } from "./BitbucketMyPulls";
import { useEffect, useState } from "react";
import { useRepos } from "../../store/repos";
import { forgeGitLabOAuthConnect, openExternal } from "../../ipc/commands";
import { IssueAgentLauncher } from "./IssueAgentLauncher";
import type { ForgeIssue } from "../../types/git";
import { GitHubSshPanel } from "./GitHubSshPanel";
import { GitHubDeviceSignIn } from "./GitHubDeviceSignIn";
import { JiraPanel } from "./JiraPanel";
import { ReviewQueue } from "./ReviewQueue";
import { useT } from "../../i18n/useT";

const PROVIDER_NAME: Record<string, string> = {
  github: "GitHub",
  gitlab: "GitLab",
  bitbucket: "Bitbucket",
};

const TOKEN_HINT: Record<string, string> = {
  github: "Personal access token with the `repo` scope.",
  gitlab: "Personal access token with the `api` (or `read_api`) scope.",
  bitbucket: "Repository or workspace access token (used as a Bearer token).",
};

/**
 * Forge panel (SPEC §M6): connect a provider with a keychain-stored token and
 * browse open pull/merge requests and issues for the current repo.
 */
export function ForgePanel() {
  const t = useT();
  const show = useRepos((s) => s.showForge);
  const toggleForge = useRepos((s) => s.toggleForge);
  const forge = useRepos((s) => s.forge);
  const viewPullDiff = useRepos((s) => s.viewPullDiff);
  const pulls = useRepos((s) => s.pulls);
  const issues = useRepos((s) => s.issues);
  const forgeLists = useRepos((s) => s.forgeLists);
  const busy = useRepos((s) => s.busy);
  const error = useRepos((s) => s.error);
  const setForgeToken = useRepos((s) => s.setForgeToken);
  const clearForgeToken = useRepos((s) => s.clearForgeToken);
  const loadPulls = useRepos((s) => s.loadPulls);
  const loadIssues = useRepos((s) => s.loadIssues);

  const [tab, setTab] = useState<"pulls" | "issues">("pulls");
  const { loading, error: listError } = forgeLists[tab];
  const [token, setToken] = useState("");
  const [enterpriseHost, setEnterpriseHost] = useState("");
  const [replacingToken, setReplacingToken] = useState(false);
  const [oauthClientId, setOAuthClientId] = useState("");
  const [oauthPending, setOAuthPending] = useState(false);
  const [surface, setSurface] = useState<"git" | "jira" | "ssh" | "bitbucket" | "azure" | "review">("git");
  const [launch, setLaunch] = useState<{ path: string; issue: ForgeIssue; mode: "agent" | "branch" }>();
  const repoPath = useRepos((s) => s.selected?.path);
  const hasAgents = useRepos((s) => s.agents.some((agent) => agent.available));

  useEffect(() => {
    setToken("");
    setEnterpriseHost(forge?.host ?? "");
    setReplacingToken(false);
  }, [repoPath, forge?.host]);

  if (!show) return null;

  const provider = forge?.provider ?? "";
  const enterprise = !!forge?.host && (!provider || provider === "github" && forge.host !== "github.com");
  const name = enterprise ? "GitHub Enterprise" : PROVIDER_NAME[provider] ?? "";
  const canManageKeys = provider === "github" && !enterprise && forge?.hasToken;
  const activeSurface = surface === "ssh" && !canManageKeys ? "git" : surface;

  const refresh = () => (tab === "pulls" ? loadPulls() : loadIssues());

  async function saveToken() {
    const replacement = token.trim();
    const host = enterpriseHost.trim();
    if (!replacement || busy || oauthPending || (enterprise && !host)) return;
    setToken("");
    if (await setForgeToken(replacement, enterprise ? host : undefined)) setReplacingToken(false);
  }

  async function connectGitLab() {
    if (!repoPath || !oauthClientId.trim() || oauthPending) return;
    setOAuthPending(true);
    useRepos.setState({ error: null });
    try {
      await forgeGitLabOAuthConnect(repoPath, oauthClientId.trim());
      const state = useRepos.getState();
      if (state.selected?.path === repoPath) {
        setReplacingToken(false);
        await state.loadForge();
        await Promise.all([state.loadPulls(), state.loadIssues()]);
      }
    } catch (failure) {
      if (useRepos.getState().selected?.path === repoPath) {
        useRepos.setState({ error: String(failure) });
      }
    } finally {
      setOAuthPending(false);
    }
  }

  const body = () => {
    if (!provider && !enterprise) {
      return (
        <div className="forge-empty">
          {t("forge.noRemote")}
          {forge?.host ? ` (remote host: ${forge.host})` : ""}
          <div className="forge-hint">{t("forge.detects")}</div>
        </div>
      );
    }
    if (!forge?.hasToken || replacingToken) {
      return (
        <div className="forge-connect">
          {enterprise ? (
            <label>
              {t("forge.enterpriseHost")}
              <input className="new-branch__input" value={enterpriseHost}
                autoComplete="off" autoCorrect="off" spellCheck={false}
                onChange={(event) => setEnterpriseHost(event.target.value)} />
            </label>
          ) : <div className="forge-hint">{TOKEN_HINT[provider]}</div>}
          <input
            className="new-branch__input"
            type="password"
            placeholder={`${name} access token`}
            value={token}
            autoComplete="off"
            autoCorrect="off"
            spellCheck={false}
            onChange={(e) => setToken(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void saveToken();
            }}
          />
          <button
            className="tbtn tbtn--primary"
            disabled={!token.trim() || !!busy || oauthPending || (enterprise && !enterpriseHost.trim())}
            onClick={() => void saveToken()}
          >
            {t(replacingToken ? "forge.replaceToken" : "exp.connect")}
          </button>
          {replacingToken && <button className="tbtn" disabled={!!busy}
            onClick={() => { setToken(""); setReplacingToken(false); }}>{t("common.cancel")}</button>}
          <div className="forge-hint forge-hint--dim">{t("forge.tokenStored")}</div>
          {provider === "github" && !enterprise && repoPath && (
            <GitHubDeviceSignIn key={repoPath} path={repoPath} disabled={!!busy}
              onConnected={() => setReplacingToken(false)} />
          )}
          {provider === "gitlab" && forge?.host === "gitlab.com" && (
            <div className="forge-connect">
              <label>
                GitLab OAuth application ID
                <input className="new-branch__input" value={oauthClientId}
                  disabled={oauthPending} onChange={(event) => setOAuthClientId(event.target.value)} />
              </label>
              <div className="forge-hint">
                Use a public OAuth application with the <code>api</code> scope and callback
                <code> http://127.0.0.1:43879/oauth/callback</code>.
              </div>
              <button className="tbtn tbtn--primary" disabled={!oauthClientId.trim() || oauthPending || !!busy}
                onClick={() => void connectGitLab()}>
                {oauthPending ? "Waiting for GitLab…" : "Sign in with GitLab"}
              </button>
            </div>
          )}
        </div>
      );
    }

    const rows =
      tab === "pulls"
        ? pulls.map((p) => {
            const reviewUrl = gitKrakenReviewUrl(p.url);
            return (
              <li key={p.number} className="forge-row" onClick={() => openExternal(p.url)}>
                <span className={"forge-state forge-state--" + (p.draft ? "draft" : p.state)}>
                  {p.draft ? "draft" : p.state}
                </span>
                <span className="forge-num">#{p.number}</span>
                <span className="forge-title" title={p.title}>
                  {p.title}
                </span>
                <span className="forge-meta">
                  {p.author} · {p.source} → {p.target}
                </span>
                {forge?.provider === "github" && (
                  <button className="link-btn" onClick={(event) => {
                    event.stopPropagation();
                    viewPullDiff(p);
                  }}>{t("pr.viewDiff")}</button>
                )}
                {reviewUrl && <button className="link-btn" onClick={(event) => {
                  event.stopPropagation();
                  void openExternal(reviewUrl);
                }}>{t("pr.reviewOnGitKraken")}</button>}
              </li>
            );
          })
        : issues.map((it) => (
            <li key={it.number} className="forge-row" onClick={() => openExternal(it.url)}>
              <span className={"forge-state forge-state--" + it.state}>{it.state}</span>
              <span className="forge-num">#{it.number}</span>
              <span className="forge-title" title={it.title}>
                {it.title}
              </span>
              <span className="forge-meta">
                {it.author}
                {it.comments > 0 ? ` · 💬 ${it.comments}` : ""}
              </span>
              {repoPath && (
                <button className="link-btn" onClick={(event) => {
                  event.stopPropagation();
                  setLaunch({ path: repoPath, issue: it, mode: "branch" });
                }}>{t("forge.createIssueBranch")}</button>
              )}
              {repoPath && hasAgents && (
                <button className="link-btn" onClick={(event) => {
                  event.stopPropagation();
                  setLaunch({ path: repoPath, issue: it, mode: "agent" });
                }}>{t("agents.start")}</button>
              )}
            </li>
          ));

    const empty = tab === "pulls" ? pulls.length === 0 : issues.length === 0;

    return (
      <>
        <div className="forge-tabs">
          <button
            className={"seg__btn" + (tab === "pulls" ? " seg__btn--on" : "")}
            onClick={() => setTab("pulls")}
          >
            Pull requests {pulls.length > 0 ? pulls.length : ""}
          </button>
          <button
            className={"seg__btn" + (tab === "issues" ? " seg__btn--on" : "")}
            onClick={() => setTab("issues")}
          >
            Issues {issues.length > 0 ? issues.length : ""}
          </button>
          <div className="forge-tabs__spacer" />
          <button className="link-btn" onClick={refresh} disabled={loading}>
            {loading ? t("common.loading") : t("common.refresh")}
          </button>
          <button className="link-btn" disabled={!!busy} onClick={() => setReplacingToken(true)}>
            {t("forge.replaceToken")}
          </button>
          <button className="link-btn link-btn--danger" onClick={() => clearForgeToken()}>
            {t("forge.disconnect")}
          </button>
        </div>
        <ul className="forge-list">
          {listError && <li className="forge-err" role="alert">{listError}</li>}
          {loading && empty && <li className="forge-empty">{t("common.loading")}</li>}
          {!loading && empty && !listError && (
            <li className="forge-empty">
              {tab === "pulls" ? t("exp.noPulls") : t("forge.noIssues")}
            </li>
          )}
          {rows}
        </ul>
        {tab === "issues" && launch && launch.path === repoPath && (
          <IssueAgentLauncher key={JSON.stringify([repoPath, launch.issue.number, launch.mode])} mode={launch.mode}
            issue={{ key: `#${launch.issue.number}`, summary: launch.issue.title,
              description: launch.issue.description, url: launch.issue.url }}
            initialBranch={`issue-${launch.issue.number}`} onStart={() => {
              setLaunch(undefined);
              if (launch.mode === "agent") toggleForge(false);
            }} />
        )}
      </>
    );
  };

  return (
    <div className="palette-backdrop" onClick={() => toggleForge(false)}>
      <div
        className="forge"
        role="dialog"
        aria-modal="true"
        aria-label="Pull requests & issues"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="forge-head">
          <span className="forge-title-bar">
            {name || "Forge"}
            {forge?.owner && (
              <span className="forge-repo">
                {" "}
                · {forge.owner}/{forge.repo}
              </span>
            )}
          </span>
          <button className="diff-close" onClick={() => toggleForge(false)} title="Close">
            ✕
          </button>
        </div>
        {error && activeSurface !== "bitbucket" && activeSurface !== "azure" && activeSurface !== "review" && (
          <div className="forge-err">{error.split("\n")[0]}</div>
        )}
        <div className="forge-tabs">
          <button className="seg__btn" aria-pressed={activeSurface === "git"} onClick={() => setSurface("git")}>Git</button>
          <button className="seg__btn" aria-pressed={activeSurface === "review"}
            onClick={() => setSurface("review")}>{t("review.title")}</button>
          <button className="seg__btn" aria-pressed={activeSurface === "jira"} onClick={() => setSurface("jira")}>Jira</button>
          <button className="seg__btn" aria-pressed={activeSurface === "bitbucket"} onClick={() => setSurface("bitbucket")}>
            Bitbucket
          </button>
          <button className="seg__btn" aria-pressed={activeSurface === "azure"} onClick={() => setSurface("azure")}>
            Azure DevOps
          </button>
          {canManageKeys && (
            <button className="seg__btn" aria-pressed={activeSurface === "ssh"}
              onClick={() => setSurface("ssh")}>{t("ssh.keys")}</button>
          )}
        </div>
        <div className="forge-body">
          {activeSurface === "review" ? <ReviewQueue onOpen={() => toggleForge(false)} />
            : activeSurface === "jira" ? <JiraPanel onStart={() => toggleForge(false)} />
            : activeSurface === "ssh" ? <GitHubSshPanel />
            : activeSurface === "bitbucket" ? <BitbucketMyPulls />
            : activeSurface === "azure" ? <AzureDevOpsPanel /> : body()}
        </div>
      </div>
    </div>
  );
}
