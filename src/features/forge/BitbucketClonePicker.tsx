import { useEffect, useState } from "react";
import {
  bitbucketCloneRepositories, bitbucketPersonalConnect, bitbucketPersonalConnected,
} from "../../ipc/commands";
import { useT } from "../../i18n/useT";

type Repositories = Awaited<ReturnType<typeof bitbucketCloneRepositories>>;

export function BitbucketClonePicker({ onSelect }: { onSelect: (url: string) => void }) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  const [connected, setConnected] = useState<boolean>();
  const [results, setResults] = useState<Repositories>();
  const [token, setToken] = useState("");
  const [query, setQuery] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [refresh, setRefresh] = useState(0);

  useEffect(() => {
    if (!expanded) return;
    let active = true;
    setBusy(true);
    setError("");
    setResults(undefined);
    void (async () => {
      try {
        const authenticated = await bitbucketPersonalConnected();
        if (!active) return;
        setConnected(authenticated);
        if (!authenticated) return;
        const repositories = await bitbucketCloneRepositories();
        if (active) setResults(repositories);
      } catch (failure) {
        if (active) setError(String(failure));
      } finally {
        if (active) setBusy(false);
      }
    })();
    return () => { active = false; };
  }, [expanded, refresh]);

  async function connect() {
    setBusy(true);
    setError("");
    try {
      await bitbucketPersonalConnect(token.trim());
      setToken("");
      setRefresh((value) => value + 1);
    } catch (failure) {
      setError(String(failure));
      setBusy(false);
    }
  }

  return (
    <details onToggle={(event) => setExpanded(event.currentTarget.open)}>
      <summary>{t("clone.bitbucket")}</summary>
      {busy && <div role="status">{t("common.loading")}</div>}
      {error && <div role="alert">{error}</div>}
      {!busy && connected === false && (
        <form className="forge-connect" onSubmit={(event) => {
          event.preventDefault();
          if (token.trim()) void connect();
        }}>
          <label>
            {t("bb.token")}
            <input className="modal-input" type="password" autoComplete="off" value={token}
              onChange={(event) => setToken(event.target.value)} />
          </label>
          <div className="forge-hint">{t("clone.bitbucketScope")}</div>
          <button type="submit" className="tbtn" disabled={!token.trim()}>{t("exp.connect")}</button>
        </form>
      )}
      {!busy && (connected || error) && (
        <button type="button" className="tbtn" onClick={() => setRefresh((value) => value + 1)}>
          {t("common.refresh")}
        </button>
      )}
      {results && (
        <div>
          {results.errors.length > 0 && (
            <ul role="alert">{results.errors.map((message, index) => <li key={index}>{message}</li>)}</ul>
          )}
          {results.repositories.length > 0 && (
            <input type="search" className="modal-input" value={query} aria-label={t("clone.search")}
              placeholder={t("clone.search")} onChange={(event) => setQuery(event.target.value)} />
          )}
          <ul className="clone-repositories">
            {results.repositories.filter(({ fullName }) => fullName.toLowerCase().includes(query.trim().toLowerCase()))
              .map(({ fullName, url }) => (
                <li key={url}>
                  <button type="button" className="link-btn" onClick={() => onSelect(url)}>{fullName}</button>
                </li>
              ))}
          </ul>
          {!results.errors.length && !results.repositories.length && <div>{t("clone.empty")}</div>}
        </div>
      )}
    </details>
  );
}
