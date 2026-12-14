import { useEffect, useState } from "react";
import { aiAzureResource, aiClearKey, aiKeyConfigured, aiKeyManaged, aiSaveAzureResource, aiSaveKey, type CloudAiProvider } from "../../ipc/commands";
import { useT } from "../../i18n/useT";
import { cloudProviders } from "../AiModelPicker";

export function AiSettings() {
  const t = useT();
  const [provider, setProvider] = useState<CloudAiProvider>("openai");
  const [key, setKey] = useState("");
  const [endpoint, setEndpoint] = useState("");
  const [deployment, setDeployment] = useState("");
  const [configured, setConfigured] = useState(false);
  const [managed, setManaged] = useState<boolean | null>(null);
  const [checking, setChecking] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const canSave = !!key.trim() && (provider !== "azure" || !!endpoint.trim() && !!deployment.trim());
  const editable = managed === false && !checking && !busy;

  useEffect(() => {
    let active = true;
    const load = async () => {
      try {
        const managedKey = await aiKeyManaged(provider);
        if (!active) return;
        setManaged(managedKey);
        if (provider === "azure") {
          const resource = await aiAzureResource();
          if (!active) return;
          setEndpoint(resource?.endpoint ?? "");
          setDeployment(resource?.deployment ?? "");
          setConfigured(!!resource);
        } else {
          const value = await aiKeyConfigured(provider);
          if (active) setConfigured(value);
        }
      } catch (failure) {
        if (active) setError(String(failure));
      } finally {
        if (active) setChecking(false);
      }
    };
    void load();
    return () => { active = false; };
  }, [provider]);

  async function update(remove: boolean) {
    if (!editable) return;
    setBusy(true);
    setError("");
    try {
      if (remove) {
        await aiClearKey(provider);
        if (provider === "azure") {
          setEndpoint("");
          setDeployment("");
        }
      } else if (provider === "azure") {
        await aiSaveAzureResource(endpoint.trim(), deployment.trim(), key);
      } else {
        await aiSaveKey(provider, key);
      }
      setKey("");
      setConfigured(!remove);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="settings__group">
      <h3>{t("ai.settings")}</h3>
      <select aria-label={t("ai.provider")} value={provider} disabled={busy}
        onChange={(event) => {
          setProvider(event.target.value as CloudAiProvider);
          setConfigured(false);
          setManaged(null);
          setChecking(true);
          setKey("");
          setEndpoint("");
          setDeployment("");
          setError("");
        }}>
        {Object.entries(cloudProviders).map(([id, name]) => <option key={id} value={id}>{name}</option>)}
      </select>
      <form className="forge-connect" onSubmit={(event) => {
        event.preventDefault();
        if (canSave && editable) void update(false);
      }}>
        {provider === "azure" && (
          <>
            <input className="new-branch__input" type="url" aria-label={t("ai.azureEndpoint")}
              placeholder="https://resource.openai.azure.com" value={endpoint} disabled={!editable}
              onChange={(event) => setEndpoint(event.target.value)} />
            <input className="new-branch__input" aria-label={t("ai.azureDeployment")}
              placeholder={t("ai.azureDeployment")} value={deployment} disabled={!editable}
              onChange={(event) => setDeployment(event.target.value)} />
          </>
        )}
        <input className="new-branch__input" type="password" autoComplete="off" spellCheck={false}
          aria-label={t("ai.apiKey")} placeholder={t("ai.apiKey")} value={managed === false ? key : ""}
          title={managed ? t("ai.keyManaged") : undefined} disabled={!editable}
          onChange={(event) => setKey(event.target.value)} />
        {managed === false && <button className="tbtn" type="submit" disabled={!canSave || !editable}>{t("ai.saveKey")}</button>}
        {configured && managed === false && (
          <button className="tbtn" type="button" disabled={!editable} onClick={() => void update(true)}>
            {t("ai.removeKey")}
          </button>
        )}
      </form>
      {managed ? <span role="status">{t("ai.keyManaged")}</span>
        : configured && <span role="status">{t("ai.keySaved")}</span>}
      {error && <div role="alert">{error}</div>}
    </section>
  );
}
