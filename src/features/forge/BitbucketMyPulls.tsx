import { useEffect, useState } from "react";
import {
  bitbucketMyPulls, bitbucketPersonalConnect, bitbucketPersonalConnected,
  bitbucketPersonalDisconnect, getSetting, openExternal, setSetting,
} from "../../ipc/commands";
import { useT } from "../../i18n/useT";

type Results = Awaited<ReturnType<typeof bitbucketMyPulls>>;

export function BitbucketMyPulls() {
  const t = useT();
  const [connected, setConnected] = useState<boolean>();
  const [token, setToken] = useState("");
  const [results, setResults] = useState<Results>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [reload, setReload] = useState(0);
  const [identity, setIdentity] = useState("");
  const [savedIdentity, setSavedIdentity] = useState("");
  const [savingIdentity, setSavingIdentity] = useState(false);
  const [identityError, setIdentityError] = useState("");

  useEffect(() => {
    let active = true;
    void getSetting("bitbucket.sshIdentity").then((value) => {
      if (!active) return;
      setIdentity(value ?? "");
      setSavedIdentity(value ?? "");
    }).catch((failure) => {
      if (active) setIdentityError(String(failure));
    });
    return () => { active = false; };
  }, []);

  async function saveIdentity() {
    const path = identity.trim();
    setSavingIdentity(true);
    setIdentityError("");
    try {
      await setSetting("bitbucket.sshIdentity", path);
      setIdentity(path);
      setSavedIdentity(path);
    } catch (failure) {
      setIdentityError(String(failure));
    } finally {
      setSavingIdentity(false);
    }
  }

  useEffect(() => {
    let active = true;
    setError("");
    setResults(undefined);
    setBusy(true);
    void (async () => {
      try {
        const authenticated = await bitbucketPersonalConnected();
        if (!active) return;
        setConnected(authenticated);
        if (!authenticated) return;
        const data = await bitbucketMyPulls();
        if (active) setResults(data);
      } catch (failure) {
        if (active) setError(String(failure));
      } finally {
        if (active) setBusy(false);
      }
    })();
    return () => { active = false; };
  }, [reload]);

  async function connect() {
    setBusy(true);
    setError("");
    try {
      await bitbucketPersonalConnect(token.trim());
      setConnected(true);
      setToken("");
      setReload((count) => count + 1);
    } catch (failure) {
      setError(String(failure));
      setBusy(false);
    }
  }

  async function disconnect() {
    setBusy(true);
    setError("");
    try {
      await bitbucketPersonalDisconnect();
      setConnected(false);
      setResults(undefined);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div>
      <div className="forge-tabs">
        <span className="forge-title-bar">{t("bb.myPulls")}</span>
        <span className="forge-tabs__spacer" />
        {connected !== false && (
          <button type="button" className="link-btn" disabled={busy} onClick={() => setReload((count) => count + 1)}>
            {t("common.refresh")}
          </button>
        )}
        {connected && (
          <button type="button" className="link-btn link-btn--danger" disabled={busy} onClick={() => void disconnect()}>
            {t("forge.disconnect")}
          </button>
        )}
      </div>
      {busy && <div role="status" className="forge-empty">{t("common.loading")}</div>}
      {error && <div role="alert" className="forge-err">{error}</div>}
      <form className="forge-connect" onSubmit={(event) => {
        event.preventDefault();
        if (!savingIdentity && identity.trim() !== savedIdentity) void saveIdentity();
      }}>
        <label>
          {t("bb.sshIdentity")}
          <input className="new-branch__input" value={identity} disabled={savingIdentity}
            autoComplete="off" spellCheck={false} onChange={(event) => setIdentity(event.target.value)} />
        </label>
        <button type="submit" className="tbtn" disabled={savingIdentity || identity.trim() === savedIdentity}>
          {t("common.save")}
        </button>
        {identityError && <div role="alert" className="forge-err">{identityError}</div>}
      </form>
      {connected === false && (
        <form className="forge-connect" onSubmit={(event) => {
          event.preventDefault();
          if (!busy && token.trim()) void connect();
        }}>
          <div className="forge-hint">{t("bb.tokenHint")}</div>
          <code>read:user:bitbucket · read:workspace:bitbucket · read:pullrequest:bitbucket</code>
          <input type="password" className="new-branch__input" value={token} disabled={busy}
            autoComplete="off" spellCheck={false} aria-label={t("bb.token")}
            placeholder={t("bb.token")} onChange={(event) => setToken(event.target.value)} />
          <button type="submit" className="tbtn tbtn--primary" disabled={busy || !token.trim()}>{t("exp.connect")}</button>
        </form>
      )}
      {results && (
        <>
          {results.errors.length > 0 && (
            <div className="forge-err" role="alert">
              {t("bb.partial")}
              <ul>{results.errors.map((message) => <li key={message}>{message}</li>)}</ul>
            </div>
          )}
          {results.pulls.length === 0 && results.errors.length === 0 && <div className="forge-empty">{t("exp.noPulls")}</div>}
          <ul className="forge-list">
            {results.pulls.map((pull) => (
              <li key={pull.url} className="forge-row">
                <button className="link-btn" onClick={() => void openExternal(pull.url).catch((failure) => setError(String(failure)))}>
                  {pull.baseRepository ? `${pull.baseRepository} ` : ""}#{pull.number} · {pull.title}
                </button>
                <span className="forge-meta">{pull.source} → {pull.target}</span>
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}
