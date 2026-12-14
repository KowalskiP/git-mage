import { useEffect, useState } from "react";
import { useRepos } from "../../store/repos";
import { forgePullDiff, openExternal, pushStack, stackReceipt, undoStackRebase, type StackReceipt } from "../../ipc/commands";
import { gitKrakenReviewUrl } from "./gitKrakenReview";
import { PullMergePanel } from "./PullMergePanel";
import { PullFieldsPanel } from "./PullFieldsPanel";
import { rebasePlan } from "./pullStack";
import { useDiffSearch } from "../useDiffSearch";
import { useT } from "../../i18n/useT";
import { githubRemoteOrigin, githubRemoteRepository } from "../../lib/remotes";
import type { ForgePull } from "../../types/git";

export function PullDiffModal() {
  const request = useRepos((s) => s.pullDiff);
  const close = useRepos((s) => s.viewPullDiff);
  const path = useRepos((s) => s.selected?.path);
  const [result, setResult] = useState<{ request: typeof request; text?: string; pull?: ForgePull; error?: string }>();
  const forge = useRepos((s) => s.forge);
  const pulls = useRepos((s) => s.pulls);
  const remotes = useRepos((s) => s.remotes);
  const busy = useRepos((s) => s.busy);
  const [notice, setNotice] = useState<{ request: typeof request; text: string; error: boolean; retryRemote?: string }>();
  const [receipt, setReceipt] = useState<{ request: typeof request; data: StackReceipt | null }>();
  const [confirmPush, setConfirmPush] = useState<typeof request>();
  const [showFields, setShowFields] = useState<typeof request>();
  const [checkoutForm, setCheckoutForm] = useState<{ request: typeof request; branch: string }>();
  const t = useT();
  const search = useDiffSearch<HTMLPreElement>(result);

  useEffect(() => {
    if (!request || path !== request.path) return;
    let cancelled = false;
    void forgePullDiff(request.path, request.number).then(
      (data) => {
        if (cancelled || useRepos.getState().pullDiff !== request) return;
        setResult({ request, ...data });
        if (data.pull?.baseSha && data.pull.headSha) {
          useRepos.setState({ pullGraphSelection: { base: data.pull.baseSha, head: data.pull.headSha } });
        }
      },
      (error: unknown) => { if (!cancelled) setResult({ request, error: String(error) }); },
    );
    void stackReceipt(request.path, request.number).then(
      (data) => { if (!cancelled) setReceipt({ request, data }); },
      (error: unknown) => { if (!cancelled) setNotice({ request, text: String(error), error: true }); },
    );
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") close(null);
    };
    window.addEventListener("keydown", onKey);
    return () => {
      cancelled = true;
      window.removeEventListener("keydown", onKey);
    };
  }, [request, path, close]);

  if (!request || path !== request.path) return null;
  const current = result?.request === request ? result : null;

  const pull = current?.pull;
  const githubHost = forge?.provider === "github" ? forge.host : undefined;
  const githubOrigin = githubHost ? githubRemoteOrigin(githubHost) : null;
  const configured = new Set(githubHost ? remotes.map(({ url }) => githubRemoteRepository(url, githubHost)) : []);
  const missingRepos = githubOrigin
    ? [...new Set([pull?.baseRepository, pull?.headRepository].flatMap((repo) =>
        repo && /^[a-z\d][a-z\d-]*\/(?!\.{1,2}$)[\w.-]+$/i.test(repo) ? [repo.toLowerCase()] : [],
      ))].filter((repo) => !configured.has(repo))
    : [];

  async function addPullRemote(repo: string) {
    const state = useRepos.getState();
    if (!request || !githubOrigin || state.pullDiff !== request || state.busy || state.forge?.host !== githubHost) return;
    const stem = repo.replace("/", "-");
    let name = stem;
    for (let suffix = 2; state.remotes.some((remote) => remote.name === name); suffix++) {
      name = `${stem}-${suffix}`;
    }
    await state.addRemote(name, new URL(`${repo}.git`, githubOrigin).href);
    const updated = useRepos.getState();
    if (updated.pullDiff !== request) return;
    if (updated.error) setNotice({ request, text: updated.error, error: true });
    else await fetchPullRemote(name);
  }

  async function fetchPullRemote(name: string) {
    const state = useRepos.getState();
    if (!request || state.pullDiff !== request || state.busy) return;
    setNotice(undefined);
    await state.fetch(name);
    const fetched = useRepos.getState();
    if (fetched.pullDiff !== request) return;
    if (fetched.error) {
      setNotice({ request, text: fetched.error, error: true, retryRemote: name });
    } else if (fetched.pullGraphSelection) {
      useRepos.setState({ pullGraphSelection: { ...fetched.pullGraphSelection } });
    }
  }
  const reviewUrl = pull ? gitKrakenReviewUrl(pull.url) : null;
  const cachedPull = pulls.find(({ number }) => number === request.number);
  const plan = pull && cachedPull && forge?.provider === "github"
    && pull.headSha === cachedPull.headSha && pull.target === cachedPull.target && pull.source === cachedPull.source
    && pull.baseRepository === cachedPull.baseRepository && pull.headRepository === cachedPull.headRepository
    ? rebasePlan(pulls, `${forge.owner}/${forge.repo}`, cachedPull)
    : null;

  const checkout = checkoutForm?.request === request ? checkoutForm : undefined;
  const reviewedHead = pull?.headSha;
  const repository = forge?.provider === "github" && pull?.baseRepository
    && pull.baseRepository.toLowerCase() === `${forge.owner}/${forge.repo}`.toLowerCase()
    ? pull.baseRepository : null;

  async function checkoutPull() {
    if (!request || !reviewedHead || !repository || !checkout?.branch.trim()) return;
    const succeeded = await useRepos.getState().checkoutPull(
      request.path, repository, request.number, reviewedHead, checkout.branch.trim(),
    );
    const state = useRepos.getState();
    if (state.pullDiff !== request) return;
    if (succeeded) close(null);
    else if (state.error) setNotice({ request, text: state.error, error: true });
  }

  const currentReceipt = receipt?.request === request ? receipt.data : null;
  const updates = currentReceipt?.updates;
  const retryRemote = notice?.request === request ? notice.retryRemote : undefined;

  async function rebase() {
    if (!request || !plan || useRepos.getState().busy) return;
    const finished = await useRepos.getState().rebasePullStack(request.path, request.number);
    const state = useRepos.getState();
    if (state.pullDiff !== request) return;
    if (finished === false) {
      close(null);
    } else if (finished) {
      try {
        setReceipt({ request, data: await stackReceipt(request.path, request.number) });
        setNotice({ request, text: t("pr.stackRebased"), error: false });
      } catch (error) {
        setNotice({ request, text: String(error), error: true });
      }
    } else if (state.error) {
      setNotice({ request, text: state.error, error: true });
    }
  }

  async function undoStack() {
    if (!request || !updates || useRepos.getState().busy) return;
    useRepos.setState({ busy: t("pr.undoStack") });
    try {
      await undoStackRebase(request.path, request.number);
      setReceipt({ request, data: null });
      setNotice({ request, text: t("pr.stackUndone"), error: false });
    } catch (error) {
      setNotice({ request, text: String(error), error: true });
    } finally {
      const state = useRepos.getState();
      if (state.selected?.path === request.path) {
        await Promise.all([state.refreshStatus(), state.loadBranches(), state.loadGraph()]);
      }
      useRepos.setState({ busy: null });
    }
  }

  async function publishStack() {
    if (!request || !updates || confirmPush !== request || useRepos.getState().busy) return;
    setConfirmPush(undefined);
    useRepos.setState({ busy: t("pr.pushStack") });
    try {
      await pushStack(request.path, request.number);
      setReceipt({ request, data: await stackReceipt(request.path, request.number) });
      setNotice({ request, text: t("pr.stackPublished"), error: false });
      if (useRepos.getState().selected?.path === request.path) {
        await useRepos.getState().loadPulls();
      }
    } catch (error) {
      setNotice({ request, text: String(error), error: true });
    } finally {
      useRepos.setState({ busy: null });
    }
  }

  return (
    <div className="modal-backdrop" onClick={() => close(null)}>
      <section className="modal pull-diff-modal" role="dialog" aria-modal="true"
        aria-labelledby="pull-diff-title" onKeyDown={search.onKeyDown} onClick={(event) => event.stopPropagation()}>
        <h3 id="pull-diff-title">#{request.number} {request.title}</h3>
        <button className="link-btn" aria-expanded={showFields === request}
          onClick={() => setShowFields(showFields === request ? undefined : request)}>{t("pr.fields")}</button>
        {showFields === request && <PullFieldsPanel path={request.path} number={request.number} />}
        {missingRepos.map((repo) => (
          <div key={repo}>
            <span>{t("pr.missingRemote", { repo })} </span>
            <button type="button" className="link-btn" disabled={!!busy}
              onClick={() => void addPullRemote(repo)}>{t("pr.addRemote")}</button>
          </div>
        ))}
        {reviewUrl && <button type="button" className="link-btn" onClick={() => {
          void openExternal(reviewUrl).catch((failure) => setNotice({ request, text: String(failure), error: true }));
        }}>{t("pr.reviewOnGitKraken")}</button>}
        {search.searchBar}
        {current?.error ? <div role="alert">{current.error}</div> : (
          <pre ref={search.viewport} aria-busy={!current} tabIndex={0}>
            {current?.text ? <span data-diff-text>{current.text}</span> : current ? t("pr.emptyDiff") : t("common.loading")}
          </pre>
        )}
        {forge?.provider === "github" && pull?.state === "open" && !pull.draft && (
          <PullMergePanel key={`${request.path}:${request.number}:${pull.headSha}:${pull.target}:${pull.baseSha}`}
            path={request.path} pull={pull} />
        )}
        {checkout && (
          <form className="forge-connect" onSubmit={(event) => { event.preventDefault(); void checkoutPull(); }}>
            <input className="new-branch__input" value={checkout.branch}
              aria-label={t("agents.branchPh")} disabled={!!busy}
              onChange={(event) => setCheckoutForm({ request, branch: event.target.value })} />
            <button className="btn" disabled={!!busy || !checkout.branch.trim()}>{t("pr.checkout")}</button>
            <button type="button" className="link-btn" disabled={!!busy}
              onClick={() => setCheckoutForm(undefined)}>{t("common.cancel")}</button>
          </form>
        )}
        {notice?.request === request && (
          <div>
            <div role={notice.error ? "alert" : "status"}>{notice.text}</div>
            {retryRemote && <button type="button" className="link-btn" disabled={!!busy}
              onClick={() => void fetchPullRemote(retryRemote)}>{t("pr.retryFetch")}</button>}
          </div>
        )}
        {confirmPush === request && updates && (
          <div role="group" aria-label={t("pr.confirmStackPush")}>
            <p>{t("pr.confirmStackPush")}</p>
            <ul>
              {updates.filter(({ before, after }) => before !== after).map(({ branch }) => (
                <li key={branch}>{branch}</li>
              ))}
            </ul>
            <button className="btn" disabled={!!busy}
              onClick={() => void publishStack()}>{t("pr.pushStack")}</button>
            <button className="btn" onClick={() => setConfirmPush(undefined)}>{t("common.cancel")}</button>
          </div>
        )}
        <div className="modal-actions">
          {repository && reviewedHead && !checkout && (
            <button className="btn" disabled={!!busy}
              onClick={() => setCheckoutForm({ request, branch: `pr-${request.number}` })}>{t("pr.checkout")}</button>
          )}
          {plan && (
            <button className="btn" disabled={!!busy}
              title={plan.branches.map((branch, index) => `${plan.parents[index]} → ${branch}`).join("\n")}
              onClick={() => void rebase()}>{t("pr.rebaseStack")}</button>
          )}
          {updates && (
            <button className="btn" disabled={!!busy}
              onClick={() => void undoStack()}>{t("pr.undoStack")}</button>
          )}
          {updates && !currentReceipt?.published && confirmPush !== request && (
            <button className="btn" disabled={!!busy}
              onClick={() => setConfirmPush(request)}>{t("pr.reviewStackPush")}</button>
          )}
          <button autoFocus className="btn" onClick={() => close(null)}>{t("common.cancel")}</button>
        </div>
      </section>
    </div>
  );
}
