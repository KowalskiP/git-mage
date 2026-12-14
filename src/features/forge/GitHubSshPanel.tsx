import { useState } from "react";
import { useT } from "../../i18n/useT";
import { githubGenerateSshKey, githubUploadSshKey, type GitHubSshKey } from "../../ipc/commands";

export function GitHubSshPanel() {
  const t = useT();
  const [key, setKey] = useState<GitHubSshKey>();
  const [title, setTitle] = useState("GitMage");
  const [busy, setBusy] = useState(false);
  const [uploaded, setUploaded] = useState(false);
  const [error, setError] = useState("");

  async function generate() {
    setBusy(true);
    setError("");
    try {
      setKey(await githubGenerateSshKey());
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  async function upload() {
    if (!key || !title.trim() || busy || uploaded) return;
    setBusy(true);
    setError("");
    try {
      await githubUploadSshKey(title.trim(), key.publicKey);
      setUploaded(true);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="forge-connect">
      {error && <div role="alert">{error}</div>}
      {key ? (
        <form className="forge-connect" onSubmit={(event) => { event.preventDefault(); void upload(); }}>
          <div><code>{key.fingerprint}</code></div>
          <label>
            {t("ssh.privatePath")}
            <input className="new-branch__input" value={key.privatePath} readOnly />
          </label>
          {!uploaded && (
            <>
              <input className="new-branch__input" aria-label={t("ssh.title")} value={title}
                maxLength={100} onChange={(event) => setTitle(event.target.value)} />
              <button className="btn" disabled={busy || !title.trim()}>
                {t(busy ? "common.loading" : "ssh.upload")}
              </button>
            </>
          )}
          {uploaded && <div role="status">{t("ssh.uploaded")}</div>}
        </form>
      ) : (
        <button className="btn" disabled={busy} onClick={() => void generate()}>
          {t(busy ? "common.loading" : "ssh.generate")}
        </button>
      )}
    </div>
  );
}
