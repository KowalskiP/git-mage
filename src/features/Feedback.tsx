import { ask } from "@tauri-apps/plugin-dialog";
import { useT } from "../i18n/useT";
import { bitbucketSshMigration, failedBitbucketSshRemote } from "../lib/remotes";
import { useRepos } from "../store/repos";

/**
 * Top indeterminate progress bar shown while a git operation is in flight
 * (UX #4). Replaces relying solely on the small toolbar busy text.
 */
export function TopProgress() {
  const busy = useRepos((s) => s.busy);
  if (!busy) return null;
  return (
    <div className="progress" role="progressbar" aria-label={busy}>
      <div className="progress__fill" />
    </div>
  );
}

/**
 * Surfaces the current store error as a dismissable toast instead of a
 * truncated toolbar string (UX #4). The toast persists until the user dismisses
 * it or the next action clears the error — errors shouldn't vanish mid-read.
 */
export function Toaster() {
  const t = useT();
  const error = useRepos((s) => s.error);
  const selected = useRepos((s) => s.selected);
  const remotes = useRepos((s) => s.remotes);
  const remoteFailure = useRepos((s) => s.remoteFailure);
  const watchFailure = useRepos((s) => s.watchFailure);
  const retryWatch = useRepos((s) => s.retryWatch);
  const busy = useRepos((s) => s.busy);
  const setRemoteUrl = useRepos((s) => s.setRemoteUrl);
  const dismissError = useRepos((s) => s.dismissError);
  const info = useRepos((s) => s.info);
  const dismissInfo = useRepos((s) => s.dismissInfo);
  const failedRemote = remoteFailure && selected?.path === remoteFailure.path && error === remoteFailure.message
    ? failedBitbucketSshRemote(remotes, remoteFailure.message, remoteFailure.pushing)
    : null;
  const replacement = failedRemote && bitbucketSshMigration(failedRemote.url);

  async function migrateRemote() {
    if (!selected || !failedRemote || !replacement || busy) return;
    try {
      if (await ask(`${failedRemote.name}\n${failedRemote.url}\n→ ${replacement}`, {
        title: t("remote.migrateBitbucket"),
      })) {
        if (useRepos.getState().selected === selected) {
          await setRemoteUrl(failedRemote.name, replacement, failedRemote.url, failedRemote.push);
        }
      }
    } catch (failure) {
      useRepos.setState({ error: String(failure) });
    }
  }

  if (!error && !info) return null;
  return (
    <div className="toaster">
      {error && (
        <div className="toast toast--error">
          <span className="toast__msg" title={error}>
            {error.split("\n")[0]}
          </span>
          {replacement && (
            <button type="button" className="link-btn" disabled={!!busy} onClick={() => void migrateRemote()}>
              {t("remote.migrateBitbucket")}
            </button>
          )}
          {error === watchFailure && (
            <button type="button" className="link-btn" disabled={!!busy} onClick={() => void retryWatch()}>
              {t("watch.restart")}
            </button>
          )}
          <button className="toast__close" onClick={dismissError} title="Dismiss">
            ✕
          </button>
        </div>
      )}
      {info && (
        <div className="toast toast--info">
          <span className="toast__msg" title={info}>
            {info}
          </span>
          <button className="toast__close" onClick={dismissInfo} title="Dismiss">
            ✕
          </button>
        </div>
      )}
    </div>
  );
}
