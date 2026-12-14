import { useEffect, useId, useMemo, useState } from "react";
import { useRepos } from "../../store/repos";
import { DraftText, AiDraftPanel } from "../AiDraftPanel";
import { aiPullDraft } from "../../ipc/commands";
import { splitRemoteBranch } from "../../lib/remotes";
import { pullAncestors } from "./pullStack";
import { useT } from "../../i18n/useT";

const inputProps = {
  autoComplete: "off",
  autoCorrect: "off",
  autoCapitalize: "off",
  spellCheck: false,
} as const;

/** Create a pull/merge request from the current branch. */
export function NewPrModal() {
  const prOpen = useRepos((s) => s.prOpen);
  const defaultTarget = useRepos((s) => s.prTarget);
  const repoPath = useRepos((s) => s.selected?.path);
  return prOpen && repoPath ? <NewPrForm key={repoPath} repoPath={repoPath} defaultTarget={defaultTarget} /> : null;
}

function NewPrForm({ repoPath, defaultTarget }: { repoPath: string; defaultTarget: string | null }) {
  const t = useT();
  const setPrOpen = useRepos((s) => s.setPrOpen);
  const createPull = useRepos((s) => s.createPull);
  const busy = useRepos((s) => s.busy);
  const forge = useRepos((s) => s.forge);
  const pulls = useRepos((s) => s.pulls);
  const loadPulls = useRepos((s) => s.loadPulls);
  const branchTree = useRepos((s) => s.branchTree);
  const remotes = useRepos((s) => s.remotes);
  const currentBranch = useRepos((s) => s.status?.branch ?? "");

  const [repository, setRepository] = useState(() => forge?.provider
    ? { provider: forge.provider, host: forge.host, owner: forge.owner, repo: forge.repo }
    : undefined);
  const [title, setTitle] = useState(currentBranch);
  const [source, setSource] = useState(currentBranch);
  const [target, setTarget] = useState(defaultTarget ?? "main");
  const [body, setBody] = useState("");
  const inputId = useId();

  const { local, targets } = useMemo(() => {
    const local = branchTree.local.map((branch) => branch.name);
    const remoteNames = remotes.map((remote) => remote.name);
    const upstream = branchTree.remote.flatMap((ref) => {
      const remote = splitRemoteBranch(ref, remoteNames);
      return remote?.branch && remote.branch !== "HEAD" ? [remote.branch] : [];
    });
    return { local, targets: [...new Set([...local, ...upstream])] };
  }, [branchTree, remotes]);

  useEffect(() => {
    if (!currentBranch) return;
    setSource((value) => value || currentBranch);
    setTitle((value) => value || currentBranch);
  }, [currentBranch]);

  useEffect(() => {
    if (!repository && forge?.provider) {
      setRepository({ provider: forge.provider, host: forge.host, owner: forge.owner, repo: forge.repo });
    }
  }, [repository, forge]);

  const github = forge?.provider === "github" && forge.hasToken;
  useEffect(() => {
    if (github && repoPath) void loadPulls();
  }, [github, repoPath, loadPulls]);

  const ancestors = github
    ? pullAncestors(pulls, `${forge.owner}/${forge.repo}`, source.trim(), target.trim())
    : [];

  const canCreate = !!repository && !!title.trim() && !!source.trim() && !!target.trim() && source.trim() !== target.trim() && !busy;
  const submit = () => canCreate && createPull(title.trim(), body, source.trim(), target.trim(), repository);

  return (
    <div className="modal-backdrop" onClick={() => setPrOpen(false)}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h3>{t("pr.title")}</h3>
        {repository && <p><code>{repository.host}/{repository.owner}/{repository.repo}</code></p>}
        <input
          className="modal-input"
          autoFocus
          placeholder={t("pr.titlePh")}
          value={title}
          {...inputProps}
          onChange={(e) => setTitle(e.target.value)}
        />
        <div className="pr-branches">
          <input
            className="modal-input"
            placeholder={t("pr.source")}
            aria-label={t("pr.source")}
            title={source}
            list={`${inputId}-sources`}
            value={source}
            {...inputProps}
            onChange={(e) => setSource(e.target.value)}
          />
          <datalist id={`${inputId}-sources`}>
            {local.map((branch) => <option value={branch} key={branch} />)}
          </datalist>
          <span className="pr-arrow">→</span>
          <input
            className="modal-input"
            placeholder={t("pr.target")}
            aria-label={t("pr.target")}
            title={target}
            list={`${inputId}-targets`}
            value={target}
            {...inputProps}
            onChange={(e) => setTarget(e.target.value)}
          />
          <datalist id={`${inputId}-targets`}>
            {targets.map((branch) => <option value={branch} key={branch} />)}
          </datalist>
        </div>
        {ancestors.length > 0 && (
          <section aria-label={t("pr.stack")}>
            <strong>{t("pr.stack")}</strong>
            <ol>
              {ancestors.map((pull) => (
                <li key={pull.number}>#{pull.number} {pull.title}</li>
              ))}
            </ol>
          </section>
        )}
        <textarea
          className="commit-msg pr-body"
          placeholder={t("pr.desc")}
          rows={4}
          value={body}
          onChange={(e) => setBody(e.target.value)}
        />
        {repoPath && source.trim() && target.trim() && (
          <AiDraftPanel key={JSON.stringify([repoPath, source.trim(), target.trim()])}
            createDraft={(model) => aiPullDraft(repoPath, source.trim(), target.trim(), model)}
            renderDraft={(draft) => <DraftText {...draft} />}
            onApply={(draft) => { setTitle(draft.title); setBody(draft.body); }} />
        )}
        <div className="modal-actions">
          <button className="tbtn" onClick={() => setPrOpen(false)}>
            {t("common.cancel")}
          </button>
          <button className="tbtn tbtn--primary" disabled={!canCreate} onClick={submit}>
            {busy ? t("common.loading") : t("common.create")}
          </button>
        </div>
      </div>
    </div>
  );
}
