import { useEffect, useRef, useState } from "react";
import { useT } from "../../i18n/useT";
import { forgeDetect, forgeIssues, forgePulls, openExternal } from "../../ipc/commands";
import { useRepos } from "../../store/repos";
import type { ForgeInfo, ForgeIssue, ForgePull, RepoMeta } from "../../types/git";
import { IssueAgentLauncher } from "./IssueAgentLauncher";

type ReviewMode = "pulls" | "issues";
type Result = {
  repo: RepoMeta;
  forge?: ForgeInfo;
  pulls?: ForgePull[];
  issues?: ForgeIssue[];
  error?: string;
};

async function loadRepository(repo: RepoMeta, mode: ReviewMode): Promise<Result | null> {
  try {
    const forge = await forgeDetect(repo.path);
    if (!forge.hasToken) return null;
    return mode === "pulls"
      ? { repo, forge, pulls: await forgePulls(repo.path) }
      : { repo, forge, issues: await forgeIssues(repo.path) };
  } catch (error) {
    return { repo, error: String(error) };
  }
}

export function ReviewQueue({ onOpen }: { onOpen: () => void }) {
  const t = useT();
  const repos = useRepos((s) => s.repos);
  const busy = useRepos((s) => s.busy);
  const selectedPath = useRepos((s) => s.selected?.path);
  const hasAgents = useRepos((s) => s.agents.some((agent) => agent.available));
  const [mode, setMode] = useState<ReviewMode>("pulls");
  const [revision, setRevision] = useState(0);
  const [results, setResults] = useState<Result[]>([]);
  const [loading, setLoading] = useState(true);
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState("");
  const [launch, setLaunch] = useState<{ path: string; issue: ForgeIssue; mode: "agent" | "branch" }>();
  const action = useRef(0);

  useEffect(() => () => { action.current += 1; }, []);

  useEffect(() => {
    let active = true;
    setResults([]);
    setLoading(true);
    void (async () => {
      for (let offset = 0; active && offset < repos.length; offset += 4) {
        const batch = await Promise.all(repos.slice(offset, offset + 4)
          .map((repo) => loadRepository(repo, mode)));
        if (active) setResults((previous) => [...previous, ...batch.filter((item) => item !== null)]);
      }
      if (active) setLoading(false);
    })();
    return () => { active = false; };
  }, [repos, mode, revision]);

  async function openRepository(result: Result, next: (state: ReturnType<typeof useRepos.getState>) => void) {
    if (opening || busy || !result.forge) return;
    const request = ++action.current;
    setOpening(true);
    setError("");
    try {
      await useRepos.getState().openRepo(result.repo.path);
      if (action.current !== request || useRepos.getState().selected?.path !== result.repo.path) return;
      const current = await forgeDetect(result.repo.path);
      const state = useRepos.getState();
      if (action.current !== request || state.selected?.path !== result.repo.path) return;
      const { provider, host, owner, repo } = result.forge;
      if (current.provider !== provider || current.host !== host || current.owner !== owner || current.repo !== repo
        || current.remoteName !== result.forge.remoteName || !current.hasToken) {
        setError(t("review.repositoryChanged"));
        return;
      }
      useRepos.setState({ forge: current });
      next(useRepos.getState());
    } catch (failure) {
      if (action.current === request) setError(String(failure));
    } finally {
      if (action.current === request) setOpening(false);
    }
  }

  function changeMode(value: ReviewMode) {
    setLaunch(undefined);
    setMode(value);
  }

  return (
    <>
      <div className="forge-tabs">
        <button className="seg__btn" aria-pressed={mode === "pulls"} disabled={opening}
          onClick={() => changeMode("pulls")}>{t("review.pulls")}</button>
        <button className="seg__btn" aria-pressed={mode === "issues"} disabled={opening}
          onClick={() => changeMode("issues")}>{t("forge.issues")}</button>
        <div className="forge-tabs__spacer" />
        <button className="link-btn" disabled={loading || opening}
          onClick={() => setRevision((value) => value + 1)}>{t("common.refresh")}</button>
      </div>
      {error && <div role="alert" className="forge-err">{error}</div>}
      {launch && launch.path === selectedPath && (
        <IssueAgentLauncher key={`${launch.path}:${launch.issue.number}:${launch.mode}`} mode={launch.mode}
          issue={{ key: `#${launch.issue.number}`, summary: launch.issue.title,
            description: launch.issue.description, url: launch.issue.url }}
          initialBranch={`issue-${launch.issue.number}`}
          onStart={launch.mode === "agent" ? onOpen : () => setLaunch(undefined)}
          onCancel={() => setLaunch(undefined)} />
      )}
      <ul className="forge-list">
        {results.map((result) => {
          const { repo, forge, pulls, issues, error } = result;
          if (!error && !pulls?.length && !issues?.length) return null;
          return (
            <li key={repo.path}>
              <div className="forge-empty" title={repo.path}><strong>{forge ? `${forge.owner}/${forge.repo}` : repo.name}</strong></div>
              {error && <div className="forge-err" role="alert">{error}</div>}
              {pulls?.map((pull) => (
                <div className="forge-row" key={pull.number}>
                  <button className="link-btn forge-title" title={pull.title}
                    onClick={() => void openExternal(pull.url)}>#{pull.number} {pull.title}</button>
                  {forge?.provider === "github" && (
                    <button className="link-btn" disabled={opening || !!busy}
                      onClick={() => void openRepository(result, (state) => {
                        state.viewPullDiff(pull);
                        onOpen();
                      })}>{t("pr.viewDiff")}</button>
                  )}
                </div>
              ))}
              {issues?.map((issue) => (
                <div className="forge-row" key={issue.number}>
                  <button className="link-btn forge-title" title={issue.title}
                    onClick={() => void openExternal(issue.url)}>#{issue.number} {issue.title}</button>
                  <button className="link-btn" disabled={opening || !!busy}
                    onClick={() => void openRepository(result, () => setLaunch({ path: repo.path, issue, mode: "branch" }))}>
                    {t("forge.createIssueBranch")}
                  </button>
                  {hasAgents && <button className="link-btn" disabled={opening || !!busy}
                    onClick={() => void openRepository(result, () => setLaunch({ path: repo.path, issue, mode: "agent" }))}>
                    {t("agents.start")}
                  </button>}
                </div>
              ))}
            </li>
          );
        })}
        {loading && <li className="forge-empty" role="status">{t("common.loading")}</li>}
        {!loading && !results.some(({ pulls, issues, error }) => pulls?.length || issues?.length || error)
          && <li className="forge-empty">{t("review.empty")}</li>}
      </ul>
    </>
  );
}
