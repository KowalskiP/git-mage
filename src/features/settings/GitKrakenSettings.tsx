import { useState } from "react";
import { gitKrakenClearCredential, gitKrakenHasCredential, gitKrakenSaveCredential } from "../../ipc/commands";

export function GitKrakenSettings() {
  const [configured, setConfigured] = useState<boolean>();
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details onToggle={(event) => {
      if (event.currentTarget.open && configured === undefined && !busy) {
        void run(async () => setConfigured(await gitKrakenHasCredential()));
      }
    }}>
      <summary>GitKraken account</summary>
      <form onSubmit={(event) => {
        event.preventDefault();
        if (!busy && token.trim()) void run(async () => {
          await gitKrakenSaveCredential(token);
          setToken("");
          setConfigured(true);
        });
      }}>
        <label>GitKraken credential
          <input className="modal-input" type="password" autoComplete="off" disabled={busy}
            onChange={(event) => setToken(event.target.value)} value={token} />
        </label>
        <button type="submit" className="btn" disabled={busy || !token.trim()}>Save credential</button>
        {configured && <button type="button" className="btn" disabled={busy} onClick={() => void run(async () => {
          await gitKrakenClearCredential();
          setToken("");
          setConfigured(false);
        })}>Disconnect</button>}
      </form>
      {configured && <p role="status">GitKraken credential saved in the system keychain.</p>}
      {error && <p role="alert">{error}</p>}
    </details>
  );
}
