import { Plug } from "lucide-react";
import { useEffect } from "react";
import { agentStatusOptions } from "../../lib/agentStatus";
import { useRepos } from "../../store/repos";
import { useT } from "../../i18n/useT";

export function AgentStatusTools({ compact = false }: { compact?: boolean }) {
  const t = useT();
  const agents = useRepos((state) => state.agents);
  const setSettings = useRepos((state) => state.setSettings);
  const values = useRepos((state) => state.agentStatusOptions);
  const pending = useRepos((state) => state.agentStatusPending);
  const error = useRepos((state) => state.agentStatusError);
  const load = useRepos((state) => state.loadAgentStatusOptions);
  const save = useRepos((state) => state.saveAgentStatusOption);
  const unix = /Mac|Linux/.test(navigator.platform);
  const supported = agentStatusOptions.filter((option) => unix || option.windows);
  const available = supported.filter((option) =>
    agents.some((agent) => agent.available && agent.id === option.agent));
  const controls = compact ? available : supported;
  const count = available.filter(({ id }) => id !== "copilotPermission").length;

  useEffect(() => { void load(); }, [load]);

  const fields = (
    <>
      {controls.map(({ id }) => {
        const impliedStatus = id === "copilot" && values.copilotPermission === true;
        return (
          <div className="agent-status-tools__row" key={id}>
            <label>
              <input type="checkbox" checked={impliedStatus || values[id] === true}
                disabled={pending || impliedStatus || values[id] === undefined}
                onChange={(event) => void save(id, event.target.checked)} />
              {t(`agents.${id}Status`)}
            </label>
            <div className="agents-hint">{t(`agents.${id}StatusHint`)}</div>
          </div>
        );
      })}
      {error && <div role="alert">{error}</div>}
    </>
  );

  if (!compact) return fields;
  if (!count) return null;
  return (
    <details className="agents-section agent-status-tools">
      <summary title={t("agents.statusSupported", { count })}>
        <Plug size={14} aria-hidden="true" /> {t("agents.statusPlugins")}
      </summary>
      {fields}
      <button className="tbtn" disabled={pending} onClick={() => setSettings(true, "externalTools")}>
        {t("settings.externalTools")}
      </button>
    </details>
  );
}
