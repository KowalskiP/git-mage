import { useEffect, useRef, useState } from "react";
import { openExternal, type DevicePrompt } from "../../ipc/commands";

export function DeviceSignIn({
  provider, clientLabel, hint, verificationUrl, disabled, beginDevice, pollDevice, cancelDevice, onConnected,
}: {
  provider: string;
  clientLabel: string;
  hint: string;
  verificationUrl: string;
  disabled?: boolean;
  beginDevice: (clientId: string) => Promise<DevicePrompt>;
  pollDevice: (id: string) => Promise<boolean>;
  cancelDevice: (id: string) => Promise<void>;
  onConnected: () => void | Promise<void>;
}) {
  const [clientId, setClientId] = useState("");
  const [starting, setStarting] = useState(false);
  const [prompt, setPrompt] = useState<DevicePrompt>();
  const [error, setError] = useState("");
  const mounted = useRef(false);
  const onConnectedRef = useRef(onConnected);

  useEffect(() => {
    onConnectedRef.current = onConnected;
  }, [onConnected]);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    if (!prompt) return;
    const { id } = prompt;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;

    async function poll() {
      try {
        const connected = await pollDevice(id);
        if (!active) return;
        if (!connected) {
          timer = setTimeout(() => void poll(), 1000);
          return;
        }
        setPrompt(undefined);
        await onConnectedRef.current();
      } catch (failure) {
        if (active) {
          setError(String(failure));
          setPrompt(undefined);
        }
      }
    }

    timer = setTimeout(() => void poll(), 1000);
    return () => {
      active = false;
      clearTimeout(timer);
      void cancelDevice(id).catch(() => undefined);
    };
  }, [cancelDevice, pollDevice, prompt]);

  async function begin() {
    setStarting(true);
    setError("");
    try {
      const next = await beginDevice(clientId.trim());
      if (mounted.current) setPrompt(next);
      else await cancelDevice(next.id);
    } catch (failure) {
      if (mounted.current) setError(String(failure));
    } finally {
      if (mounted.current) setStarting(false);
    }
  }

  return (
    <div className="forge-connect">
      {prompt ? (
        <>
          <div className="forge-hint">Enter this code on {provider} to authorize GitMage. <code>{prompt.userCode}</code></div>
          <button className="tbtn tbtn--primary"
            onClick={() => void openExternal(verificationUrl).catch((failure) => setError(String(failure)))}>
            Open {provider}
          </button>
          <button className="tbtn" onClick={() => { setPrompt(undefined); setError(""); }}>Cancel</button>
        </>
      ) : (
        <>
          <label>
            {clientLabel}
            <input className="new-branch__input" value={clientId} disabled={disabled || starting}
              onChange={(event) => setClientId(event.target.value)} />
          </label>
          <div className="forge-hint">{hint}</div>
          <button className="tbtn tbtn--primary" disabled={disabled || starting || !clientId.trim()}
            onClick={() => void begin()}>
            {starting ? "Requesting device code…" : `Sign in with ${provider}`}
          </button>
        </>
      )}
      {error && <div className="forge-hint" role="alert">{error}</div>}
    </div>
  );
}
