import { useState } from "react";
import { useT } from "../../i18n/useT";
import { forgeMergePull, forgePullMergeOptions, type PullMergeMethod, type PullMergeOptions } from "../../ipc/commands";
import { useRepos } from "../../store/repos";
import type { ForgePull } from "../../types/git";

export function PullMergePanel({ path, pull }: { path: string; pull: ForgePull }) {
  const t = useT();
  const busy = useRepos((s) => s.busy);
  const [options, setOptions] = useState<PullMergeOptions>();
  const [method, setMethod] = useState<PullMergeMethod>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");

  async function review() {
    setLoading(true);
    setError("");
    try {
      const current = await forgePullMergeOptions(path, pull.number);
      const reviewedHost = new URL(pull.url).host;
      if (current.target.host !== reviewedHost
        || current.target.repository.toLowerCase() !== pull.baseRepository?.toLowerCase()
        || current.target.sha !== pull.headSha || current.target.base !== pull.target || current.target.baseSha !== pull.baseSha
      ) {
        setError(t("pr.mergeChanged"));
        return;
      }
      setOptions(current);
      setMethod(current.methods[0]);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setLoading(false);
    }
  }

  async function merge() {
    const state = useRepos.getState();
    if (!options || !method || state.busy || state.selected?.path !== path) return;
    if (state.pullDiff?.path !== path || state.pullDiff.number !== pull.number) return;
    const request = state.pullDiff;
    useRepos.setState({ busy: t("pr.mergePull") });
    setError("");
    try {
      await forgeMergePull(path, pull.number, options.target, method);
      const current = useRepos.getState();
      if (current.pullDiff === request) current.viewPullDiff(null);
      if (current.selected?.path === path) await current.loadPulls();
    } catch (failure) {
      setError(String(failure));
      setOptions(undefined);
    } finally {
      useRepos.setState({ busy: null });
    }
  }

  return (
    <div>
      {error && <div role="alert">{error}</div>}
      {options ? (
        <form className="forge-connect" onSubmit={(event) => { event.preventDefault(); void merge(); }}>
          <div>{options.target.host}/{options.target.repository} · {options.target.base}
            {" "}<code>{options.target.baseSha.slice(0, 12)}</code> ← <code>{options.target.sha.slice(0, 12)}</code></div>
          <select aria-label={t("pr.mergePull")} value={method} disabled={!!busy}
            onChange={(event) => setMethod(options.methods.find((item) => item === event.target.value))}>
            {options.methods.map((item) => <option key={item} value={item}>{t(`pr.${item}`)}</option>)}
          </select>
          <button className="btn" disabled={!method || !!busy}>{t("pr.confirmMerge")}</button>
          <button type="button" className="link-btn" disabled={!!busy}
            onClick={() => setOptions(undefined)}>{t("common.cancel")}</button>
        </form>
      ) : (
        <button className="btn" disabled={loading || !!busy} onClick={() => void review()}>
          {t(loading ? "common.loading" : "pr.mergePull")}
        </button>
      )}
    </div>
  );
}
