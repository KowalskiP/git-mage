import { useEffect, useRef, useState } from "react";
import { aiCloudModels, aiModels, getSetting, setSetting, type CloudAiProvider } from "../ipc/commands";
import { useT } from "../i18n/useT";

export const cloudProviders = {
  openai: "OpenAI",
  azure: "Azure OpenAI",
  anthropic: "Anthropic",
  gemini: "Google Gemini",
} satisfies Record<CloudAiProvider, string>;

export function AiModelPicker({ onModel, disabled }: {
  onModel: (model: string) => void;
  disabled: boolean;
}) {
  const t = useT();
  const [provider, setProvider] = useState<"ollama" | CloudAiProvider>("ollama");
  const [models, setModels] = useState<string[]>([]);
  const [model, setModel] = useState("");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const request = useRef(0);
  const modelSetting = `ai.model.${provider}`;

  useEffect(() => () => { ++request.current; }, []);

  function publish(name: string) {
    setModel(name);
    onModel(name && provider !== "ollama" ? `cloud:${provider}:${name}` : name);
  }

  async function loadModels() {
    const current = ++request.current;
    setLoading(true);
    setError("");
    setModels([]);
    publish("");
    try {
      const [available, remembered] = await Promise.all([
        provider === "ollama" ? aiModels() : aiCloudModels(provider),
        getSetting(modelSetting).catch(() => null),
      ]);
      if (current !== request.current) return;
      setModels(available);
      publish(remembered && available.includes(remembered) ? remembered : available[0] ?? "");
      if (!available.length) setError(t(provider === "ollama" ? "pr.noLocalModels" : "ai.noModels"));
    } catch (failure) {
      if (current === request.current) setError(String(failure));
    } finally {
      if (current === request.current) setLoading(false);
    }
  }

  return (
    <div className="forge-connect">
      <select aria-label={t("ai.provider")} value={provider} disabled={disabled}
        onChange={(event) => {
          ++request.current;
          setProvider(event.target.value as typeof provider);
          setModels([]);
          setLoading(false);
          setError("");
          publish("");
        }}>
        <option value="ollama">Ollama</option>
        {Object.entries(cloudProviders).map(([id, name]) => <option value={id} key={id}>{name}</option>)}
      </select>
      {provider !== "ollama" && <div className="forge-hint">{t("ai.cloudNotice", { provider: cloudProviders[provider] })}</div>}
      <button type="button" className="tbtn" disabled={disabled || loading} onClick={() => void loadModels()}>
        {t(loading ? "common.loading" : "ai.loadModels")}
      </button>
      {models.length > 0 && (
        <select aria-label={t("ai.model")} value={model} disabled={disabled}
          onChange={(event) => {
            void setSetting(modelSetting, event.target.value).catch((failure) => setError(String(failure)));
            publish(event.target.value);
          }}>
          {models.map((name) => <option key={name}>{name}</option>)}
        </select>
      )}
      {error && <div role="alert">{error}</div>}
    </div>
  );
}
